//! The Print dialog: a preview of each side of paper as it will print,
//! and the choices. General: printer, pages, copies, orientation, colour,
//! sizing, two-sided. Advanced: pages to a side, printers' marks, proofs,
//! quality and order.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use atelier_print::{
    Advanced, Boxes, Capabilities, Duplex, Mark, Options, Order, Orientation, PER_SHEET, Paper,
    Picture, Printer, Side, Sizing, Source, parse_pages, plan,
};
use atelier_raster::Point;
use atelier_render::{RenderOptions, render_page};
use atelier_syntax::{Document, Object, Rect as PdfRect};
use atelier_view::PageGeom;
use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, Pos2, Rect, RichText, Sense, Shadow, Stroke,
    StrokeKind, TextureHandle, Vec2,
};

use super::Viewer;
use super::proof::{Prepared, Proof, Simulation};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    All,
    Current,
    Range,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SizeChoice {
    Fit,
    Actual,
    Shrink,
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Advanced,
    Finishing,
}

/// A print job under way.
struct Running {
    done: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<(), String>>>>,
}

/// Pictures of pages as the proof prints them, for the preview.
struct Proofed {
    proof: Proof,
    generation: u64,
    pages: HashMap<usize, TextureHandle>,
}

struct QueueProfile {
    status: String,
    paper: Option<Paper>,
    caps: Capabilities,
}

impl QueueProfile {
    fn read(name: &str) -> Result<Self, String> {
        let status = atelier_print::queue_status(name)?;
        let paper = atelier_print::paper(name);
        if cfg!(windows) && paper.is_none() {
            return Err("Could not open the printer driver for rendering".into());
        }
        Ok(Self {
            status,
            paper,
            caps: atelier_print::capabilities(name),
        })
    }
}

type QueueUpdate = (String, Result<QueueProfile, String>);

/// The dialog's state. The choices are kept between prints.
pub(super) struct PrintDialog {
    pub open: bool,
    tab: Tab,
    printers: Vec<Printer>,
    printer: usize,
    profiles: HashMap<String, Result<QueueProfile, String>>,
    checks: Option<std::sync::mpsc::Receiver<QueueUpdate>>,
    choose_available: bool,
    paper: Option<Paper>,
    caps: Capabilities,
    which: Which,
    range: String,
    copies: u32,
    collate: bool,
    orientation: Orientation,
    color: bool,
    fit: SizeChoice,
    percent: f64,
    duplex: Duplex,
    tray: Option<String>,
    finishing: Vec<i32>,
    advanced: Advanced,
    proof: Proof,
    /// Which side of the plan the preview shows.
    preview: usize,
    /// The plan the preview last showed, and what it was made from.
    planned: Option<(Options, Paper, Vec<Side>)>,
    proofed: Option<Proofed>,
    running: Option<Running>,
    error: Option<String>,
}

impl Default for PrintDialog {
    fn default() -> Self {
        Self {
            open: false,
            tab: Tab::General,
            printers: Vec::new(),
            printer: 0,
            profiles: HashMap::new(),
            checks: None,
            choose_available: false,
            paper: None,
            caps: Capabilities::default(),
            which: Which::All,
            range: String::new(),
            copies: 1,
            collate: true,
            orientation: Orientation::Auto,
            color: true,
            fit: SizeChoice::Fit,
            percent: 100.0,
            duplex: Duplex::Off,
            tray: None,
            finishing: Vec::new(),
            advanced: Advanced::default(),
            proof: Proof::default(),
            preview: 0,
            planned: None,
            proofed: None,
            running: None,
            error: None,
        }
    }
}

impl PrintDialog {
    fn sizing(&self) -> Sizing {
        match self.fit {
            SizeChoice::Fit => Sizing::Fit,
            SizeChoice::Actual => Sizing::Actual,
            SizeChoice::Shrink => Sizing::Shrink,
            SizeChoice::Custom => Sizing::Custom(self.percent),
        }
    }

    fn pages(&self, current: usize, count: usize) -> Result<Vec<usize>, String> {
        match self.which {
            Which::All => Ok((0..count).collect()),
            Which::Current => Ok(vec![current.min(count.saturating_sub(1))]),
            Which::Range => parse_pages(&self.range, count),
        }
    }

    fn select_printer(&mut self, i: usize) {
        self.printer = i;
        let profile = self.selected_profile();
        let paper = profile.and_then(|p| p.paper);
        self.caps = profile.map(|p| p.caps.clone()).unwrap_or_default();
        self.paper = paper;
        if self.caps.color == Some(false) {
            self.color = false;
        }
        self.finishing = self
            .caps
            .staple_finishings
            .iter()
            .find(|(code, _)| *code == 20)
            .or_else(|| self.caps.staple_finishings.first())
            .map(|(code, _)| vec![*code])
            .unwrap_or_default();
        self.tray = self.caps.trays.first().cloned();
    }

    fn selected_profile(&self) -> Option<&QueueProfile> {
        self.profiles
            .get(&self.printers.get(self.printer)?.name)?
            .as_ref()
            .ok()
    }

    fn refresh_queues(&mut self, ctx: &egui::Context) {
        let keep = self.printers.get(self.printer).map(|p| p.name.clone());
        self.printers = atelier_print::printers();
        self.profiles.clear();
        let previous = keep.and_then(|name| self.printers.iter().position(|p| p.name == name));
        self.choose_available = previous.is_none();
        self.printer = previous.unwrap_or(0);
        if previous.is_none() {
            self.select_printer(self.printer);
        }
        let (send, receive) = std::sync::mpsc::channel();
        self.checks = Some(receive);
        let names = Arc::new(Mutex::new(self.printers.clone().into_iter()));
        for _ in 0..self.printers.len().min(4) {
            let (send, names, ctx) = (send.clone(), names.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let Some(p) = names.lock().unwrap_or_else(|e| e.into_inner()).next() else {
                        break;
                    };
                    let profile = QueueProfile::read(&p.name);
                    if send.send((p.name, profile)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
    }

    fn receive_queue_checks(&mut self) {
        let Some(checks) = &self.checks else { return };
        let mut selected_changed = false;
        for (name, profile) in checks.try_iter() {
            selected_changed |= self
                .printers
                .get(self.printer)
                .is_some_and(|p| p.name == name);
            self.profiles.insert(name, profile);
        }
        if self.profiles.len() == self.printers.len() {
            self.checks = None;
        }
        if self.choose_available
            && self
                .printers
                .get(self.printer)
                .is_some_and(|p| matches!(self.profiles.get(&p.name), Some(Err(_))))
            && let Some(i) = self
                .printers
                .iter()
                .position(|p| matches!(self.profiles.get(&p.name), Some(Ok(_))))
        {
            self.select_printer(i);
        } else if selected_changed {
            let previous =
                (!self.choose_available).then(|| (self.tray.clone(), self.finishing.clone()));
            self.select_printer(self.printer);
            if let Some((tray, finishing)) = previous {
                self.tray = tray.filter(|t| self.caps.trays.contains(t));
                self.finishing = finishing
                    .into_iter()
                    .filter(|v| {
                        [
                            &self.caps.staple_finishings,
                            &self.caps.punch_finishings,
                            &self.caps.binding_finishings,
                            &self.caps.fold_finishings,
                            &self.caps.other_finishings,
                        ]
                        .into_iter()
                        .flatten()
                        .any(|(code, _)| code == v)
                    })
                    .collect();
            }
        }
    }

    /// The job as chosen, for these pages.
    fn options(&self, pages: Vec<usize>) -> Options {
        let mut advanced = self.advanced.clone();
        let duplex = if advanced.booklet {
            advanced.per_sheet = 2;
            advanced.order = Order::Across;
            Duplex::LongEdge
        } else if self.duplex == Duplex::Auto {
            if pages.len() < 2 {
                Duplex::Off
            } else if self.orientation == Orientation::Landscape {
                Duplex::ShortEdge
            } else {
                Duplex::LongEdge
            }
        } else {
            self.duplex
        };
        Options {
            printer: self
                .printers
                .get(self.printer)
                .map(|p| p.name.clone())
                .unwrap_or_default(),
            copies: self.copies.max(1),
            collate: self.collate,
            orientation: self.orientation,
            color: self.color,
            sizing: self.sizing(),
            duplex,
            tray: self.tray.clone(),
            finishing: self.finishing.clone(),
            pages,
            advanced,
        }
    }

    /// Pages on the side the preview shows, as far as known without
    /// drawing it.
    fn preview_pages(&self, pages: &[usize]) -> Vec<usize> {
        if let Some((o, _, sides)) = &self.planned
            && o.pages == pages
        {
            return sides
                .get(self.preview)
                .map(|s| s.slots.iter().map(|x| x.page).collect())
                .unwrap_or_default();
        }
        pages
            .chunks(self.advanced.per_sheet.max(1))
            .nth(self.preview)
            .map(<[usize]>::to_vec)
            .unwrap_or_default()
    }
}

/// The open document, for printing from a thread of its own.
struct DocSource {
    doc: Arc<Document>,
    proof: Option<Arc<Prepared>>,
}

/// A page box as a rectangle, if the page has one.
fn page_box(doc: &Document, page: &atelier_syntax::Page, key: &[u8]) -> Option<PdfRect> {
    let obj = doc.get_key(&page.dict, key).ok()?;
    let items: Vec<Object> = obj
        .as_array()?
        .iter()
        .map(|o| doc.resolve(o))
        .collect::<Result<_, _>>()
        .ok()?;
    PdfRect::from_array(&items)?.intersect(&page.crop_box)
}

impl Source for DocSource {
    fn page_size(&self, page: usize) -> (f64, f64) {
        self.doc
            .pages()
            .ok()
            .and_then(|p| p.get(page))
            .map_or((612.0, 792.0), |p| PageGeom::of(p).size())
    }

    fn draw(&self, page: usize, scale: f64) -> Option<Picture> {
        let p = self.doc.pages().ok()?.get(page)?;
        let options = RenderOptions {
            scale,
            ..RenderOptions::default()
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            render_page(&self.doc, p, &options)
        }))
        .ok()?
        .ok()?;
        let mut rgba = r.pixmap.data().to_vec();
        if let Some(proof) = &self.proof {
            proof.apply(&mut rgba);
        }
        Some(Picture {
            width: r.pixmap.width(),
            height: r.pixmap.height(),
            rgba,
        })
    }

    fn pdf(&self) -> &[u8] {
        self.doc.data()
    }

    fn boxes(&self, page: usize) -> Option<Boxes> {
        let p = self.doc.pages().ok()?.get(page)?;
        let bleed = page_box(&self.doc, p, b"BleedBox");
        let trim = page_box(&self.doc, p, b"TrimBox").or(bleed)?;
        let bleed = bleed.unwrap_or(p.crop_box);
        // From user space to the page as shown: from its top left, turned.
        let to = PageGeom::of(p).to_page(1.0);
        let shown = |r: PdfRect| {
            let a = to.apply(Point { x: r.x0, y: r.y0 });
            let b = to.apply(Point { x: r.x1, y: r.y1 });
            (a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
        };
        Some(Boxes {
            trim: shown(trim),
            bleed: shown(bleed),
        })
    }
}

/// Colours of the preview.
const DESK: Color32 = Color32::from_rgb(60, 62, 66);
const SHEET: Color32 = Color32::WHITE;
const MARGIN: Color32 = Color32::from_rgb(200, 205, 215);
const WARN: Color32 = Color32::from_rgb(230, 120, 100);

/// Draws a page picture into `rect`, turned a quarter anticlockwise if
/// asked.
fn paint_picture(p: &egui::Painter, tex: egui::TextureId, rect: Rect, turned: bool) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    // Turned: the page's top right shows at the top left, and so on.
    let uv = if turned {
        [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]
    } else {
        [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
    };
    let mut mesh = egui::Mesh::with_texture(tex);
    for (pos, (u, v)) in corners.into_iter().zip(uv) {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv: Pos2::new(u, v),
            color: Color32::WHITE,
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    p.add(egui::Shape::mesh(mesh));
}

fn per_sheet_label(n: usize) -> String {
    if n == 1 {
        "1 (normal)".into()
    } else {
        format!("{n}")
    }
}

fn staple_icon(code: i32) -> crate::icons::Icon {
    match code {
        21 => crate::icons::Icon::StapleBottomLeft,
        22 => crate::icons::Icon::StapleTopRight,
        23 => crate::icons::Icon::StapleBottomRight,
        24..=31 => crate::icons::Icon::StapleDualLeft,
        _ => crate::icons::Icon::StapleTopLeft,
    }
}

fn order_label(o: Order) -> &'static str {
    match o {
        Order::Across => "Across, then down",
        Order::AcrossBack => "Across from the right",
        Order::Down => "Down, then across",
        Order::DownBack => "Down, from the right",
    }
}

impl Viewer {
    /// Opens the dialog, finding the printers afresh.
    pub(super) fn open_print(&mut self) {
        if self.open.is_none() {
            return;
        }
        self.finish_editing(true);
        let d = &mut self.print;
        d.open = true;
        d.error = None;
        d.preview = 0;
        d.planned = None;
        d.proofed = None;
        d.refresh_queues(&self.ctx);
    }

    /// Opens the dialog set to print these pages (indexes from 0), as a
    /// range the person can still change.
    pub(super) fn print_pages(&mut self, pages: &[usize]) {
        if pages.is_empty() {
            return;
        }
        self.open_print();
        if self.print.open {
            self.print.which = Which::Range;
            self.print.range = atelier_print::ranges(pages);
        }
    }

    pub(super) fn quick_print(&mut self) {
        if self.open.is_none() || self.print.running.is_some() {
            return;
        }
        let printers = atelier_print::printers();
        let Some(default) = printers.iter().position(|printer| printer.default) else {
            self.error = Some("Set a default printer to use Quick Print.".into());
            return;
        };
        self.finish_editing(true);
        let mut quick = PrintDialog {
            printers,
            ..PrintDialog::default()
        };
        let name = quick.printers[default].name.clone();
        match QueueProfile::read(&name) {
            Ok(profile) => {
                quick.profiles.insert(name, Ok(profile));
            }
            Err(reason) => {
                self.error = Some(format!(
                    "{name}: {reason}. Open Print to choose another queue."
                ));
                return;
            }
        }
        quick.select_printer(default);
        std::mem::swap(&mut self.print, &mut quick);
        self.start_print();
        std::mem::swap(&mut self.print, &mut quick);
        self.print.running = quick.running;
        if let Some(error) = quick.error {
            self.error = Some(error);
        }
    }

    /// The pages the preview wants pictures of: those on the side it
    /// shows.
    pub(super) fn print_preview_pages(&self) -> Vec<usize> {
        if !self.print.open {
            return Vec::new();
        }
        let Some(o) = self.open.as_ref() else {
            return Vec::new();
        };
        let Ok(pages) = self.print.pages(self.current_page(), o.layout.page_count()) else {
            return Vec::new();
        };
        self.print.preview_pages(&pages)
    }

    pub(super) fn print_window(&mut self, ctx: &egui::Context) {
        if !self.print.open {
            return;
        }
        self.print_progress(ctx);
        self.print.receive_queue_checks();
        let mut open = true;
        egui::Window::new("Print")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(680.0, 470.0))
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(290.0, 460.0),
                        Layout::top_down(Align::Center),
                        |ui| self.print_preview(ui),
                    );
                    ui.separator();
                    ui.vertical(|ui| self.print_options(ui));
                });
            });
        if !open && self.print.running.is_none() {
            self.print.open = false;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.print.running.is_none() {
            self.print.open = false;
        }
    }

    /// The sides of one copy, planned as they will print.
    fn preview_plan(&mut self, pages: Vec<usize>) -> Option<(Paper, Vec<Side>)> {
        let o = self.open.as_ref()?;
        let d = &mut self.print;
        let mut options = d.options(pages);
        // One copy is enough to see unless copies are intentionally tiled
        // into the N-up cells.
        if !options.advanced.copies_per_page {
            options.copies = 1;
        }
        options.advanced.reverse = false;
        options.advanced.label = o.name.clone();
        let paper = d.paper.unwrap_or(Paper::LETTER);
        let fresh = d
            .planned
            .as_ref()
            .is_some_and(|(opt, pap, _)| *opt == options && *pap == paper);
        if !fresh {
            let source = DocSource {
                doc: o.doc.clone(),
                proof: None,
            };
            let sides = plan(&options, &paper, &source);
            d.planned = Some((options, paper, sides));
        }
        d.planned
            .as_ref()
            .map(|(_, paper, sides)| (*paper, sides.clone()))
    }

    /// A picture of a page as the proof prints it, drawn when first
    /// wanted.
    fn proofed_texture(&mut self, page: usize, ctx: &egui::Context) -> Option<TextureHandle> {
        let o = self.open.as_ref()?;
        let d = &mut self.print;
        if !d.proof.proof_ready() {
            return None;
        }
        let generation = o.page_generation(page);
        let keep = d
            .proofed
            .as_ref()
            .is_some_and(|p| p.proof == d.proof && p.generation == generation);
        if !keep {
            d.proofed = Some(Proofed {
                proof: d.proof.clone(),
                generation,
                pages: HashMap::new(),
            });
        }
        let cache = d.proofed.as_mut()?;
        if let Some(t) = cache.pages.get(&page) {
            return Some(t.clone());
        }
        let prepared = d.proof.prepare().ok()??;
        let source = DocSource {
            doc: o.doc.clone(),
            proof: Some(prepared),
        };
        let size = source.page_size(page);
        // About the size the preview shows it, sharp on a high-DPI screen.
        let scale = (400.0 / size.0.max(size.1).max(1.0)).min(1.0);
        let pic = source.draw(page, scale)?;
        let image = egui::ColorImage::from_rgba_premultiplied([pic.width, pic.height], &pic.rgba);
        let tex = ctx.load_texture(
            format!("print-proof-{page}"),
            image,
            egui::TextureOptions::LINEAR,
        );
        cache.pages.insert(page, tex.clone());
        Some(tex)
    }

    fn print_preview(&mut self, ui: &mut egui::Ui) {
        let Some(o) = &self.open else { return };
        let count = o.layout.page_count();
        let pages = self
            .print
            .pages(self.current_page(), count)
            .unwrap_or_default();
        let (desk, _) = ui.allocate_exact_size(Vec2::new(286.0, 400.0), Sense::hover());
        let p = ui.painter_at(desk);
        p.rect_filled(desk, CornerRadius::same(6), DESK);
        let none = |p: &egui::Painter, text: &str| {
            p.text(
                desk.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(14.0),
                Color32::LIGHT_GRAY,
            );
        };
        if pages.is_empty() {
            none(&p, "No pages");
            return;
        }
        let Some((upright, sides)) = self.preview_plan(pages) else {
            return;
        };
        let n = sides.len();
        if self.print.preview >= n {
            self.print.preview = n.saturating_sub(1);
        }
        let Some(side) = sides.get(self.print.preview) else {
            none(&p, "No pages");
            return;
        };
        let paper = if side.landscape {
            upright.turned()
        } else {
            upright
        };
        // The sheet, as big as fits on the desk.
        let room = desk.shrink(18.0);
        let k = (room.width() as f64 / paper.size.0).min(room.height() as f64 / paper.size.1);
        let sheet = Rect::from_center_size(
            desk.center(),
            Vec2::new((paper.size.0 * k) as f32, (paper.size.1 * k) as f32),
        );
        let at = |x: f64, y: f64| sheet.min + Vec2::new((x * k) as f32, (y * k) as f32);
        let area = |r: atelier_print::Placement| {
            Rect::from_min_max(at(r.x, r.y), at(r.x + r.w, r.y + r.h))
        };
        p.add(
            Shadow {
                offset: [0, 3],
                blur: 10,
                spread: 0,
                color: Color32::from_black_alpha(90),
            }
            .as_shape(sheet, CornerRadius::ZERO),
        );
        let paper_fill = match self.print.proof.paper {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => SHEET,
        };
        p.rect_filled(sheet, CornerRadius::ZERO, paper_fill);
        let (l, t, r, b) = paper.printable;
        p.rect_stroke(
            Rect::from_min_max(at(l, t), at(r, b)),
            CornerRadius::ZERO,
            Stroke::new(1.0, MARGIN),
            StrokeKind::Inside,
        );
        if side.is_blank() {
            p.text(
                sheet.center(),
                egui::Align2::CENTER_CENTER,
                "Left blank\nso the next copy starts\non a sheet of its own",
                egui::FontId::proportional(12.0),
                Color32::GRAY,
            );
        }
        let ctx = ui.ctx().clone();
        for slot in &side.slots {
            let page_rect = area(slot.at);
            let clip_rect = slot.clip.map_or(sheet, |c| area(c).intersect(sheet));
            let proofed = self.proofed_texture(slot.page, &ctx);
            let Some(o) = &self.open else { return };
            let clip = p.with_clip_rect(clip_rect);
            match proofed.as_ref().or_else(|| o.thumbs.get(&slot.page)) {
                Some(tex) => paint_picture(&clip, tex.id(), page_rect, slot.turned),
                None => {
                    clip.rect_filled(page_rect, CornerRadius::ZERO, Color32::from_gray(235));
                    clip.text(
                        page_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("Page {}", slot.page + 1),
                        egui::FontId::proportional(13.0),
                        Color32::GRAY,
                    );
                }
            }
            if side.marks.is_empty() {
                clip.rect_stroke(
                    page_rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0, Color32::from_gray(210)),
                    StrokeKind::Outside,
                );
            }
        }
        // Marks, as thin as the screen allows.
        let clip = p.with_clip_rect(sheet);
        let ink = Color32::BLACK;
        let thin = |w: f64| Stroke::new(((w * k) as f32).max(0.6), ink);
        for mark in &side.marks {
            match mark {
                Mark::Line { from, to, width } => {
                    clip.line_segment([at(from.0, from.1), at(to.0, to.1)], thin(*width));
                }
                Mark::Target {
                    at: c,
                    radius,
                    width,
                } => {
                    let centre = at(c.0, c.1);
                    let r = (*radius * k) as f32;
                    clip.circle_stroke(centre, r, thin(*width));
                    let arm = r * 1.5;
                    clip.line_segment(
                        [centre - Vec2::new(arm, 0.0), centre + Vec2::new(arm, 0.0)],
                        thin(*width),
                    );
                    clip.line_segment(
                        [centre - Vec2::new(0.0, arm), centre + Vec2::new(0.0, arm)],
                        thin(*width),
                    );
                }
                Mark::Fill { at: r, rgb } => {
                    let c = if self.print.color {
                        Color32::from_rgb(rgb[0], rgb[1], rgb[2])
                    } else {
                        let y = ((u32::from(rgb[0]) * 299
                            + u32::from(rgb[1]) * 587
                            + u32::from(rgb[2]) * 114)
                            / 1000) as u8;
                        Color32::from_gray(y)
                    };
                    clip.rect_filled(area(*r), CornerRadius::ZERO, c);
                }
                Mark::Frame { at: r, width } => {
                    clip.rect_stroke(
                        area(*r),
                        CornerRadius::ZERO,
                        thin(*width),
                        StrokeKind::Middle,
                    );
                }
                Mark::Text { at: a, size, text } => {
                    clip.text(
                        at(a.0, a.1),
                        egui::Align2::LEFT_TOP,
                        text,
                        egui::FontId::proportional(((size * k) as f32).max(4.0)),
                        ink,
                    );
                }
            }
        }
        let badge = |p: &egui::Painter, row: f32, text: &str| {
            let r = Rect::from_min_size(
                desk.min + Vec2::new(8.0, 8.0 + row * 24.0),
                Vec2::new(116.0, 20.0),
            );
            p.rect_filled(r, CornerRadius::same(10), Color32::from_black_alpha(150));
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(12.0),
                Color32::WHITE,
            );
        };
        let mut row = 0.0;
        if !self.print.color {
            badge(&p, row, "Black & white");
            row += 1.0;
        }
        if self.print.proof.simulate != Simulation::Off {
            badge(&p, row, "Press proof");
        }
        // Paging through the preview.
        ui.add_space(6.0);
        let duplex = self.print.duplex != Duplex::Off;
        ui.horizontal(|ui| {
            ui.add_space(50.0);
            if ui
                .add_enabled(self.print.preview > 0, egui::Button::new("◀"))
                .clicked()
            {
                self.print.preview -= 1;
            }
            let i = self.print.preview;
            ui.label(if duplex {
                format!(
                    "Sheet {}, {} · {} of {n}",
                    i / 2 + 1,
                    if i.is_multiple_of(2) { "front" } else { "back" },
                    i + 1
                )
            } else {
                format!("Sheet {} of {n}", i + 1)
            });
            if ui
                .add_enabled(self.print.preview + 1 < n, egui::Button::new("▶"))
                .clicked()
            {
                self.print.preview += 1;
            }
        });
    }

    fn print_options(&mut self, ui: &mut egui::Ui) {
        let busy = self.print.running.is_some();
        ui.horizontal(|ui| {
            let d = &mut self.print;
            ui.selectable_value(&mut d.tab, Tab::General, RichText::new("General").strong());
            ui.selectable_value(
                &mut d.tab,
                Tab::Advanced,
                RichText::new("Advanced").strong(),
            );
            ui.selectable_value(
                &mut d.tab,
                Tab::Finishing,
                RichText::new("Finishing").strong(),
            );
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .max_height(360.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| match self.print.tab {
                    Tab::General => self.print_general(ui),
                    Tab::Advanced => self.print_advanced(ui),
                    Tab::Finishing => self.print_finishing(ui),
                });
            });
        ui.add_space(6.0);
        if let Some(e) = &self.print.error {
            ui.label(RichText::new(e).color(WARN));
        }
        self.print_buttons(ui);
    }

    fn print_general(&mut self, ui: &mut egui::Ui) {
        let count = self.open.as_ref().map_or(0, |o| o.layout.page_count());
        let current = self.current_page();
        let d = &mut self.print;
        egui::Grid::new("print-options")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .min_col_width(80.0)
            .show(ui, |ui| {
                ui.label(RichText::new("Printer").strong());
                ui.horizontal(|ui| {
                    let name = d
                        .printers
                        .get(d.printer)
                        .map_or("No printers found".to_string(), |p| p.name.clone());
                    let mut pick = None;
                    egui::ComboBox::from_id_salt("printer")
                        .width(200.0)
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for (i, p) in d.printers.iter().enumerate() {
                                let label = if p.default {
                                    format!("{} (default)", p.name)
                                } else {
                                    p.name.clone()
                                };
                                let status = d.profiles.get(&p.name);
                                let label = match status {
                                    Some(Ok(_)) => label,
                                    Some(Err(reason)) => format!("{label} — {reason}"),
                                    None => format!("{label} — Checking…"),
                                };
                                if ui
                                    .add_enabled(
                                        matches!(status, Some(Ok(_))),
                                        egui::Button::selectable(i == d.printer, label),
                                    )
                                    .clicked()
                                {
                                    pick = Some(i);
                                }
                            }
                        });
                    if let Some(i) = pick {
                        d.choose_available = false;
                        d.select_printer(i);
                    }
                    if ui.small_button("Refresh").clicked() {
                        d.refresh_queues(ui.ctx());
                    }
                    if cfg!(windows)
                        && ui
                            .add_enabled(
                                d.selected_profile().is_some(),
                                crate::icons::Icon::Settings.button().small(),
                            )
                            .on_hover_text(
                                "The printer's own settings. What you choose there is kept \
                                 for this printer's jobs.",
                            )
                            .clicked()
                        && let Some(p) = d.printers.get(d.printer)
                    {
                        match atelier_print::printer_properties(&p.name) {
                            Ok(Some(chosen)) => {
                                // The two dialogs agree on what they both show.
                                if let Some(c) = chosen.color {
                                    d.color = c;
                                }
                                if let Some(x) = chosen.duplex {
                                    d.duplex = x;
                                }
                                // The paper may have changed too.
                                let name = p.name.clone();
                                d.profiles.insert(name.clone(), QueueProfile::read(&name));
                                d.select_printer(d.printer);
                            }
                            Ok(None) => {}
                            Err(e) => d.error = Some(e),
                        }
                    }
                });
                ui.end_row();

                if let Some(printer) = d.printers.get(d.printer) {
                    ui.label("Queue status");
                    match d.profiles.get(&printer.name) {
                        Some(Ok(p)) => {
                            ui.label(&p.status);
                        }
                        Some(Err(reason)) => {
                            ui.colored_label(WARN, reason);
                        }
                        None => {
                            ui.label("Checking…");
                        }
                    }
                    ui.end_row();
                }
                if d.selected_profile().is_some() && d.caps.secure_release {
                    ui.label("Secure print");
                    ui.label(if cfg!(windows) {
                        "Available in printer settings ⚙"
                    } else {
                        "Queue advertises PIN release"
                    });
                    ui.end_row();
                }

                if !d.caps.trays.is_empty() {
                    ui.label(RichText::new("Paper tray").strong());
                    egui::ComboBox::from_id_salt("paper-tray")
                        .width(200.0)
                        .selected_text(d.tray.as_deref().unwrap_or("Printer default"))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.tray, None, "Printer default");
                            for tray in &d.caps.trays {
                                ui.selectable_value(&mut d.tray, Some(tray.clone()), tray);
                            }
                        });
                    ui.end_row();
                }

                ui.label(RichText::new("Pages").strong());
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut d.which, Which::All, format!("All {count}"));
                        ui.selectable_value(
                            &mut d.which,
                            Which::Current,
                            format!("Current ({})", current + 1),
                        );
                        ui.selectable_value(&mut d.which, Which::Range, "Range");
                    });
                    if d.which == Which::Range {
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut d.range)
                                .hint_text("e.g. 1-3, 5")
                                .desired_width(160.0),
                        );
                        if r.changed() {
                            d.preview = 0;
                        }
                        if let Err(e) = parse_pages(&d.range, count)
                            && !d.range.trim().is_empty()
                        {
                            ui.label(RichText::new(e).small().color(WARN));
                        }
                    }
                });
                ui.end_row();

                ui.label(RichText::new("Copies").strong());
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut d.copies)
                            .range(1..=999)
                            .speed(0.1),
                    );
                    ui.add_enabled(d.copies > 1, egui::Checkbox::new(&mut d.collate, "Collate"))
                        .on_hover_text("Print whole copies one after another");
                });
                ui.end_row();

                ui.label(RichText::new("Orientation").strong());
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut d.orientation, Orientation::Auto, "Auto")
                        .on_hover_text(
                            "Wide pages print landscape. On both sides, or several to a \
                             side, the paper stays one way and pages turn to fit.",
                        );
                    ui.selectable_value(&mut d.orientation, Orientation::Portrait, "Portrait");
                    ui.selectable_value(&mut d.orientation, Orientation::Landscape, "Landscape");
                });
                ui.end_row();

                ui.label(RichText::new("Colour").strong());
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let color_available = d.caps.color != Some(false);
                        let color_clicked = ui
                            .add_enabled(
                                color_available,
                                egui::Button::selectable(d.color, "Colour"),
                            )
                            .on_hover_text(if color_available {
                                "Print in colour"
                            } else {
                                "Unavailable: this printer reports black-and-white-only output"
                            })
                            .clicked();
                        if color_clicked {
                            d.color = true;
                        }
                        ui.selectable_value(&mut d.color, false, "Black & white");
                    });
                    if d.color && d.caps.color == Some(false) {
                        ui.label(
                            RichText::new("This printer prints only in black and white.")
                                .small()
                                .color(WARN),
                        );
                    }
                });
                ui.end_row();

                ui.label(RichText::new("Size").strong());
                ui.vertical(|ui| {
                    let several = d.advanced.per_sheet > 1 || d.advanced.booklet;
                    ui.add_enabled_ui(!several, |ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut d.fit, SizeChoice::Fit, "Fit")
                                .on_hover_text("Scale each page to fill the paper");
                            ui.selectable_value(&mut d.fit, SizeChoice::Actual, "Actual size");
                            ui.selectable_value(&mut d.fit, SizeChoice::Shrink, "Shrink to fit")
                                .on_hover_text("Actual size, smaller only if a page is too big");
                        });
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut d.fit, SizeChoice::Custom, "Custom");
                            ui.add_enabled(
                                d.fit == SizeChoice::Custom,
                                egui::DragValue::new(&mut d.percent)
                                    .range(10.0..=400.0)
                                    .suffix(" %")
                                    .speed(1.0),
                            );
                        });
                    });
                    if several {
                        ui.label(
                            RichText::new("Pages fit their places when several share a side.")
                                .small()
                                .weak(),
                        );
                    }
                });
                ui.end_row();

                ui.label(RichText::new("Two-sided").strong());
                ui.vertical(|ui| {
                    egui::ComboBox::from_id_salt("duplex")
                        .width(200.0)
                        .selected_text(match d.duplex {
                            Duplex::Off => "Off",
                            Duplex::Auto => "Auto (document layout)",
                            Duplex::LongEdge => "Flip on long edge",
                            Duplex::ShortEdge => "Flip on short edge",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.duplex, Duplex::Off, "Off");
                            ui.selectable_value(
                                &mut d.duplex,
                                Duplex::Auto,
                                "Auto (document layout)",
                            );
                            ui.selectable_value(
                                &mut d.duplex,
                                Duplex::LongEdge,
                                "Flip on long edge",
                            );
                            ui.selectable_value(
                                &mut d.duplex,
                                Duplex::ShortEdge,
                                "Flip on short edge",
                            );
                        });
                    if d.duplex != Duplex::Off && d.caps.duplex == Some(false) {
                        ui.label(
                            RichText::new("This printer cannot print on both sides.")
                                .small()
                                .color(WARN),
                        );
                    }
                });
                ui.end_row();
            });
    }

    fn print_advanced(&mut self, ui: &mut egui::Ui) {
        let d = &mut self.print;
        // The spooler draws marks and proofs; lp sends the PDF as it is.
        let drawn_here = cfg!(windows);
        let section = |ui: &mut egui::Ui, title: &str| {
            ui.add_space(4.0);
            ui.label(RichText::new(title).strong());
        };

        section(ui, "Layout");
        egui::Grid::new("print-layout")
            .num_columns(2)
            .spacing([14.0, 8.0])
            .min_col_width(110.0)
            .show(ui, |ui| {
                ui.label("Booklet");
                ui.checkbox(&mut d.advanced.booklet, "Folded booklet (duplex)");
                ui.end_row();
                ui.label("Pages per side");
                egui::ComboBox::from_id_salt("per-sheet")
                    .width(160.0)
                    .selected_text(per_sheet_label(d.advanced.per_sheet))
                    .show_ui(ui, |ui| {
                        for n in PER_SHEET {
                            ui.selectable_value(&mut d.advanced.per_sheet, n, per_sheet_label(n));
                        }
                    });
                ui.end_row();
                ui.label("Copies in N-up");
                ui.add_enabled(
                    d.advanced.per_sheet > 1 && d.copies > 1 && !d.advanced.booklet,
                    egui::Checkbox::new(
                        &mut d.advanced.copies_per_page,
                        "Tile copies of each page",
                    ),
                );
                ui.end_row();
                let several = d.advanced.per_sheet > 1 || d.advanced.booklet;
                ui.label("Page order");
                ui.add_enabled_ui(several, |ui| {
                    egui::ComboBox::from_id_salt("nup-order")
                        .width(160.0)
                        .selected_text(order_label(d.advanced.order))
                        .show_ui(ui, |ui| {
                            for o in [
                                Order::Across,
                                Order::AcrossBack,
                                Order::Down,
                                Order::DownBack,
                            ] {
                                ui.selectable_value(&mut d.advanced.order, o, order_label(o));
                            }
                        });
                });
                ui.end_row();
                ui.label("");
                ui.add_enabled(
                    several,
                    egui::Checkbox::new(&mut d.advanced.borders, "Border around each page"),
                );
                ui.end_row();
                ui.label("Sheet order");
                ui.checkbox(&mut d.advanced.reverse, "Last sheet first")
                    .on_hover_text("For printers that stack sheets face up");
                ui.end_row();
            });

        section(ui, "Printers' marks");
        let can_mark = drawn_here && !d.advanced.booklet;
        ui.add_enabled_ui(can_mark, |ui| {
            let m = &mut d.advanced.marks;
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut m.crop, "Crop marks")
                    .on_hover_text("Where to cut: at the trim box, or the page's edge");
                ui.checkbox(&mut m.bleed, "Bleed marks")
                    .on_hover_text("How far the artwork runs past the cut");
                ui.checkbox(&mut m.registration, "Registration");
                ui.checkbox(&mut m.color_bars, "Colour bars");
                ui.checkbox(&mut m.info, "Page information")
                    .on_hover_text("The file, the date and the page number, under the page");
            });
            ui.horizontal(|ui| {
                ui.label("Line");
                egui::ComboBox::from_id_salt("mark-weight")
                    .width(80.0)
                    .selected_text(format!("{} pt", m.weight))
                    .show_ui(ui, |ui| {
                        for w in [0.125, 0.25, 0.5, 1.0] {
                            ui.selectable_value(&mut m.weight, w, format!("{w} pt"));
                        }
                    });
                ui.label("Offset");
                ui.add(
                    egui::DragValue::new(&mut m.offset)
                        .range(0.0..=36.0)
                        .speed(0.5)
                        .suffix(" pt"),
                );
            });
        });
        if !drawn_here {
            ui.label(
                RichText::new("Marks print on Windows; here the PDF goes to the printer as it is.")
                    .small()
                    .weak(),
            );
        }

        section(ui, "Proof");
        let mut pick_profile = false;
        ui.add_enabled_ui(drawn_here, |ui| {
            egui::Grid::new("print-proof")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .min_col_width(110.0)
                .show(ui, |ui| {
                    ui.label("Simulate");
                    let current = match &d.proof.simulate {
                        Simulation::Off => "Nothing".to_string(),
                        Simulation::Press => "Press inks (CMYK)".to_string(),
                        Simulation::Profile { name, .. } => name.clone(),
                    };
                    egui::ComboBox::from_id_salt("proof-sim")
                        .width(180.0)
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.proof.simulate, Simulation::Off, "Nothing");
                            ui.selectable_value(
                                &mut d.proof.simulate,
                                Simulation::Press,
                                "Press inks (CMYK)",
                            )
                            .on_hover_text(
                                "Colours as process inks print them on coated paper: \
                                 bright screen colours come out duller",
                            );
                            if ui.selectable_label(false, "Press profile (ICC)…").clicked() {
                                pick_profile = true;
                            }
                        });
                    ui.end_row();
                    ui.label("Paper colour");
                    ui.horizontal(|ui| {
                        let mut on = d.proof.paper.is_some();
                        if ui.checkbox(&mut on, "Simulate").changed() {
                            d.proof.paper = on.then_some([244, 240, 228]);
                        }
                        if let Some(rgb) = &mut d.proof.paper {
                            ui.color_edit_button_srgb(rgb);
                        }
                    });
                    ui.end_row();
                });
        });
        if pick_profile
            && let Some(path) = rfd::FileDialog::new()
                .set_title("Choose a CMYK output profile")
                .add_filter("ICC profiles", &["icc", "icm"])
                .pick_file()
        {
            match std::fs::read(&path) {
                Ok(data) => {
                    let name = path
                        .file_name()
                        .map_or("Profile".into(), |n| n.to_string_lossy().into_owned());
                    let candidate = Proof {
                        simulate: Simulation::Profile {
                            name,
                            data: Arc::new(data),
                        },
                        paper: d.proof.paper,
                    };
                    match candidate.prepare() {
                        Ok(_) => {
                            d.proof = candidate;
                            d.error = None;
                        }
                        Err(e) => d.error = Some(e),
                    }
                }
                Err(e) => d.error = Some(format!("Could not read the profile: {e}")),
            }
        }
        if !drawn_here {
            ui.label(RichText::new("Proofs print on Windows.").small().weak());
        } else if d.proof.simulate != Simulation::Off && !d.color {
            ui.label(
                RichText::new("A proof needs Colour on the General tab.")
                    .small()
                    .color(WARN),
            );
        }

        section(ui, "Quality");
        ui.add_enabled_ui(drawn_here, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.advanced.toner_saver, "Toner saver / draft")
                    .on_hover_text(
                        "Lightens raster output on Windows and requests draft quality from CUPS.",
                    );
                ui.checkbox(&mut d.advanced.halftone, "Ordered halftone")
                    .on_hover_text(
                        "Uses an ordered dot pattern in the native raster output to reduce \
                         solid ink coverage while preserving tone.",
                    );
                ui.label("Pages drawn at up to");
                egui::ComboBox::from_id_salt("print-dpi")
                    .width(90.0)
                    .selected_text(format!("{} dpi", d.advanced.dpi))
                    .show_ui(ui, |ui| {
                        for dpi in [150.0, 300.0, 600.0] {
                            ui.selectable_value(&mut d.advanced.dpi, dpi, format!("{dpi} dpi"));
                        }
                    })
                    .response
                    .on_hover_text("Higher is sharper, and slower to send");
            });
        });
        ui.label(
            RichText::new(
                "Stapling, punching, trays, and other finishing are printer-driver features. \
                 Use the gear beside the printer to configure them.",
            )
            .small()
            .weak(),
        );
    }

    fn print_finishing(&mut self, ui: &mut egui::Ui) {
        let caps = &self.print.caps;
        ui.label(RichText::new("Capabilities reported by the selected printer").strong());
        ui.add_space(6.0);
        let capability = |ui: &mut egui::Ui, name: &str, value: Option<bool>| {
            ui.horizontal(|ui| {
                ui.label(name);
                ui.label(match value {
                    Some(true) => RichText::new("Supported").color(Color32::LIGHT_GREEN),
                    Some(false) => RichText::new("Not supported").color(WARN),
                    None => RichText::new("Not reported").weak(),
                });
            });
        };
        capability(ui, "Stapling", caps.stapling);
        let finishing_choice =
            |ui: &mut egui::Ui, title: &str, choices: &[(i32, String)], selected: &mut Vec<i32>| {
                if choices.is_empty() {
                    return;
                }
                ui.label(title);
                for (code, label) in choices {
                    let mut enabled = selected.contains(code);
                    if ui.checkbox(&mut enabled, label).changed() {
                        if enabled {
                            if !selected.contains(code) {
                                selected.push(*code);
                            }
                        } else {
                            selected.retain(|value| value != code);
                        }
                    }
                }
            };
        if !caps.staple_finishings.is_empty() {
            ui.label("Staple position");
            let is_staple =
                |value: &i32| caps.staple_finishings.iter().any(|(code, _)| code == value);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(
                        !self.print.finishing.iter().any(is_staple),
                        "Driver default",
                    )
                    .clicked()
                {
                    self.print.finishing.retain(|value| !is_staple(value));
                }
                for (code, label) in &caps.staple_finishings {
                    let icon = staple_icon(*code);
                    let selected = self.print.finishing.contains(code);
                    ui.vertical(|ui| {
                        if ui
                            .add(
                                egui::Button::selectable(
                                    selected,
                                    icon.image().tint(ui.visuals().text_color()),
                                )
                                .min_size(Vec2::splat(38.0)),
                            )
                            .on_hover_text(label)
                            .clicked()
                        {
                            self.print.finishing.retain(|value| !is_staple(value));
                            self.print.finishing.push(*code);
                        }
                        ui.label(RichText::new(label).small());
                    });
                }
            });
        }
        finishing_choice(
            ui,
            "Punch options",
            &caps.punch_finishings,
            &mut self.print.finishing,
        );
        finishing_choice(
            ui,
            "Fold options",
            &caps.fold_finishings,
            &mut self.print.finishing,
        );
        finishing_choice(
            ui,
            "Booklet and binding options",
            &caps.binding_finishings,
            &mut self.print.finishing,
        );
        finishing_choice(
            ui,
            "Other finishing options",
            &caps.other_finishings,
            &mut self.print.finishing,
        );
        capability(ui, "Punching", caps.punching);
        ui.add_space(8.0);
        ui.label(
            RichText::new(if cfg!(windows) {
                "Windows applies finishing through the selected queue’s driver. \
                     Open the printer options gear on General for driver settings."
            } else {
                "Finishing selections are sent to the selected CUPS queue."
            })
            .small()
            .weak(),
        );
    }

    fn print_buttons(&mut self, ui: &mut egui::Ui) {
        let count = self.open.as_ref().map_or(0, |o| o.layout.page_count());
        let current = self.current_page();
        ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
            ui.horizontal(|ui| {
                if let Some(run) = &self.print.running {
                    if ui.button("Cancel printing").clicked() {
                        run.cancel.store(true, Ordering::SeqCst);
                    }
                    let (done, total) = (
                        run.done.load(Ordering::SeqCst),
                        run.total.load(Ordering::SeqCst).max(1),
                    );
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total as f32)
                            .desired_width(200.0)
                            .text(format!("Sending side {} of {total}", (done + 1).min(total))),
                    );
                } else {
                    let can = self.print.selected_profile().is_some()
                        && self.print.pages(current, count).is_ok();
                    let print =
                        egui::Button::new(RichText::new("Print").strong().color(Color32::WHITE))
                            .fill(ui.visuals().selection.bg_fill)
                            .min_size(Vec2::new(90.0, 28.0));
                    if ui.add_enabled(can, print).clicked() {
                        self.start_print();
                    }
                    if ui
                        .add(egui::Button::new("Cancel").min_size(Vec2::new(80.0, 28.0)))
                        .clicked()
                    {
                        self.print.open = false;
                    }
                }
            });
        });
    }

    fn start_print(&mut self) {
        let Some(o) = &self.open else { return };
        let count = o.layout.page_count();
        let current = self.current_page();
        let d = &mut self.print;
        let pages = match d.pages(current, count) {
            Ok(p) => p,
            Err(e) => {
                d.error = Some(e);
                return;
            }
        };
        if d.selected_profile().is_none() {
            return;
        }
        if d.proof.simulate != Simulation::Off && !d.color {
            d.error = Some(
                "A press proof is about colour: choose Colour on the General tab, or turn the \
                 proof off."
                    .into(),
            );
            return;
        }
        let proof = if cfg!(windows) {
            match d.proof.prepare() {
                Ok(p) => p,
                Err(e) => {
                    d.error = Some(e);
                    return;
                }
            }
        } else {
            None
        };
        let mut options = d.options(pages);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_secs());
        options.advanced.label = format!("{}  ·  {}", o.name, crate::profiles::date_text(now));
        let run = Running {
            done: Arc::new(AtomicUsize::new(0)),
            total: Arc::new(AtomicUsize::new(1)),
            cancel: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(None)),
        };
        let (done, total, cancel, result) = (
            run.done.clone(),
            run.total.clone(),
            run.cancel.clone(),
            run.result.clone(),
        );
        let source = DocSource {
            doc: o.doc.clone(),
            proof,
        };
        let title = o.name.clone();
        let wake = self.ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("print".into())
            .spawn(move || {
                let progress = |n: usize, t: usize| {
                    done.store(n, Ordering::SeqCst);
                    total.store(t, Ordering::SeqCst);
                    wake.request_repaint();
                };
                let r = atelier_print::print(&options, &title, &source, &progress, &cancel);
                *result.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                wake.request_repaint();
            });
        match spawned {
            Ok(_) => {
                d.error = None;
                d.running = Some(run);
            }
            Err(e) => d.error = Some(format!("Could not start printing: {e}")),
        }
    }

    /// Checks on a job under way; once done, closes the dialog.
    fn print_progress(&mut self, ctx: &egui::Context) {
        let Some(run) = &self.print.running else {
            return;
        };
        let finished = run.result.lock().unwrap_or_else(|e| e.into_inner()).take();
        match finished {
            None => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            Some(Ok(())) => {
                let sides = run.total.load(Ordering::SeqCst);
                self.print.running = None;
                self.print.open = false;
                let s = if sides == 1 { "" } else { "s" };
                self.notice = Some(format!("Sent {sides} side{s} of paper to the printer."));
            }
            Some(Err(e)) => {
                self.print.running = None;
                self.print.error = Some(e);
            }
        }
    }
}

impl Proof {
    /// Whether the preview should show pages through the proof.
    fn proof_ready(&self) -> bool {
        cfg!(windows) && self.active()
    }
}
