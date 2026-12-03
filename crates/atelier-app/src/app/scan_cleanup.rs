use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use atelier_raster::Transform;
use atelier_syntax::{Dict, Document, Object, Page, Stream};
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};

use super::Viewer;
use super::organize::{exposed_edge, scanner_streak_regions};

type Margins = [f64; 4];

#[derive(Default)]
struct Proposal {
    angle: f64,
    edges: Margins,
    deskew_protected: bool,
    streaks: Vec<Rect>,
}

#[derive(Default)]
struct CleanupEdit {
    angle: f64,
    crop: Margins,
    streaks: Vec<Rect>,
}

impl CleanupEdit {
    fn changed(&self) -> bool {
        self.angle != 0.0
            || !self.streaks.is_empty()
            || self.crop.iter().any(|&margin| margin > 0.0)
    }
}

pub(super) struct Cleanup {
    source: Arc<Document>,
    pages: Vec<usize>,
    proposals: Vec<Option<Proposal>>,
    analysis: mpsc::Receiver<Option<Proposal>>,
    active: usize,
    deskew: bool,
    trim_edges: bool,
    cover_streaks: bool,
    after: bool,
    margins: Margins,
    saving: Option<mpsc::Receiver<Result<PathBuf, String>>>,
}

impl Cleanup {
    pub(super) fn preview_page(&self) -> Option<usize> {
        self.pages.get(self.active).copied()
    }

    fn edit(&self, proposal: &Proposal) -> CleanupEdit {
        CleanupEdit {
            angle: if self.deskew { proposal.angle } else { 0.0 },
            crop: std::array::from_fn(|i| {
                let manual = self.margins[i] / 100.0;
                if self.trim_edges {
                    manual.max(proposal.edges[i])
                } else {
                    manual
                }
            }),
            streaks: if self.cover_streaks {
                proposal.streaks.clone()
            } else {
                Vec::new()
            },
        }
    }
}

fn analyze(doc: &Document, page: &Page) -> Option<Proposal> {
    let long_edge = page.crop_box.width().max(page.crop_box.height()).max(1.0);
    let options = atelier_render::RenderOptions {
        scale: 550.0 / long_edge,
        annotations: false,
        ..Default::default()
    };
    let rendered = atelier_render::render_page(doc, page, &options).ok()?;
    if !rendered.warnings.is_empty() {
        return None;
    }
    let (w, h) = (rendered.pixmap.width(), rendered.pixmap.height());
    let gray = atelier_view::gray_of_rgba(rendered.pixmap.data());
    let edges = [
        (exposed_edge(w, h, |x, y| gray[y * w + x]), w),
        (exposed_edge(h, w, |y, x| gray[y * w + x]), h),
        (exposed_edge(w, h, |x, y| gray[y * w + w - 1 - x]), w),
        (exposed_edge(h, w, |y, x| gray[(h - 1 - y) * w + x]), h),
    ]
    .map(|(runs, dimension)| runs.into_iter().max().unwrap_or_default() as f64 / dimension as f64);
    let deskew_protected = !match doc.get_key(&page.dict, b"Annots") {
        Ok(Object::Null) => true,
        Ok(Object::Array(items)) => items.is_empty(),
        _ => false,
    };
    Some(Proposal {
        edges,
        angle: if deskew_protected {
            0.0
        } else {
            skew_angle(&gray, w, h)
        },
        deskew_protected,
        streaks: if deskew_protected {
            Vec::new()
        } else {
            scanner_streak_regions(&gray, w, h)
        },
    })
}

/// Find the slope that concentrates dark interior marks on the fewest rows.
fn skew_angle(gray: &[u8], width: usize, height: usize) -> f64 {
    let mut marks = Vec::new();
    for y in (height / 10..height - height / 10).step_by(2) {
        for x in (width / 10..width - width / 10).step_by(2) {
            if gray[y * width + x] < 180 {
                marks.push((x as f64 - width as f64 / 2.0, y as f64));
            }
        }
    }
    if marks.len() < 100 || marks.len() > width * height / 8 {
        return 0.0;
    }
    let padding = (width / 16 + 2) as f64;
    let mut histogram = vec![0_u32; height + 2 * padding as usize];
    let mut score = |angle: f64| {
        histogram.fill(0);
        let slope = angle.to_radians().tan();
        for &(x, y) in &marks {
            histogram[(y - x * slope + padding).round() as usize] += 1;
        }
        histogram
            .iter()
            .map(|&n| u64::from(n) * u64::from(n))
            .sum::<u64>()
    };
    let baseline = score(0.0);
    let (mut best, mut degrees) = (baseline, 0.0);
    for step in -20..=20 {
        let angle = f64::from(step) / 4.0;
        let projected = score(angle);
        if projected > best {
            (best, degrees) = (projected, angle);
        }
    }
    if best * 100 > baseline * 108 {
        degrees
    } else {
        0.0
    }
}

fn page_crop(page: &Page, margins: Margins) -> Option<atelier_syntax::Rect> {
    let to_page = |u, v| {
        let (x, y) = match page.rotate {
            90 => (v, 1.0 - u),
            180 => (1.0 - u, 1.0 - v),
            270 => (1.0 - v, u),
            _ => (u, v),
        };
        (
            page.crop_box.x0 + x * page.crop_box.width(),
            page.crop_box.y1 - y * page.crop_box.height(),
        )
    };
    let [left, top, right, bottom] = margins;
    let a = to_page(left, top);
    let b = to_page(1.0 - right, 1.0 - bottom);
    atelier_syntax::Rect {
        x0: a.0.min(b.0),
        y0: a.1.min(b.1),
        x1: a.0.max(b.0),
        y1: a.1.max(b.1),
    }
    .intersect(&page.crop_box)
}

fn cleaned_pdf(doc: &Document, edits: &[(usize, CleanupEdit)]) -> atelier_syntax::Result<Vec<u8>> {
    let pages = doc.pages()?;
    let mut update = doc.update();
    for (index, edit) in edits {
        if !edit.changed() {
            continue;
        }
        let page = &pages[*index];
        let reference = page.obj_ref.ok_or_else(|| {
            atelier_syntax::Error::Unsupported("This page has no editable page object".into())
        })?;
        let mut dict = page.dict.clone();
        if edit.crop.iter().any(|&margin| margin > 0.0) {
            let crop = page_crop(page, edit.crop).ok_or_else(|| {
                atelier_syntax::Error::Structure("The crop leaves no visible page".into())
            })?;
            dict.insert(
                "CropBox",
                Object::Array(
                    [crop.x0, crop.y0, crop.x1, crop.y1]
                        .map(Object::Real)
                        .to_vec(),
                ),
            );
        }
        if edit.angle != 0.0 || !edit.streaks.is_empty() {
            let (sin, cos) = edit.angle.to_radians().sin_cos();
            let x = (page.crop_box.x0 + page.crop_box.x1) / 2.0;
            let y = (page.crop_box.y0 + page.crop_box.y1) / 2.0;
            let matrix = Transform::translate(-x, -y)
                .then(&Transform::new(cos, sin, -sin, cos, 0.0, 0.0))
                .then(&Transform::translate(x, y));
            let prefix = format!(
                "q\n{:.8} {:.8} {:.8} {:.8} {:.8} {:.8} cm\n",
                matrix.a, matrix.b, matrix.c, matrix.d, matrix.e, matrix.f
            );
            let mut data = prefix.into_bytes();
            data.extend_from_slice(b"q\n");
            data.extend(page.contents(doc)?);
            data.extend_from_slice(b"\nQ\n1 g\n");
            for streak in &edit.streaks {
                let margins = [
                    streak.min.x,
                    streak.min.y,
                    1.0 - streak.max.x,
                    1.0 - streak.max.y,
                ]
                .map(f64::from);
                if let Some(region) = page_crop(page, margins) {
                    data.extend_from_slice(
                        format!(
                            "{:.6} {:.6} {:.6} {:.6} re f\n",
                            region.x0,
                            region.y0,
                            region.width(),
                            region.height()
                        )
                        .as_bytes(),
                    );
                }
            }
            data.extend_from_slice(b"Q\n");
            let contents = update.add(Object::Stream(Stream {
                dict: Dict::new(),
                data: data.into(),
            }));
            dict.insert("Contents", Object::Reference(contents));
        }
        update.set(reference, Object::Dict(dict));
    }
    update.to_compact_bytes(&HashSet::new())
}

fn preview(ui: &mut egui::Ui, thumb: Option<&egui::TextureHandle>, size: Vec2, edit: CleanupEdit) {
    let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let Some(thumb) = thumb.filter(|thumb| thumb.size() != [1, 1]) else {
        ui.painter().text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            "Loading preview…",
            egui::FontId::default(),
            ui.visuals().text_color(),
        );
        return;
    };
    let pixels = thumb.size_vec2();
    let [left, top, right, bottom] = edit.crop.map(|v| v as f32);
    let cropped = pixels * Vec2::new(1.0 - left - right, 1.0 - top - bottom);
    let scale = (area.width() / cropped.x).min(area.height() / cropped.y);
    let visible = Rect::from_center_size(area.center(), cropped * scale);
    let painter = ui.painter().with_clip_rect(visible);
    painter.rect_filled(visible, 0.0, Color32::WHITE);
    let original = Rect::from_min_size(
        visible.min - pixels * Vec2::new(left, top) * scale,
        pixels * scale,
    );
    let rotation = egui::emath::Rot2::from_angle(-edit.angle.to_radians() as f32);
    let mut mesh = egui::Mesh::with_texture(thumb.id());
    mesh.add_rect_with_uv(
        original,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    for vertex in &mut mesh.vertices {
        vertex.pos = original.center() + rotation * (vertex.pos - original.center());
    }
    painter.add(egui::Shape::mesh(mesh));
    for streak in edit.streaks {
        let corners = [
            streak.left_top(),
            streak.right_top(),
            streak.right_bottom(),
            streak.left_bottom(),
        ];
        painter.add(egui::Shape::convex_polygon(
            corners
                .map(|p| {
                    let at = original.min + p.to_vec2() * original.size();
                    original.center() + rotation * (at - original.center())
                })
                .to_vec(),
            Color32::WHITE,
            egui::Stroke::NONE,
        ));
    }
}

impl Viewer {
    pub(super) fn start_scan_cleanup(&mut self, selected: &[usize]) {
        self.finish_editing(true);
        self.commit_ink();
        if self.open.as_ref().is_some_and(|o| o.layers_pending) {
            if !self.try_rebuild(&HashSet::new(), false) {
                return;
            }
            self.open.as_mut().unwrap().layers_pending = false;
        }
        let Some(open) = &self.open else { return };
        if open.doc.is_encrypted() || open.readers.is_some() {
            self.error = Some("Scan cleanup requires an unprotected PDF copy.".into());
            return;
        }
        if let Err(error) = open.doc.signature_write_policy().check(true) {
            self.error = Some(error.to_string());
            return;
        }
        let pages = if selected.is_empty() {
            vec![self.current_page()]
        } else {
            selected.to_vec()
        };
        let source = open.doc.clone();
        let doc = source.clone();
        let queue = pages.clone();
        let wake = self.ctx.clone();
        let viewport = self.viewport;
        let (sender, analysis) = mpsc::channel();
        if let Err(error) = std::thread::Builder::new()
            .name("scan-cleanup".into())
            .spawn(move || {
                let Ok(pages) = doc.pages() else { return };
                for index in queue {
                    let proposal = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        pages.get(index).and_then(|page| analyze(&doc, page))
                    }))
                    .ok()
                    .flatten();
                    if sender.send(proposal).is_err() {
                        return;
                    }
                    wake.request_repaint_of(viewport);
                }
            })
        {
            self.error = Some(format!("Could not analyze the scans: {error}"));
            return;
        }
        self.scan_cleanup = Some(Cleanup {
            source,
            pages,
            analysis,
            proposals: Vec::new(),
            active: 0,
            deskew: true,
            trim_edges: true,
            cover_streaks: false,
            after: true,
            margins: [0.0; 4],
            saving: None,
        });
    }

    pub(super) fn scan_cleanup_window(&mut self, ctx: &egui::Context) {
        let Some(mut cleanup) = self.scan_cleanup.take() else {
            return;
        };
        let Some(open) = &self.open else { return };
        if !Arc::ptr_eq(&open.doc, &cleanup.source) || !self.organize.grid {
            self.notice = Some("The document changed. Open Scan cleanup again.".into());
            return;
        }
        if let Some(saving) = &cleanup.saving {
            match saving.try_recv() {
                Ok(Ok(path)) => {
                    self.notice = Some(format!(
                        "Saved cleaned copy as {}.",
                        super::display_name(&path)
                    ));
                    return;
                }
                Ok(Err(error)) => {
                    self.error = Some(error);
                    cleanup.saving = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("The scan cleanup worker stopped.".into());
                    cleanup.saving = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let count = cleanup.pages.len();
        while cleanup.proposals.len() < count {
            match cleanup.analysis.try_recv() {
                Ok(proposal) => cleanup.proposals.push(proposal),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    cleanup.proposals.resize_with(count, || None)
                }
            }
        }
        let ready = cleanup.proposals.len();
        let mut close = false;
        let mut save = false;
        egui::Modal::new(egui::Id::unique("scan-cleanup")).show(ctx, |ui| {
            ui.heading("Scan cleanup");
            if cleanup.saving.is_some() {
                ui.spinner();
                ui.label("Saving cleaned copy…");
                return;
            }
            if ready < count {
                ui.label(format!("Analyzed {ready} of {count} pages"));
                ui.spinner();
            } else {
                let skipped = cleanup.proposals.iter().filter(|item| item.is_none()).count();
                if skipped > 0 { ui.weak(format!("{skipped} pages could not be analyzed and will be kept.")); }
            }
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut cleanup.deskew, "Deskew");
                ui.checkbox(&mut cleanup.trim_edges, "Trim exposed edges");
                ui.checkbox(&mut cleanup.cover_streaks, "Cover narrow streaks")
                    .on_hover_text("See the After preview. A covered stripe can also hide marks underneath.");
            });
            ui.horizontal_wrapped(|ui| {
                for (label, margin) in ["Left", "Top", "Right", "Bottom"].into_iter().zip(&mut cleanup.margins) {
                    ui.add(egui::DragValue::new(margin).range(0.0..=45.0).speed(0.2).prefix(format!("{label} ")).suffix("%"));
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(cleanup.active > 0, egui::Button::new("Previous")).clicked() { cleanup.active -= 1; }
                if ui.add_enabled(cleanup.active + 1 < count, egui::Button::new("Next")).clicked() { cleanup.active += 1; }
                ui.label(format!("Page {}", cleanup.pages[cleanup.active] + 1));
                ui.selectable_value(&mut cleanup.after, false, "Before");
                ui.selectable_value(&mut cleanup.after, true, "After");
            });
            let empty = Proposal::default();
            let plan = cleanup.proposals.get(cleanup.active).and_then(Option::as_ref).unwrap_or(&empty);
            if plan.deskew_protected {
                ui.weak("Crop is available for this page. Deskew is paused to keep its annotations aligned.");
            } else if cleanup.deskew {
                ui.weak(format!("Deskew correction {:.2}°", plan.angle));
            }
            let size = ctx.content_rect().size();
            let edit = if cleanup.after { cleanup.edit(plan) } else { CleanupEdit::default() };
            preview(ui, open.thumbs.get(&cleanup.pages[cleanup.active]), Vec2::new(
                (size.x - 70.0).clamp(200.0, 560.0), (size.y * 0.50).clamp(140.0, 450.0)
            ), edit);
            ui.horizontal(|ui| {
                let any_edit = ready == count && cleanup.proposals.iter().flatten().any(|plan| cleanup.edit(plan).changed());
                save = ui.add_enabled(any_edit, egui::Button::new("Save cleaned copy…")).clicked();
                close = ui.button("Close").clicked();
            });
        });
        if save {
            let stem = open.name.strip_suffix(".pdf").unwrap_or(&open.name);
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("PDF documents", &["pdf"])
                .set_file_name(format!("{stem} (cleaned).pdf"))
                .save_file()
            {
                if open
                    .path
                    .as_ref()
                    .is_some_and(|source| crate::recent::same_file(source, &path))
                {
                    self.error = Some("Choose a separate filename for the cleaned copy.".into());
                } else {
                    let edits: Vec<_> = cleanup
                        .pages
                        .iter()
                        .copied()
                        .zip(&cleanup.proposals)
                        .filter_map(|(page, plan)| {
                            plan.as_ref().map(|plan| (page, cleanup.edit(plan)))
                        })
                        .collect();
                    let source = cleanup.source.clone();
                    let pending_ocr = open.layers_pending.then(|| open.session.clone());
                    let wake = ctx.clone();
                    let viewport = self.viewport;
                    let (sender, receiver) = mpsc::channel();
                    match std::thread::Builder::new()
                        .name("save-cleaned-scan".into())
                        .spawn(move || {
                            let source = pending_ocr.map_or(Ok(source), |session| {
                                session.build().map(|built| built.doc)
                            });
                            let result = source
                                .and_then(|source| cleaned_pdf(&source, &edits))
                                .map_err(|e| e.to_string())
                                .and_then(|bytes| {
                                    super::write_replacing(&path, &bytes).map_err(|e| e.to_string())
                                })
                                .map(|()| path);
                            let _ = sender.send(result);
                            wake.request_repaint_of(viewport);
                        }) {
                        Ok(_) => cleanup.saving = Some(receiver),
                        Err(error) => {
                            self.error = Some(format!("Could not save the cleaned copy: {error}"))
                        }
                    }
                }
            }
        }
        if !close {
            self.scan_cleanup = Some(cleanup);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_scan_skew_and_reopens_a_cropped_copy_with_text_intact() {
        let mut pixels = vec![255; 400 * 500];
        for base in 2..9 {
            for x in 40..360 {
                let y = base * 45 + x / 16;
                pixels[y * 400 + x] = 30;
                pixels[(y + 1) * 400 + x] = 30;
            }
        }
        let angle = skew_angle(&pixels, 400, 500);
        assert!((angle - 3.58).abs() < 0.8, "estimated {angle}");
        let source = Document::open(super::super::quality_tests::fixture(2)).unwrap();
        let bytes = cleaned_pdf(
            &source,
            &[(
                1,
                CleanupEdit {
                    angle,
                    crop: [0.05, 0.10, 0.05, 0.1],
                    ..Default::default()
                },
            )],
        )
        .unwrap();
        let copy = Document::open(bytes).unwrap();
        let pages = copy.pages().unwrap();
        assert_eq!(pages[0].crop_box, source.pages().unwrap()[0].crop_box);
        assert_eq!(pages[1].crop_box.width(), 180.0);
        assert_eq!(pages[1].crop_box.height(), 160.0);
        let text = atelier_render::extract_text(&copy, &pages[1]).unwrap();
        assert!(!text.glyphs.is_empty());
        assert!(
            atelier_render::render_page(&copy, &pages[1], &Default::default())
                .unwrap()
                .warnings
                .is_empty()
        );
    }

    #[test]
    fn crop_margins_use_the_displayed_edges_of_a_rotated_page() {
        let doc = Document::open(super::super::quality_tests::fixture(1)).unwrap();
        let mut page = doc.pages().unwrap()[0].clone();
        page.rotate = 90;
        let crop = page_crop(&page, [0.10, 0.20, 0.0, 0.0]).unwrap();
        assert_eq!((crop.x0, crop.y0), (40.0, 20.0));
        assert_eq!((crop.x1, crop.y1), (200.0, 200.0));
    }
}
