use std::collections::BTreeMap;
use std::sync::mpsc;

use atelier_syntax::Document;
use eframe::egui::{self, Color32, Rect, TextureHandle};

use super::Viewer;

type PagePair = [usize; 2];

struct Sheet {
    picture: egui::ColorImage,
    text: String,
}

struct Pair {
    images: [TextureHandle; 2],
    added: Vec<String>,
    removed: Vec<String>,
    text_available: bool,
}

enum Update {
    Ready(PagePair),
    Rendered(PagePair, Result<Box<[Sheet; 2]>, String>),
    Failed(String),
    Matched(PagePair, Option<usize>),
}

enum Request {
    Render(PagePair),
    Match(PagePair),
}

pub(super) struct Comparison {
    names: [String; 2],
    pages: PagePair,
    counts: PagePair,
    displayed: Option<Pair>,
    request: mpsc::Sender<Request>,
    updates: mpsc::Receiver<Update>,
    linked: bool,
    overlay: bool,
    opacity: f32,
    zoom: f32,
    error: Option<String>,
    matching: bool,
    match_note: Option<&'static str>,
}

fn render(doc: &Document, index: usize) -> Result<Sheet, String> {
    let pages = doc.pages().map_err(|error| error.to_string())?;
    let page = pages.get(index).ok_or("Missing comparison page")?;
    let longest = page.crop_box.width().max(page.crop_box.height()).max(1.0);
    let options = atelier_render::RenderOptions {
        scale: 1024.0 / longest,
        ..Default::default()
    };
    let rendered =
        atelier_render::render_page(doc, page, &options).map_err(|error| error.to_string())?;
    if let Some(warning) = rendered.warnings.first() {
        return Err(format!(
            "Page {} could not be compared reliably: {warning}",
            index + 1
        ));
    }
    let pixmap = rendered.pixmap;
    Ok(Sheet {
        picture: egui::ColorImage::from_rgba_premultiplied(
            [pixmap.width(), pixmap.height()],
            pixmap.data(),
        ),
        text: atelier_render::extract_text(doc, page)
            .map_or_else(|_| String::new(), |text| text.plain_text()),
    })
}

fn word_changes(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    fn counts(text: &str) -> BTreeMap<&str, i32> {
        let mut words = BTreeMap::new();
        for word in text.split_whitespace().take(100_000) {
            *words.entry(word).or_insert(0) += 1;
        }
        words
    }
    fn extras<'a>(from: &'a str, other: &'a str) -> Vec<String> {
        let mut other = counts(other);
        let mut output = Vec::new();
        for word in from.split_whitespace().take(100_000) {
            let remaining = other.entry(word).or_insert(0);
            if *remaining > 0 {
                *remaining -= 1;
            } else {
                output.push(word.chars().take(100).collect());
                if output.len() == 50 {
                    break;
                }
            }
        }
        output
    }
    (extras(after, before), extras(before, after))
}

fn matching_page(left: &Document, right: &Document, current: PagePair) -> Option<usize> {
    fn terms(doc: &Document, page: &atelier_syntax::Page) -> std::collections::BTreeSet<String> {
        atelier_render::extract_text(doc, page)
            .ok()
            .map_or_else(Default::default, |text| {
                text.plain_text()
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|word| word.chars().count() >= 3)
                    .take(5000)
                    .map(str::to_lowercase)
                    .collect()
            })
    }
    let left = terms(left, left.pages().ok()?.get(current[0])?);
    if left.len() < 5 {
        return None;
    }
    let pages = right.pages().ok()?;
    let start = current[1].saturating_sub(12);
    let end = (current[1] + 13).min(pages.len());
    (start..end)
        .filter_map(|index| {
            let words = terms(right, &pages[index]);
            let overlap = left.intersection(&words).count();
            let score = overlap * 1000 / (left.len() + words.len() - overlap);
            (score >= 550).then_some((score, std::cmp::Reverse(index.abs_diff(current[1])), index))
        })
        .max()
        .map(|(_, _, index)| index)
}

impl Comparison {
    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.updates.try_recv() {
            match event {
                Update::Ready(counts) => {
                    self.counts = counts;
                    self.pages[0] = self.pages[0].min(counts[0] - 1);
                    self.pages[1] = self.pages[0].min(counts[1] - 1);
                    self.request_current();
                }
                Update::Failed(error) => self.error = Some(error),
                Update::Matched(pages, found) => {
                    self.matching = false;
                    if self.pages == pages {
                        if let Some(index) = found {
                            self.pages[1] = index;
                            self.request_current();
                            self.match_note = Some("Matched by selectable text.");
                        } else {
                            if self.displayed.is_none() {
                                self.request_current();
                            }
                            self.match_note =
                                Some("No nearby text match. Choose the right-hand page manually.");
                        }
                    }
                }
                Update::Rendered(pages, result) if pages == self.pages => match result {
                    Ok(sheets) => {
                        let [left, right] = *sheets;
                        let (added, removed) = word_changes(&left.text, &right.text);
                        let text_available =
                            !left.text.trim().is_empty() && !right.text.trim().is_empty();
                        let images = [left, right].map(|sheet| {
                            ctx.load_texture(
                                "comparison page",
                                sheet.picture,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                        self.displayed = Some(Pair {
                            images,
                            added,
                            removed,
                            text_available,
                        });
                    }
                    Err(error) => self.error = Some(error),
                },
                Update::Rendered(..) => {}
            }
        }
    }

    fn request_current(&mut self) {
        self.displayed = None;
        self.error = None;
        self.matching = false;
        self.match_note = None;
        if self.request.send(Request::Render(self.pages)).is_err() {
            self.error = Some("The comparison worker stopped.".into());
        }
    }
}

impl Viewer {
    pub(super) fn start_compare(&mut self) {
        self.finish_editing(true);
        self.commit_ink();
        let Some(open) = &self.open else { return };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF documents", &["pdf"])
            .pick_file()
        else {
            return;
        };
        let source = open.doc.clone();
        let names = [open.name.clone(), super::display_name(&path)];
        let wake = self.ctx.clone();
        let viewport = self.viewport;
        let (reply, updates) = mpsc::channel();
        let (request, queue) = mpsc::channel::<Request>();
        let worker = std::thread::Builder::new()
            .name("compare-pdfs".into())
            .spawn(move || {
                let notify = |event| {
                    let sent = reply.send(event).is_ok();
                    wake.request_repaint_of(viewport);
                    sent
                };
                let other = match std::fs::read(&path)
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| Document::open(bytes).map_err(|error| error.to_string()))
                {
                    Ok(doc) => doc,
                    Err(error) => {
                        notify(Update::Failed(format!(
                            "Could not open the comparison PDF: {error}"
                        )));
                        return;
                    }
                };
                let counts =
                    [source.pages(), other.pages()].map(|pages| pages.map_or(0, <[_]>::len));
                if counts.contains(&0) {
                    notify(Update::Failed(
                        "Both PDFs need at least one readable page.".into(),
                    ));
                    return;
                }
                if !notify(Update::Ready(counts)) {
                    return;
                }
                while let Ok(first) = queue.recv() {
                    let pages = match queue.try_iter().last().unwrap_or(first) {
                        Request::Render(pages) => pages,
                        Request::Match(pages) => {
                            let found =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    matching_page(&source, &other, pages)
                                }))
                                .ok()
                                .flatten();
                            if !notify(Update::Matched(pages, found)) {
                                return;
                            }
                            continue;
                        }
                    };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let left = render(&source, pages[0])?;
                        let right = render(&other, pages[1])?;
                        Ok(Box::new([left, right]))
                    }))
                    .unwrap_or_else(|_| Err("A comparison page could not be rendered.".into()));
                    if !notify(Update::Rendered(pages, result)) {
                        return;
                    }
                }
            });
        if let Err(error) = worker {
            self.error = Some(format!("Could not start the comparison: {error}"));
            return;
        }
        self.canvas_tools = Some(super::CanvasTools::Review);
        self.compare = Some(Comparison {
            names,
            pages: [self.current_page(), 0],
            counts: [0; 2],
            displayed: None,
            request,
            updates,
            linked: true,
            overlay: false,
            opacity: 0.5,
            zoom: 1.0,
            error: None,
            matching: false,
            match_note: None,
        });
    }

    pub(super) fn compare_canvas(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(comparison) = &mut self.compare else {
            return false;
        };
        comparison.poll(ui.ctx());
        let mut close = false;
        let preview_height = (ui.available_height() * 0.68).max(40.0);
        egui::Frame::central_panel(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Compare PDFs");
                close = ui.button("Back to Review").clicked();
            });
            if comparison.counts == [0; 2] {
                if let Some(error) = &comparison.error { ui.label(error); }
                else { ui.spinner(); ui.label("Opening comparison PDF…"); }
                return;
            }
            let old = comparison.pages;
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut comparison.linked, "Link page navigation");
                ui.checkbox(&mut comparison.overlay, "Overlay");
                ui.add(egui::Slider::new(&mut comparison.zoom, 0.7..=2.5).text("Preview zoom"));
                if comparison.overlay {
                    ui.add(egui::Slider::new(&mut comparison.opacity, 0.0..=1.0).text("Overlay opacity"));
                }
            });
            ui.horizontal_wrapped(|ui| {
                for index in 0..2 {
                    let count = comparison.counts[index];
                    let mut number = comparison.pages[index] + 1;
                    ui.label(format!("{} · page", comparison.names[index]));
                    if ui.add(egui::DragValue::new(&mut number).range(1..=count)).changed() {
                        comparison.pages[index] = number - 1;
                        if comparison.linked {
                            let delta = comparison.pages[index] as isize - old[index] as isize;
                            comparison.pages[1-index] = old[1-index].saturating_add_signed(delta).min(comparison.counts[1-index] - 1);
                        }
                    }
                    ui.weak(format!("of {count}"));
                }
            });
            if old != comparison.pages { comparison.request_current(); }
            if ui.add_enabled(!comparison.matching, egui::Button::new("Match right page by text")).clicked() {
                comparison.matching = comparison.request.send(Request::Match(comparison.pages)).is_ok();
            }
            if let Some(note) = comparison.match_note { ui.weak(note); }
            if let Some(error) = &comparison.error { ui.label(error); }
            let Some(pair) = &comparison.displayed else {
                if comparison.error.is_none() { ui.spinner(); }
                return;
            };
            let width = ui.available_width().min(1000.0) * comparison.zoom;
            let columns = if comparison.overlay { 1.0 } else { 2.0 };
            let column = (width / columns - 6.0).max(120.0);
            egui::ScrollArea::both().max_height(preview_height).show(ui, |ui| {
                let sizes = pair.images.each_ref().map(|image| image.size_vec2() * (column / image.size_vec2().max_elem()));
                if comparison.overlay {
                    let size = sizes[0].max(sizes[1]);
                    let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().rect_filled(area, 0.0, Color32::WHITE);
                    for (index, image) in pair.images.iter().enumerate() {
                        ui.painter().image(image.id(), Rect::from_min_size(area.min, sizes[index]),
                            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            Color32::WHITE.gamma_multiply(if index == 0 { 1.0 } else { comparison.opacity }));
                    }
                } else {
                    ui.horizontal_top(|ui| {
                        for (index, image) in pair.images.iter().enumerate() {
                            ui.image((image.id(), sizes[index]));
                        }
                    });
                }
            });
            ui.collapsing("Text changes", |ui| {
                if !pair.text_available {
                    ui.weak("This page pair has limited selectable text. The visual comparison is available.");
                }
                if pair.added.is_empty() && pair.removed.is_empty() && pair.text_available {
                    ui.label("The two pages contain the same words.");
                }
                if !pair.removed.is_empty() { ui.label(format!("Only on the left: {}", pair.removed.join(" "))); }
                if !pair.added.is_empty() { ui.label(format!("Only on the right: {}", pair.added.join(" "))); }
            });
        });
        if close {
            self.compare = None;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_counts_repeated_words_and_renders_a_page() {
        let (added, removed) = word_changes("total total old", "total new");
        assert_eq!(added, ["new"]);
        assert_eq!(removed, ["total", "old"]);
        let doc = Document::open(super::super::quality_tests::fixture(1)).unwrap();
        let sheet = render(&doc, 0).unwrap();
        assert!(sheet.text.contains("Atelier"));
        assert_eq!(sheet.picture.size, [1024, 1024]);
    }
}
