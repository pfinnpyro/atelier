use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use atelier_syntax::{Dict, Document, Error, Name, ObjRef, Object, Result, Stream, Update};
use eframe::egui::{self, Rect};

use super::Viewer;

mod canvas;
pub(super) use canvas::image_quad_at;
mod vector;

type Marks = BTreeMap<usize, Vec<Rect>>;
type PixelMask = [usize; 4];

struct RasterPage {
    page: ObjRef,
    content: ObjRef,
    image: ObjRef,
    size: [usize; 2],
    points: [f64; 2],
    digest: [u8; 32],
    masks: Vec<PixelMask>,
}

pub(super) struct Redaction {
    source: Arc<Document>,
    marks: Marks,
    history: Vec<Vec<(usize, usize)>>,
    drag: Option<canvas::Drag>,
    tool: canvas::Tool,
    table_page: Option<canvas::TablePage>,
    find_open: bool,
    find_query: String,
    find_pattern: bool,
    find_error: Option<String>,
    saving: Option<mpsc::Receiver<std::result::Result<PathBuf, String>>>,
    mode: ExportMode,
}

pub(super) struct FindMatch {
    pub(super) page: usize,
    excerpt: String,
    zones: Vec<Rect>,
    checked: bool,
}

pub(super) fn find_matches(
    layout: &atelier_view::Layout,
    page: usize,
    text: &atelier_render::PageText,
    hits: &[std::ops::Range<usize>],
) -> Vec<FindMatch> {
    hits.iter()
        .filter_map(|range| {
            let glyphs = text.glyphs.get(range.clone())?;
            let zones = canvas::glyph_zones(layout, page, glyphs);
            if zones.is_empty() {
                return None;
            }
            let before = range.start.saturating_sub(24);
            let after = range.end.saturating_add(24).min(text.glyphs.len());
            let excerpt = format!(
                "{} [{}] {}",
                text.plain_text_range(before, range.start).0,
                text.plain_text_range(range.start, range.end).0,
                text.plain_text_range(range.end, after).0,
            )
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
            Some(FindMatch {
                page,
                excerpt,
                zones,
                checked: false,
            })
        })
        .collect()
}

fn checked_marks(matches: &[FindMatch]) -> Marks {
    let mut marks = Marks::new();
    for hit in matches.iter().filter(|hit| hit.checked) {
        marks
            .entry(hit.page)
            .or_default()
            .extend_from_slice(&hit.zones);
    }
    marks
}

impl Redaction {
    pub(super) fn has_marks(&self) -> bool {
        !self.history.is_empty()
    }

    pub(super) fn park(&mut self) {
        self.drag = None;
        self.table_page = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportMode {
    Vector,
    Raster,
}

impl ExportMode {
    fn label(self) -> &'static str {
        match self {
            Self::Vector => "Preserve text and vectors",
            Self::Raster => "Export page images",
        }
    }
}

fn name(value: &str) -> Object {
    Object::Name(Name::from(value))
}

// Start with an empty object graph so there is no source catalog, metadata,
// resource stream, attachment, action or incremental revision to carry over.
pub(super) fn empty_pdf() -> Result<Document> {
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let catalog = pdf.len();
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let pages = pdf.len();
    pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\n");
    let start = pdf.len();
    write!(&mut pdf, "xref\n0 3\n0000000000 65535 f \n{catalog:010} 00000 n \n{pages:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").unwrap();
    Document::open(pdf)
}

fn image_page(
    update: &mut Update<'_>,
    rgb: Vec<u8>,
    pixels: [usize; 2],
    points: [f64; 2],
    masks: Vec<PixelMask>,
) -> (RasterPage, usize) {
    let digest = atelier_crypto::sha256(&rgb);
    let packed = atelier_filters::encode_flate(&rgb);
    let len = packed.len();
    let mut image = Dict::new();
    image.insert("Type", name("XObject"));
    image.insert("Subtype", name("Image"));
    image.insert("Width", Object::Integer(pixels[0] as i64));
    image.insert("Height", Object::Integer(pixels[1] as i64));
    image.insert("ColorSpace", name("DeviceRGB"));
    image.insert("BitsPerComponent", Object::Integer(8));
    image.insert("Filter", name("FlateDecode"));
    let image = update.add(Object::Stream(Stream {
        dict: image,
        data: packed.into(),
    }));
    let [w, h] = points;
    let content = update.add(Object::Stream(Stream {
        dict: Dict::new(),
        data: image_commands(points).into_bytes().into(),
    }));
    let mut resources = Dict::new();
    let mut images = Dict::new();
    images.insert("Scan", Object::Reference(image));
    resources.insert("XObject", Object::Dict(images));
    let mut page = Dict::new();
    page.insert("Type", name("Page"));
    page.insert("Parent", Object::Reference(ObjRef::new(2, 0)));
    page.insert(
        "MediaBox",
        Object::Array([0.0, 0.0, w, h].map(Object::Real).to_vec()),
    );
    page.insert("Resources", Object::Dict(resources));
    page.insert("Contents", Object::Reference(content));
    let page = update.add(Object::Dict(page));
    (
        RasterPage {
            page,
            content,
            image,
            size: pixels,
            points,
            digest,
            masks,
        },
        len,
    )
}

fn image_commands([width, height]: [f64; 2]) -> String {
    format!("q\n{width:.6} 0 0 {height:.6} 0 0 cm\n/Scan Do\nQ\n")
}

fn only_keys(dict: &Dict, keys: &[&[u8]]) -> bool {
    dict.len() == keys.len() && keys.iter().all(|key| dict.contains_key(key))
}

fn verify_raster_copy(copy: &Document, expected: &[RasterPage]) -> Result<()> {
    let error =
        || Error::Structure("The redacted copy failed verification. No file was saved.".into());
    let root = ObjRef::new(1, 0);
    let parent = ObjRef::new(2, 0);
    let refs = |dict: &Dict, key: &[u8]| dict.get(key).and_then(Object::as_reference);
    let number = |dict: &Dict, key: &[u8]| dict.get(key).and_then(Object::as_i64);
    let names = |dict: &Dict, key: &[u8], value: &[u8]| {
        dict.get(key)
            .and_then(Object::as_name)
            .is_some_and(|name| name.as_bytes() == value)
    };
    let numbers: Vec<_> = [root.num, parent.num]
        .into_iter()
        .chain(
            expected
                .iter()
                .flat_map(|p| [p.image.num, p.content.num, p.page.num]),
        )
        .collect();
    if copy.was_repaired()
        || !only_keys(copy.trailer(), &[b"Root", b"Size"])
        || refs(copy.trailer(), b"Root") != Some(root)
        || copy.object_numbers() != numbers
    {
        return Err(error());
    }
    let catalog = copy.catalog()?;
    if !only_keys(&catalog, &[b"Type", b"Pages"])
        || !catalog.is_type(b"Catalog")
        || refs(&catalog, b"Pages") != Some(parent)
    {
        return Err(error());
    }
    let Object::Dict(tree) = copy.get(parent)? else {
        return Err(error());
    };
    let kids: Vec<_> = expected
        .iter()
        .map(|page| Object::Reference(page.page))
        .collect();
    if !only_keys(&tree, &[b"Type", b"Kids", b"Count"])
        || !tree.is_type(b"Pages")
        || tree.get(b"Kids") != Some(&Object::Array(kids))
        || number(&tree, b"Count") != Some(expected.len() as i64)
    {
        return Err(error());
    }
    let pages = copy.pages()?;
    if pages.len() != expected.len() {
        return Err(error());
    }
    for (page, expected) in pages.iter().zip(expected) {
        let [width, height] = expected.size;
        let Object::Dict(images) = copy.get_key(&page.resources, b"XObject")? else {
            return Err(error());
        };
        if page.obj_ref != Some(expected.page)
            || !only_keys(
                &page.dict,
                &[b"Type", b"Parent", b"MediaBox", b"Resources", b"Contents"],
            )
            || !page.dict.is_type(b"Page")
            || refs(&page.dict, b"Parent") != Some(parent)
            || refs(&page.dict, b"Contents") != Some(expected.content)
            || !only_keys(&page.resources, &[b"XObject"])
            || !only_keys(&images, &[b"Scan"])
            || refs(&images, b"Scan") != Some(expected.image)
            || page.media_box.x0 != 0.0
            || page.media_box.y0 != 0.0
            || (page.media_box.width() - expected.points[0]).abs() > 0.000_01
            || (page.media_box.height() - expected.points[1]).abs() > 0.000_01
        {
            return Err(error());
        }
        let Object::Stream(content) = copy.get(expected.content)? else {
            return Err(error());
        };
        if !only_keys(&content.dict, &[b"Length"])
            || content.data.as_ref() != image_commands(expected.points).as_bytes()
        {
            return Err(error());
        }
        let Object::Stream(image) = copy.get(expected.image)? else {
            return Err(error());
        };
        if !only_keys(
            &image.dict,
            &[
                b"Type",
                b"Subtype",
                b"Width",
                b"Height",
                b"ColorSpace",
                b"BitsPerComponent",
                b"Filter",
                b"Length",
            ],
        ) || !image.dict.is_type(b"XObject")
            || !names(&image.dict, b"Subtype", b"Image")
            || !names(&image.dict, b"ColorSpace", b"DeviceRGB")
            || !names(&image.dict, b"Filter", b"FlateDecode")
            || number(&image.dict, b"BitsPerComponent") != Some(8)
            || number(&image.dict, b"Width") != Some(width as i64)
            || number(&image.dict, b"Height") != Some(height as i64)
        {
            return Err(error());
        }
        let rgb = copy.decode_stream(&image)?.data;
        if rgb.len() != width * height * 3 || atelier_crypto::sha256(&rgb) != expected.digest {
            return Err(error());
        }
        for &[x0, y0, x1, y1] in &expected.masks {
            for row in y0..y1 {
                if rgb[(row * width + x0) * 3..(row * width + x1) * 3]
                    .iter()
                    .any(|&value| value != 0)
                {
                    return Err(error());
                }
            }
        }
    }
    if !copy.warnings().is_empty() {
        return Err(error());
    }
    Ok(())
}

fn raster_copy(source: &Document, marks: &Marks) -> Result<Arc<[u8]>> {
    let pages = source.pages()?;
    if marks.values().all(Vec::is_empty) || marks.keys().any(|&page| page >= pages.len()) {
        return Err(Error::Structure(
            "Mark at least one valid region to redact".into(),
        ));
    }
    let seed = empty_pdf()?;
    let mut update = seed.update();
    let mut kids = Vec::new();
    let mut expected = Vec::with_capacity(pages.len());
    let mut bytes = 0;
    if pages.len() > 512 {
        return Err(Error::Unsupported(
            "Split this file into smaller parts before raster redaction (maximum 512 pages)".into(),
        ));
    }
    for (index, page) in pages.iter().enumerate() {
        let (w, h) = (page.crop_box.width(), page.crop_box.height());
        let points = if matches!(page.rotate, 90 | 270) {
            [h, w]
        } else {
            [w, h]
        };
        let options = atelier_render::RenderOptions {
            scale: (200.0_f64 / 72.0).min(3200.0 / w.max(h).max(1.0)),
            background: atelier_raster::Color::WHITE,
            ..Default::default()
        };
        let rendered = atelier_render::render_page(source, page, &options)?;
        if let Some(warning) = rendered.warnings.first() {
            return Err(Error::Structure(format!(
                "Page {} cannot be redacted reliably: {warning}",
                index + 1
            )));
        }
        let raster = rendered.pixmap;
        let (width, height) = (raster.width(), raster.height());
        let mut rgb = Vec::with_capacity(width * height * 3);
        for pixel in raster.data().as_chunks::<4>().0 {
            rgb.extend_from_slice(&pixel[..3]);
        }
        let mut masks = Vec::new();
        if let Some(rects) = marks.get(&index) {
            for &rect in rects {
                if !rect.is_finite()
                    || rect.min.x < 0.0
                    || rect.min.y < 0.0
                    || rect.max.x > 1.0
                    || rect.max.y > 1.0
                    || rect.width() <= 0.0
                    || rect.height() <= 0.0
                {
                    return Err(Error::Structure(format!(
                        "Invalid redaction rectangle on page {}",
                        index + 1
                    )));
                }
                let x0 =
                    ((f64::from(rect.min.x) * width as f64).floor() as usize).saturating_sub(8);
                let y0 =
                    ((f64::from(rect.min.y) * height as f64).floor() as usize).saturating_sub(8);
                let x1 = ((f64::from(rect.max.x) * width as f64).ceil() as usize + 8).min(width);
                let y1 = ((f64::from(rect.max.y) * height as f64).ceil() as usize + 8).min(height);
                masks.push([x0, y0, x1, y1]);
                for row in y0..y1 {
                    rgb[(row * width + x0) * 3..(row * width + x1) * 3].fill(0);
                }
            }
        }
        let (page, size) = image_page(&mut update, rgb, [width, height], points, masks);
        bytes += size;
        if bytes > 256 * 1024 * 1024 {
            return Err(Error::Unsupported(
                "The raster copy exceeds 256 MB. Split the file and try again.".into(),
            ));
        }
        kids.push(Object::Reference(page.page));
        expected.push(page);
    }
    set_page_tree(&mut update, kids);
    let bytes: Arc<[u8]> = update.to_compact_bytes(&HashSet::new())?.into();
    drop(update);
    let copy = Document::open(bytes.clone())?;
    verify_raster_copy(&copy, &expected)?;
    Ok(bytes)
}

fn set_page_tree(update: &mut Update<'_>, kids: Vec<Object>) {
    let mut tree = Dict::new();
    tree.insert("Type", name("Pages"));
    tree.insert("Count", Object::Integer(kids.len() as i64));
    tree.insert("Kids", Object::Array(kids));
    update.set(ObjRef::new(2, 0), Object::Dict(tree));
}

impl Viewer {
    pub(super) fn has_redaction_marks(&self) -> bool {
        self.redaction.as_ref().is_some_and(Redaction::has_marks)
    }

    pub(super) fn discard_redaction(&mut self) {
        self.redaction = None;
        self.selection = None;
        if self.search.redaction_matches.is_some() {
            self.pool.stop_search();
            self.search = super::Search::default();
        }
    }

    pub(super) fn undo_redaction_mark(&mut self) {
        if let Some(redaction) = &mut self.redaction
            && redaction.saving.is_none()
        {
            redaction.undo();
        }
    }

    pub(super) fn open_redaction(&mut self) {
        if self.redaction.is_some() {
            return;
        }
        self.finish_editing(true);
        self.commit_ink();
        let Some(open) = &self.open else {
            return;
        };
        if open.readers.is_some() || open.doc.is_encrypted() {
            self.error = Some("Redaction requires an unprotected PDF copy.".into());
            return;
        }
        if let Err(error) = open.doc.signature_write_policy().check(true) {
            self.error = Some(error.to_string());
            return;
        }
        let source = open.doc.clone();
        if self.organize.grid {
            self.toggle_page_grid();
        }
        self.set_tool(super::annotate::Tool::Select);
        self.scan_cleanup = None;
        self.geometry = Default::default();
        self.close_detect();
        self.selection = None;
        self.selecting = false;
        self.redaction = Some(Redaction {
            source,
            marks: BTreeMap::new(),
            history: Vec::new(),
            drag: None,
            tool: canvas::Tool::Area,
            table_page: None,
            find_open: false,
            find_query: String::new(),
            find_pattern: false,
            find_error: None,
            saving: None,
            mode: ExportMode::Vector,
        });
    }

    pub(super) fn redaction_bar(&mut self, panel: &mut egui::Ui) {
        let Some(mut redaction) = self.redaction.take() else {
            return;
        };
        let Some(open) = &self.open else {
            return;
        };
        let ctx = panel.ctx().clone();
        if let Some(receiver) = &redaction.saving {
            match receiver.try_recv() {
                Ok(Ok(path)) => {
                    self.notice = Some(format!(
                        "Verified and saved redacted copy as {}.",
                        super::display_name(&path)
                    ));
                    return;
                }
                Ok(Err(error)) => {
                    self.error = Some(error);
                    redaction.saving = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("The redaction worker stopped.".into());
                    redaction.saving = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let source_changed = !Arc::ptr_eq(&redaction.source, &open.doc);
        let mut close = false;
        let mut export = false;
        egui::Panel::top("secure-redaction").show(panel, |ui| {
            super::controls::wrapped_tool_row(ui, |ui| {
                ui.strong("Redaction");
                if redaction.saving.is_some() {
                    ui.spinner();
                    ui.label("Verifying and saving…");
                    return;
                }
                if source_changed {
                    ui.add(
                        egui::Label::new("The document changed. Export is unavailable for these selections.")
                            .wrap(),
                    );
                    close = ui.button("Exit redaction").clicked();
                    return;
                }
                for tool in canvas::Tool::ALL {
                    if ui
                        .selectable_value(&mut redaction.tool, tool, tool.label())
                        .on_hover_text(tool.help())
                        .changed()
                    {
                        redaction.drag = None;
                        self.selection = None;
                    }
                }
                if ui.button("Find text…").clicked() {
                    redaction.find_open = true;
                }
                let count = redaction.history.len();
                ui.label(match count {
                    0 => "No selections".into(),
                    1 => "1 selection".into(),
                    _ => format!("{count} selections"),
                });
                if ui
                    .add_enabled(
                        !redaction.history.is_empty(),
                        egui::Button::new("Undo mark"),
                    )
                    .clicked()
                {
                    redaction.undo();
                }
                egui::ComboBox::from_id_salt("redaction-export")
                    .selected_text(redaction.mode.label())
                    .show_ui(ui, |ui| {
                        for (mode, help) in [
                            (ExportMode::Vector, "Keeps supported content searchable and stops if it cannot be safely rebuilt."),
                            (ExportMode::Raster, "Rebuilds each page as an image. Text cannot be selected or searched."),
                        ] {
                            ui.selectable_value(&mut redaction.mode, mode, mode.label())
                                .on_hover_text(help);
                        }
                    });
                export = ui
                    .add_enabled(
                        !redaction.history.is_empty(),
                        egui::Button::new("Export copy…"),
                    )
                    .on_hover_text("Save a verified redacted PDF as a separate file")
                    .clicked();
                close = ui.button("Exit redaction").clicked();
            });
        });
        if export {
            let stem = open.name.strip_suffix(".pdf").unwrap_or(&open.name);
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("PDF documents", &["pdf"])
                .set_file_name(format!("{stem} (redacted).pdf"))
                .save_file()
            {
                if open
                    .path
                    .as_ref()
                    .is_some_and(|source| crate::recent::same_file(source, &path))
                {
                    self.error = Some("Choose a separate filename for the redacted copy.".into());
                } else {
                    let source = redaction.source.clone();
                    let marks = redaction.marks.clone();
                    let mode = redaction.mode;
                    let (sender, receiver) = mpsc::channel();
                    let wake = ctx.clone();
                    let viewport = self.viewport;
                    let spawned = std::thread::Builder::new()
                        .name("save-redacted-copy".into())
                        .spawn(move || {
                            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                || match mode {
                                    ExportMode::Vector => vector::vector_copy(&source, &marks),
                                    ExportMode::Raster => raster_copy(&source, &marks),
                                },
                            ))
                            .map_err(|_| {
                                "The renderer stopped while preparing the redacted copy.".to_owned()
                            })
                            .and_then(|result| result.map_err(|e| e.to_string()))
                            .and_then(|bytes| {
                                super::write_replacing(&path, &bytes).map_err(|e| e.to_string())
                            })
                            .map(|()| path);
                            let _ = sender.send(result);
                            wake.request_repaint_of(viewport);
                        });
                    match spawned {
                        Ok(_) => redaction.saving = Some(receiver),
                        Err(error) => {
                            self.error = Some(format!("Could not start redaction: {error}"))
                        }
                    }
                }
            }
        }
        if redaction.find_open
            && !source_changed
            && redaction.saving.is_none()
            && self.confirm.is_none()
        {
            self.redaction_find(&ctx, &mut redaction);
        }
        self.redaction = Some(redaction);
        if close {
            if self.has_redaction_marks() {
                self.confirm = Some(super::Pending::ExitRedaction);
            } else {
                self.discard_redaction();
            }
        }
    }
    fn redaction_find(&mut self, ctx: &egui::Context, draft: &mut Redaction) {
        let query = &mut draft.find_query;
        let mut find = false;
        let mut apply = false;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("redaction-find")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 42.0).clamp(180.0, 480.0));
            ui.heading("Find text to redact");
            ui.weak("Search uses the PDF text and available OCR.");
            ui.checkbox(&mut draft.find_pattern, "Regular expression");
            let hint = if draft.find_pattern {
                "Pattern"
            } else {
                "Word or phrase"
            };
            let input = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text(hint)
                    .char_limit(2000),
            );
            if let Some(error) = &draft.find_error {
                ui.label(error);
            }
            find = ui.button("Find matches").clicked()
                || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            let current = query.trim() == self.search.query
                && draft.find_pattern == self.search.pattern.is_some();
            if current && let Some(matches) = &mut self.search.redaction_matches {
                if self.search.done {
                    ui.label(format!("{} matches", matches.len()));
                } else {
                    ui.label(format!(
                        "Searching… {} pages checked",
                        self.search.pages_done
                    ));
                }
                if !matches.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Select all").clicked() {
                            matches.iter_mut().for_each(|hit| hit.checked = true);
                        }
                        if ui.button("Clear selection").clicked() {
                            matches.iter_mut().for_each(|hit| hit.checked = false);
                        }
                    });
                    egui::ScrollArea::vertical()
                        .max_height((ctx.content_rect().height() * 0.4).min(280.0))
                        .show(ui, |ui| {
                            for hit in matches.iter_mut() {
                                ui.checkbox(
                                    &mut hit.checked,
                                    format!("Page {} · {}", hit.page + 1, hit.excerpt),
                                );
                            }
                        });
                    apply = ui
                        .add_enabled(
                            self.search.done && matches.iter().any(|hit| hit.checked),
                            egui::Button::new("Mark selected matches"),
                        )
                        .clicked();
                }
            }
            close = ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        if find && !query.trim().is_empty() {
            let pattern = if draft.find_pattern {
                match atelier_view::SearchPattern::new(query.trim()) {
                    Ok(pattern) => Some(pattern),
                    Err(_) => {
                        draft.find_error = Some(
                            "Invalid regular expression. Check its syntax and try again.".into(),
                        );
                        return;
                    }
                }
            } else {
                None
            };
            draft.find_error = None;
            self.start_search_with_pattern(query.trim().to_owned(), pattern);
            self.search.redaction_matches = Some(Vec::new());
        } else if apply && let Some(matches) = &mut self.search.redaction_matches {
            draft.add(checked_marks(matches));
            matches.iter_mut().for_each(|hit| hit.checked = false);
            draft.find_open = false;
        } else if close {
            draft.find_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::quality_tests::{fixture, toolbar_click, toolbar_control_bounds};
    use super::*;

    fn draft_viewer() -> Viewer {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut viewer = Viewer::blank(
            ctx,
            crate::settings::Settings {
                check_updates: false,
                orient_on_open: false,
                ocr: false,
                ..Default::default()
            },
        );
        viewer.open_bytes(fixture(1), "Draft.pdf".into(), None);
        viewer.open_redaction();
        let draft = viewer.redaction.as_mut().unwrap();
        draft.marks.insert(
            0,
            vec![Rect::from_min_max(
                egui::pos2(0.1, 0.2),
                egui::pos2(0.5, 0.3),
            )],
        );
        draft.history.push(vec![(0, 0)]);
        draft.mode = ExportMode::Raster;
        viewer
    }

    #[test]
    fn redacted_copies_do_not_retain_editable_project_source() {
        let source =
            Document::open(crate::app::creator::project_fixture("Private project text")).unwrap();
        let marks = Marks::from([(
            0,
            vec![Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))],
        )]);
        for bytes in [
            vector::vector_copy(&source, &marks).unwrap(),
            raster_copy(&source, &marks).unwrap(),
        ] {
            let output = Document::open(bytes).unwrap();
            assert!(output.catalog().unwrap().get(b"AtelierProject").is_none());
            assert!(output.catalog().unwrap().get(b"AtelierLayout").is_none());
        }
    }

    #[test]
    fn context_actions_pick_embedded_image_pixels_and_add_text_and_image_marks() {
        use atelier_raster::Point;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut viewer = Viewer::blank(
            ctx.clone(),
            crate::settings::Settings {
                check_updates: false,
                orient_on_open: false,
                ocr: false,
                ..Default::default()
            },
        );
        let base = empty_pdf().unwrap();
        let mut update = base.update();
        let (image, _) = image_page(
            &mut update,
            vec![255, 0, 0, 0, 255, 0],
            [2, 1],
            [200.0, 200.0],
            vec![],
        );
        set_page_tree(&mut update, vec![Object::Reference(image.page)]);
        viewer.open_bytes(
            update.to_compact_bytes(&HashSet::new()).unwrap(),
            "Image.pdf".into(),
            None,
        );
        let open = viewer.open.as_ref().unwrap();
        let page = &open.doc.pages().unwrap()[0];
        let point = Point::new(100.0, 100.0);
        let picked = atelier_render::image_at(&open.doc, page, point)
            .unwrap()
            .unwrap();
        assert_eq!((picked.width, picked.height), (2, 1));
        assert_eq!(picked.data, [255, 0, 0, 255, 0, 255, 0, 255]);

        let draw_menu = |viewer: &mut Viewer, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| viewer.context_menu(ui),
            );
            output.textures_delta.clear();
            toolbar_control_bounds(&output)
        };
        let p = open.layout.user_to_layout(0).unwrap().apply(point);
        viewer.menu_target_at(p.x, p.y);
        let bounds = draw_menu(&mut viewer, vec![]);
        assert!(bounds.contains_key("Copy image") && bounds.contains_key("Save image as PNG…"));
        draw_menu(&mut viewer, toolbar_click(bounds["Redact image"].center()));
        assert!(viewer.has_redaction_marks());
        assert_eq!(viewer.redaction.as_ref().unwrap().marks[&0].len(), 1);

        viewer.open_bytes(fixture(1), "Text.pdf".into(), None);
        let open = viewer.open.as_mut().unwrap();
        let page = &open.doc.pages().unwrap()[0];
        let text = Arc::new(atelier_render::extract_text(&open.doc, page).unwrap());
        let point = text.glyphs[0]
            .quad
            .iter()
            .copied()
            .fold(Point::new(0.0, 0.0), |a, b| a + b)
            * 0.25;
        viewer.selection = Some(atelier_view::Selection {
            anchor: atelier_view::Caret { page: 0, index: 0 },
            focus: atelier_view::Caret {
                page: 0,
                index: text.glyphs.len(),
            },
        });
        let p = open.layout.user_to_layout(0).unwrap().apply(point);
        open.text.insert(0, text);
        viewer.menu_target_at(p.x, p.y);
        let bounds = draw_menu(&mut viewer, vec![]);
        draw_menu(
            &mut viewer,
            toolbar_click(bounds["Redact selected text"].center()),
        );
        assert!(viewer.has_redaction_marks());
        assert!(viewer.selection.is_none());
    }

    #[test]
    fn find_and_mark_only_reviewed_matches_across_pages() {
        check_reviewed_matches("search fixture", false);
        check_reviewed_matches(r"search\s+fixture", true);
    }

    fn check_reviewed_matches(query: &str, pattern: bool) {
        let mut viewer = draft_viewer();
        viewer.open_bytes(fixture(2), "Two pages.pdf".into(), None);
        viewer.open_redaction();
        let ctx = viewer.ctx.clone();
        let draw = |viewer: &mut Viewer, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(320.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| viewer.redaction_bar(ui),
            );
            output.textures_delta.clear();
            toolbar_control_bounds(&output)
        };
        let layout = draw(&mut viewer, vec![]);
        draw(&mut viewer, toolbar_click(layout["Find text…"].center()));
        let draft = viewer.redaction.as_mut().unwrap();
        draft.find_query = query.into();
        draft.find_pattern = pattern;
        let dialog = draw(&mut viewer, vec![]);
        draw(&mut viewer, toolbar_click(dialog["Find matches"].center()));
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !viewer.search.done {
            assert!(
                std::time::Instant::now() < limit,
                "redaction search did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            viewer.receive();
        }
        let matches = viewer.search.redaction_matches.as_ref().unwrap();
        assert_eq!(
            matches.iter().map(|hit| hit.page).collect::<Vec<_>>(),
            [0, 1]
        );
        assert!(checked_marks(matches).is_empty());
        let dialog = draw(&mut viewer, vec![]);
        let first = dialog
            .iter()
            .find(|(label, _)| label.starts_with("Page 1 ·"))
            .unwrap()
            .1;
        draw(&mut viewer, toolbar_click(first.center()));
        let dialog = draw(&mut viewer, vec![]);
        draw(
            &mut viewer,
            toolbar_click(dialog["Mark selected matches"].center()),
        );
        let draft = viewer.redaction.as_ref().unwrap();
        assert!(draft.has_marks());
        assert_eq!(draft.marks.keys().copied().collect::<Vec<_>>(), [0]);
        let copy =
            Document::open(vector::vector_copy(&draft.source, &draft.marks).unwrap()).unwrap();
        let pages = copy.pages().unwrap();
        let contents = |i: usize| {
            atelier_render::extract_text(&copy, &pages[i])
                .unwrap()
                .plain_text()
        };
        assert!(!contents(0).contains("search fixture"));
        assert!(contents(1).contains("search fixture"));
        viewer.undo_redaction_mark();
        assert!(!viewer.has_redaction_marks());
    }

    #[test]
    fn pending_redactions_follow_their_tab_and_keep_undo_history() {
        let mut viewer = draft_viewer();
        let original = viewer.redaction.as_ref().unwrap().marks.clone();
        viewer.confirm = Some(crate::app::Pending::ExitRedaction);
        viewer.open_bytes(fixture(1), "Other.pdf".into(), None);
        assert!(viewer.redaction.is_none());
        assert!(viewer.confirm.is_none());
        assert!(viewer.has_unsaved());
        assert!(viewer.update_has_unsaved_work());
        let moved = viewer.take_tab(0).unwrap();
        viewer.insert_tab(moved, 1);
        viewer.switch_to(0);
        assert!(viewer.redaction.is_none());
        viewer.switch_to(1);
        let draft = viewer.redaction.as_ref().unwrap();
        assert_eq!(draft.marks, original);
        assert!(draft.mode == ExportMode::Raster);
        viewer.undo_redaction_mark();
        assert!(!viewer.has_redaction_marks());
    }

    #[test]
    fn exiting_redaction_and_closing_a_background_tab_require_discard_confirmation() {
        let mut viewer = draft_viewer();
        let ctx = viewer.ctx.clone();
        let draw = |viewer: &mut Viewer, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    viewer.redaction_bar(ui);
                    viewer.confirm_window(ui.ctx());
                },
            );
            output.textures_delta.clear();
            toolbar_control_bounds(&output)
        };
        let layout = draw(&mut viewer, vec![]);
        draw(
            &mut viewer,
            toolbar_click(layout["Exit redaction"].center()),
        );
        let dialog = draw(&mut viewer, vec![]);
        assert!(viewer.has_redaction_marks());
        draw(
            &mut viewer,
            toolbar_click(dialog["Keep selections"].center()),
        );
        assert!(viewer.confirm.is_none());
        assert!(viewer.has_redaction_marks());

        viewer.open_bytes(fixture(1), "Other.pdf".into(), None);
        viewer.request_close_tab(0);
        let dialog = draw(&mut viewer, vec![]);
        assert_eq!(viewer.tabs.len(), 2);
        assert!(viewer.has_redaction_marks());
        draw(
            &mut viewer,
            toolbar_click(dialog["Discard selections"].center()),
        );
        assert_eq!(viewer.tabs.len(), 1);
        assert_eq!(viewer.open.as_ref().unwrap().name, "Other.pdf");
        assert!(viewer.confirm.is_none());
    }

    #[test]
    fn verification_rejects_unmasked_pixels_and_catalog_metadata() {
        let seed = empty_pdf().unwrap();
        let mut update = seed.update();
        let (mut expected, _) = image_page(&mut update, vec![255; 12], [2, 2], [2.0, 2.0], vec![]);
        set_page_tree(&mut update, vec![Object::Reference(expected.page)]);
        let reopen = |update: &Update<'_>| {
            Document::open(update.to_compact_bytes(&HashSet::new()).unwrap()).unwrap()
        };
        let copy = reopen(&update);
        assert!(verify_raster_copy(&copy, std::slice::from_ref(&expected)).is_ok());
        expected.masks.push([0, 0, 1, 1]);
        assert!(verify_raster_copy(&copy, std::slice::from_ref(&expected)).is_err());
        expected.masks.clear();
        let mut catalog = copy.catalog().unwrap();
        catalog.insert(
            "Lang",
            Object::String(atelier_syntax::PdfString::from_text("en")),
        );
        update.set(ObjRef::new(1, 0), Object::Dict(catalog));
        assert!(verify_raster_copy(&reopen(&update), &[expected]).is_err());
    }

    #[test]
    fn redaction_writes_only_the_painted_pixels_and_keeps_other_pages() {
        let original = Document::open(super::super::quality_tests::fixture(2)).unwrap();
        let marks = Marks::from([(
            0,
            vec![Rect::from_min_max(
                egui::pos2(0.08, 0.45),
                egui::pos2(0.83, 0.74),
            )],
        )]);
        let bytes = raster_copy(&original, &marks).unwrap();
        assert!(
            !bytes
                .windows(b"Atelier search fixture".len())
                .any(|window| window == b"Atelier search fixture")
        );
        if let Some(path) = std::env::var_os("ATELIER_QA_REDACTED_PDF") {
            std::fs::write(path, &bytes).unwrap();
        }
        let copy = Document::open(bytes).unwrap();
        assert!(!copy.catalog().unwrap().contains_key(b"AcroForm"));
        assert!(!copy.trailer().contains_key(b"Prev"));
        let pages = copy.pages().unwrap();
        assert_eq!(pages.len(), 2);
        for page in pages {
            assert!(
                atelier_render::extract_text(&copy, page)
                    .unwrap()
                    .glyphs
                    .is_empty()
            );
        }
        let rendered = atelier_render::render_page(
            &copy,
            &pages[0],
            &atelier_render::RenderOptions {
                scale: 1.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rendered.pixmap.pixel(80, 110), [0, 0, 0, 255]);
        assert_eq!(rendered.pixmap.pixel(5, 5), [255; 4]);
    }
}
