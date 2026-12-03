//! Editable PDF projects with typeset content and non-printing layout guides.

use atelier_raster::Point;
use atelier_syntax::{Document, Name, Object, Rect};
use eframe::egui;

use super::Viewer;

mod blocks;
mod canvas;
pub(super) use canvas::Canvas;
mod flow;
mod surface_text;
mod table;
mod table_surface;
use blocks::Block;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Paper {
    Letter,
    A4,
    Legal,
}

impl Paper {
    fn label(self) -> &'static str {
        match self {
            Self::Letter => "US Letter",
            Self::A4 => "A4",
            Self::Legal => "US Legal",
        }
    }

    fn size(self) -> (f64, f64) {
        match self {
            Self::Letter => (612.0, 792.0),
            Self::A4 => (595.28, 841.89),
            Self::Legal => (612.0, 1008.0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Typeface {
    Helvetica,
    Times,
    Courier,
}

impl Typeface {
    fn name(self) -> &'static str {
        match self {
            Self::Helvetica => "Helvetica",
            Self::Times => "Times-Roman",
            Self::Courier => "Courier",
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Guides {
    margins: [f64; 4],
    columns: usize,
    gutter: f64,
    baseline: f64,
    font_size: f64,
}

impl Guides {
    fn available(&self, w: f64, h: f64) -> Option<(f64, usize)> {
        let [top, right, bottom, left] = self.margins;
        let column =
            (w - left - right - self.gutter * (self.columns - 1) as f64) / self.columns as f64;
        let height = h - top - bottom;
        (column >= self.font_size && height >= self.baseline && self.baseline >= self.font_size)
            .then(|| (column, (height / self.baseline).floor() as usize))
    }

    fn object(&self) -> Object {
        let [top, right, bottom, left] = self.margins;
        numbers(&[
            top,
            right,
            bottom,
            left,
            self.columns as f64,
            self.gutter,
            self.baseline,
            self.font_size,
        ])
    }

    pub(super) fn read(doc: &Document) -> Option<Self> {
        let value = doc.get_key(&doc.catalog().ok()?, b"AtelierLayout").ok()?;
        let [
            top,
            right,
            bottom,
            left,
            columns,
            gutter,
            baseline,
            font_size,
        ] = <&[Object; 8]>::try_from(value.as_array()?)
            .ok()?
            .each_ref()
            .map(Object::as_f64);
        let margins = [top?, right?, bottom?, left?];
        let (columns, gutter, baseline, font_size) = (columns?, gutter?, baseline?, font_size?);
        if !margins.iter().all(|m| (0.0..=360.0).contains(m))
            || !(1.0..=4.0).contains(&columns)
            || columns.fract() != 0.0
            || !(0.0..=144.0).contains(&gutter)
            || !(6.0..=96.0).contains(&font_size)
            || !(font_size..=144.0).contains(&baseline)
        {
            return None;
        }
        Some(Self {
            margins,
            columns: columns as usize,
            gutter,
            baseline,
            font_size,
        })
    }

    pub(super) fn paint(
        &self,
        painter: &egui::Painter,
        crop: Rect,
        project: impl Fn(Point) -> egui::Pos2,
    ) {
        let Some((column, rows)) = self.available(crop.width(), crop.height()) else {
            return;
        };
        let [top, _, bottom, left] = self.margins;
        let top = crop.y1 - top;
        let bottom = crop.y0 + bottom;
        let border = egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(44, 117, 214, 155),
        );
        let baseline =
            egui::Stroke::new(0.6, egui::Color32::from_rgba_unmultiplied(44, 117, 214, 80));
        for i in 0..self.columns {
            let x = crop.x0 + left + i as f64 * (column + self.gutter);
            let project = |x, y| project(Point::new(x, y));
            let rect = egui::Rect::from_two_pos(project(x, bottom), project(x + column, top));
            painter.rect_stroke(rect, 0.0, border, egui::StrokeKind::Inside);
            if project(x, top).distance(project(x, top - self.baseline)) >= 3.0 {
                for row in 0..rows.min(500) {
                    let y = top - self.font_size - row as f64 * self.baseline;
                    painter.line_segment([project(x, y), project(x + column, y)], baseline);
                }
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Creator {
    paper: Paper,
    landscape: bool,
    font: Typeface,
    guides: Guides,
    blocks: Vec<Block>,
    edit_source: Option<std::sync::Arc<Document>>,
    legacy: bool,
    error: Option<String>,
}

impl Default for Creator {
    fn default() -> Self {
        Self {
            paper: Paper::Letter,
            landscape: false,
            font: Typeface::Helvetica,
            guides: Guides {
                margins: [54.0; 4],
                columns: 1,
                gutter: 18.0,
                baseline: 16.0,
                font_size: 12.0,
            },
            blocks: vec![Block::text(String::new())],
            edit_source: None,
            legacy: false,
            error: None,
        }
    }
}

fn name(value: &str) -> Object {
    Object::Name(Name::new(value))
}

fn numbers(values: &[f64]) -> Object {
    Object::Array(values.iter().copied().map(Object::Real).collect())
}

impl Creator {
    fn size(&self) -> (f64, f64) {
        let (w, h) = self.paper.size();
        if self.landscape { (h, w) } else { (w, h) }
    }

    fn build(&self) -> Result<Vec<u8>, String> {
        let seed = if let Some(source) = &self.edit_source {
            return flow::build(self, source, true);
        } else {
            super::redact::empty_pdf().map_err(|e| e.to_string())?
        };
        flow::build(self, &seed, false)
    }

    fn read(source: std::sync::Arc<Document>) -> Option<Self> {
        let guides = Guides::read(&source)?;
        let pages = source.pages().ok()?;
        let page = pages.first()?;
        let (w, h) = (page.media_box.width(), page.media_box.height());
        let landscape = w > h;
        let (short, long) = if landscape { (h, w) } else { (w, h) };
        let paper = [Paper::Letter, Paper::A4, Paper::Legal]
            .into_iter()
            .find(|paper| {
                let (pw, ph) = paper.size();
                (pw - short).abs() < 0.1 && (ph - long).abs() < 0.1
            })?;
        let catalog = source.catalog().ok()?;
        let (font, blocks, legacy) = if let Some(value) = catalog.get(b"AtelierProject") {
            let project = source.resolve_dict(value).ok()?;
            if project.get(b"Version")?.as_i64()? != 1 {
                return None;
            }
            let font = [Typeface::Helvetica, Typeface::Times, Typeface::Courier]
                .into_iter()
                .find(|font| {
                    project
                        .get(b"Typeface")
                        .and_then(Object::as_name)
                        .is_some_and(|n| n.as_bytes() == font.name().as_bytes())
                })?;
            let raw = source.get_key(&project, b"Blocks").ok()?;
            let values = raw.as_array()?;
            if values.is_empty() || values.len() > blocks::MAX_BLOCKS {
                return None;
            }
            let mut image_budget = blocks::MAX_PROJECT_IMAGE_PIXELS;
            let blocks = values
                .iter()
                .map(|item| Block::read(&source, item, &mut image_budget))
                .collect::<Option<Vec<_>>>()?;
            (font, blocks, false)
        } else {
            if !flow::owns_pages(&source, true) {
                return None;
            }
            let fonts = source.get_key(&page.resources, b"Font").ok()?;
            let font = source.resolve_dict(fonts.as_dict()?.get(b"Body")?).ok()?;
            let font = [Typeface::Helvetica, Typeface::Times, Typeface::Courier]
                .into_iter()
                .find(|kind| {
                    font.get(b"BaseFont")
                        .and_then(Object::as_name)
                        .is_some_and(|n| n.as_bytes() == kind.name().as_bytes())
                })?;
            let text = pages
                .iter()
                .map(|page| {
                    atelier_render::extract_text(&source, page).map(|text| text.plain_text())
                })
                .collect::<Result<Vec<_>, _>>()
                .ok()?
                .join("\n");
            (font, vec![Block::text(text)], true)
        };
        Some(Self {
            paper,
            landscape,
            font,
            guides,
            blocks,
            edit_source: Some(source),
            legacy,
            error: None,
        })
    }
}

impl Viewer {
    pub(super) fn can_edit_project(&self) -> bool {
        self.open.as_ref().is_some_and(|open| {
            open.guides.is_some() && open.readers.is_none() && !open.doc.is_encrypted()
        })
    }

    fn apply_project_reflow(
        &mut self,
        source: &std::sync::Arc<Document>,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        if self.saving > 0 {
            return Err("Wait for the current save to finish before applying reflow.".into());
        }
        if self.has_redaction_marks() {
            return Err("Export or discard pending redactions before applying reflow.".into());
        }
        if !self
            .open
            .as_ref()
            .is_some_and(|open| std::sync::Arc::ptr_eq(&open.doc, source))
        {
            return Err("The document changed while the layout editor was open. Reopen the editor to continue.".into());
        }
        let doc = std::sync::Arc::new(Document::open(bytes).map_err(|e| e.to_string())?);
        let pages = doc
            .pages()
            .map_err(|e| e.to_string())?
            .iter()
            .map(atelier_view::PageGeom::of)
            .collect();
        let keep_page = self.current_page();
        self.close_detect();
        self.discard_redaction();
        self.pool.stop_search();
        self.pool.set_jobs(Vec::new());
        let open = self.open.as_mut().unwrap();
        let mut layout = atelier_view::Layout::new(pages, open.layout.zoom());
        layout.set_facing_pages(open.layout.facing_pages());
        open.layout = layout;
        open.session = atelier_form::Session::new(doc.clone());
        open.edits = super::pages::EditJournal::new(&open.session);
        open.doc = doc;
        open.new_pdf = true;
        open.guides = Guides::read(&open.doc);
        open.tiles.clear();
        open.failed.clear();
        open.stale.clear();
        open.text.clear();
        open.thumbs.clear();
        open.thumb_stale.clear();
        open.outline = None;
        open.outline_asked = false;
        open.ocr_texts = Default::default();
        open.layers_pending = false;
        open.orienting = None;
        open.automatic_read_at = None;
        self.generation += 1;
        open.generation = self.generation;
        open.opened = self.generation;
        open.page_generations.clear();
        open.signatures = Default::default();
        open.safety.refresh(open.doc.clone());
        Self::refresh_script_state(open);
        Self::load_form(open);
        self.search = Default::default();
        self.organize = Default::default();
        self.annotate.reset();
        self.inspector.reset();
        self.colors.reset();
        self.sidebar.selected.clear();
        self.update_title();
        self.apply_fit();
        self.go_to_page(keep_page);
        Ok(())
    }

    fn open_created_pdf(&mut self, bytes: Vec<u8>) {
        self.open_bytes(bytes, "Untitled.pdf".into(), None);
        if let Some(open) = &mut self.open {
            open.new_pdf = true;
            open.show_guides = open.guides.is_some();
        }
    }
}

impl Creator {
    fn layout_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("paper")
                .selected_text(self.paper.label())
                .show_ui(ui, |ui| {
                    for size in [Paper::Letter, Paper::A4, Paper::Legal] {
                        ui.selectable_value(&mut self.paper, size, size.label());
                    }
                });
            ui.checkbox(&mut self.landscape, "Landscape");
        });
        egui::CollapsingHeader::new("Margins and columns")
            .default_open(true)
            .show(ui, |ui| {
                egui::Grid::new("pdf-margins").show(ui, |ui| {
                    for (label, value) in ["Top", "Right", "Bottom", "Left"]
                        .into_iter()
                        .zip(&mut self.guides.margins)
                    {
                        let label = ui.label(label);
                        ui.add(egui::DragValue::new(value).range(0.0..=360.0).suffix(" pt"))
                            .labelled_by(label.id);
                        ui.end_row();
                    }
                    let label = ui.label("Columns");
                    ui.add(egui::DragValue::new(&mut self.guides.columns).range(1..=4))
                        .labelled_by(label.id);
                    ui.end_row();
                    let label = ui.label("Gutter");
                    ui.add(
                        egui::DragValue::new(&mut self.guides.gutter)
                            .range(0.0..=144.0)
                            .suffix(" pt"),
                    )
                    .labelled_by(label.id);
                    ui.end_row();
                });
            });
        egui::CollapsingHeader::new("Typography and baseline grid")
            .default_open(true)
            .show(ui, |ui| {
                egui::Grid::new("pdf-typography").show(ui, |ui| {
                    ui.label("Typeface");
                    egui::ComboBox::from_id_salt("typeface")
                        .selected_text(self.font.name())
                        .width(100.0)
                        .show_ui(ui, |ui| {
                            for font in [Typeface::Helvetica, Typeface::Times, Typeface::Courier] {
                                ui.selectable_value(&mut self.font, font, font.name());
                            }
                        });
                    ui.end_row();
                    let label = ui.label("Type size");
                    ui.add(
                        egui::DragValue::new(&mut self.guides.font_size)
                            .range(6.0..=96.0)
                            .suffix(" pt"),
                    )
                    .labelled_by(label.id);
                    ui.end_row();
                    let label = ui.label("Baseline step");
                    ui.add(
                        egui::DragValue::new(&mut self.guides.baseline)
                            .range(self.guides.font_size..=144.0)
                            .suffix(" pt"),
                    )
                    .labelled_by(label.id);
                    ui.end_row();
                });
            });
    }
}

#[cfg(test)]
pub(super) fn project_fixture(text: &str) -> Vec<u8> {
    let mut project = Creator::default();
    project.blocks[0] = Block::text(text.into());
    project.build().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_pdf_flows_text_through_columns_and_pages_and_keeps_nonprinting_guides() {
        let mut draft = Creator {
            landscape: true,
            paper: Paper::A4,
            ..Default::default()
        };
        draft.guides.columns = 2;
        draft.guides.margins = [240.0, 36.0, 240.0, 36.0];
        draft.blocks[0] = Block::text(
            (0..30)
                .map(|i| format!("Line {i}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        let bytes = draft.build().unwrap();
        let doc = Document::open(bytes).unwrap();
        let pages = doc.pages().unwrap();
        let guides = Guides::read(&doc).unwrap();
        assert_eq!(guides.columns, 2);
        assert!(pages.len() > 1);
        let page = &pages[0];
        let text = atelier_render::extract_text(&doc, page).unwrap();
        assert!(text.plain_text().contains("Line 0"));
        let first = text.glyphs.first().unwrap();
        let last = text.glyphs.last().unwrap();
        assert!(first.baseline.0.x < page.crop_box.width() / 2.0);
        assert!(last.baseline.0.x > page.crop_box.width() / 2.0);
        assert!(text.glyphs.iter().all(|glyph| glyph.baseline.0.y >= 240.0));
        assert!(
            atelier_render::extract_graphics(&doc, page)
                .unwrap()
                .lines
                .is_empty()
        );
    }

    #[test]
    fn save_reopen_and_reflow_preserves_editable_blocks_styles_and_annotations() {
        use atelier_form::{Markup, NewAnnot};
        use blocks::{Alignment, Content, Raster, TextStyle};
        use std::sync::Arc;

        let mut project = Creator {
            blocks: vec![
                Block::new(Content::Text("Editable title".into(), TextStyle::Heading)),
                Block::text(
                    "Body text that will reflow when its column becomes narrower. ".repeat(18),
                ),
                Block::new(Content::Image(
                    Raster {
                        width: 2,
                        height: 1,
                        rgba: Arc::from([255, 0, 0, 255, 0, 128, 255, 100]),
                    },
                    true,
                )),
                Block::new(Content::Table("Item\tQuantity\nApples\t12".into(), true)),
                Block::new(Content::Chart("Jan,5\nFeb,-8\nMar,12".into(), true)),
            ],
            ..Default::default()
        };
        project.blocks[2].width = 55;
        project.blocks[2].alignment = Alignment::Right;
        project.blocks[2].color = [100, 34, 135];

        let ctx = egui::Context::default();
        let mut viewer = Viewer::blank(
            ctx,
            crate::settings::Settings {
                check_updates: false,
                ocr: false,
                orient_on_open: false,
                ..Default::default()
            },
        );
        viewer.open_created_pdf(project.build().unwrap());
        let open = viewer.open.as_mut().unwrap();
        open.session.add_annot(
            0,
            NewAnnot {
                markup: Markup::Box {
                    bounds: [64.0, 88.0, 82.0, 100.0],
                    content: atelier_form::BoxContent::Ellipse,
                },
                color: [0.0, 0.0, 0.0],
            },
        );
        viewer.rebuild(&std::collections::HashSet::from([0]), false);

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "atelier-reflow-{}-{unique}.pdf",
            std::process::id()
        ));
        viewer.open.as_mut().unwrap().path = Some(path.clone());
        viewer.save(super::super::SaveTo::Overwrite);
        let wait_for_save = |viewer: &mut Viewer| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while viewer.saving > 0 {
                assert!(std::time::Instant::now() < until);
                std::thread::sleep(std::time::Duration::from_millis(5));
                viewer.finish_saves();
            }
            assert!(viewer.error.is_none(), "{:?}", viewer.error);
        };
        wait_for_save(&mut viewer);
        let saved = std::fs::read(&path).unwrap();
        let reopened = Arc::new(Document::open(saved.clone()).unwrap());
        assert!(flow::owns_pages(&reopened, false));
        let before =
            atelier_render::extract_text(&reopened, &reopened.pages().unwrap()[0]).unwrap();
        viewer.open_bytes(saved, "Reopened project.pdf".into(), None);
        viewer.open.as_mut().unwrap().path = Some(path.clone());
        viewer.run_command(crate::commands::Command::EditPdfLayout);
        let mut editor = viewer.open.as_mut().unwrap().canvas.take().unwrap().draft;
        assert_eq!(editor.blocks.len(), 5);
        assert_eq!(editor.blocks[2].width, 55);
        assert!(editor.blocks[2].alignment == Alignment::Right);
        assert_eq!(editor.blocks[2].color, [100, 34, 135]);
        let Content::Image(image, true) = &editor.blocks[2].content else {
            panic!("image and frame were lost")
        };
        assert_eq!(&*image.rgba, &[255, 0, 0, 255, 0, 128, 255, 100]);
        assert!(
            matches!(&editor.blocks[3].content, Content::Table(data, true) if data.cells.iter().flatten().any(|cell| cell == "Apples"))
        );
        assert!(
            matches!(&editor.blocks[4].content, Content::Chart(data, true) if data.contains("Feb,-8"))
        );
        editor.blocks[0].content = Content::Text("Edited title".into(), TextStyle::Heading);
        editor.guides.columns = 2;
        editor.guides.margins = [85.0, 68.0, 75.0, 68.0];
        editor.guides.font_size = 15.0;
        editor.guides.baseline = 21.0;
        editor.font = Typeface::Times;
        let source = editor.edit_source.as_ref().unwrap();
        viewer
            .apply_project_reflow(source, editor.build().unwrap())
            .unwrap();
        assert!(viewer.is_dirty());
        assert_eq!(
            viewer.open.as_ref().unwrap().path.as_deref(),
            Some(path.as_path())
        );
        viewer.save(super::super::SaveTo::Overwrite);
        wait_for_save(&mut viewer);
        let rebuilt = Arc::new(Document::open(std::fs::read(&path).unwrap()).unwrap());
        std::fs::remove_file(path).unwrap();
        let updated = Creator::read(rebuilt.clone()).unwrap();
        assert!(updated.font == Typeface::Times);
        assert_eq!(updated.guides.columns, 2);
        let page = &rebuilt.pages().unwrap()[0];
        let text = atelier_render::extract_text(&rebuilt, page).unwrap();
        assert!(text.plain_text().contains("Edited title"));
        assert!(text.glyphs[0].baseline.0.x > before.glyphs[0].baseline.0.x);
        assert!(text.glyphs[0].baseline.0.y < before.glyphs[0].baseline.0.y);
        assert!(text.glyphs[0].size > before.glyphs[0].size);
        assert!(
            !rebuilt
                .get_key(&page.dict, b"Annots")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty()
        );
        let all_text = rebuilt
            .pages()
            .unwrap()
            .iter()
            .map(|page| {
                atelier_render::extract_text(&rebuilt, page)
                    .unwrap()
                    .plain_text()
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(all_text.contains("Apples") && all_text.contains("Feb"));
        let graphics: Vec<_> = rebuilt
            .pages()
            .unwrap()
            .iter()
            .map(|page| atelier_render::extract_graphics(&rebuilt, page).unwrap())
            .collect();
        assert_eq!(
            graphics.iter().map(|page| page.images.len()).sum::<usize>(),
            1
        );
        assert!(graphics.iter().any(|page| !page.lines.is_empty()));
    }

    #[test]
    fn reflow_refuses_to_remove_annotated_pages_or_replace_external_content() {
        use atelier_form::{Markup, NewAnnot};
        use std::sync::Arc;
        let mut project = Creator::default();
        project.guides.margins = [300.0, 54.0, 300.0, 54.0];
        project.blocks[0] = Block::text(
            (0..30)
                .map(|i| format!("Line {i}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        let source = Arc::new(Document::open(project.build().unwrap()).unwrap());
        let mut session = atelier_form::Session::new(source.clone());
        let last = source.pages().unwrap().len() - 1;
        assert!(last > 0);
        session.add_annot(
            last,
            NewAnnot {
                markup: Markup::Box {
                    bounds: [64.0, 88.0, 82.0, 100.0],
                    content: atelier_form::BoxContent::Rectangle,
                },
                color: [0.0, 0.0, 0.0],
            },
        );
        let annotated = session.build().unwrap().doc;
        let mut editor = Creator::read(annotated).unwrap();
        editor.blocks[0] = Block::text("Short document".into());
        assert!(
            editor
                .build()
                .unwrap_err()
                .contains("remove a page with annotations")
        );

        let mut update = source.update();
        let page = &source.pages().unwrap()[0];
        let reference = page
            .dict
            .get(b"Contents")
            .and_then(Object::as_reference)
            .unwrap();
        update.set(
            reference,
            Object::Stream(atelier_syntax::Stream {
                dict: Default::default(),
                data: b"q Q".as_slice().into(),
            }),
        );
        let bytes = update.to_compact_bytes(&Default::default()).unwrap();
        let changed = Arc::new(Document::open(bytes).unwrap());
        assert!(!flow::owns_pages(&changed, false));
        let editor = Creator::read(changed).unwrap();
        assert!(
            editor
                .build()
                .unwrap_err()
                .contains("changed outside the layout editor")
        );
    }

    #[test]
    fn older_new_pdfs_can_import_their_printed_text_and_upgrade() {
        use std::sync::Arc;
        let project = Creator::default();
        let initial = Document::open(project.build().unwrap()).unwrap();
        let mut edit = initial.update();
        let mut catalog = initial.catalog().unwrap();
        catalog.remove(b"AtelierProject");
        let root = initial
            .trailer()
            .get(b"Root")
            .and_then(Object::as_reference)
            .unwrap();
        edit.set(root, Object::Dict(catalog));
        let original = &initial.pages().unwrap()[0];
        let mut page = original.dict.clone();
        let mut resources = original.resources.clone();
        let mut fonts = initial
            .get_key(&resources, b"Font")
            .unwrap()
            .as_dict()
            .unwrap()
            .clone();
        let font = fonts.remove(b"AtelierFlowFont").unwrap();
        fonts.insert("Body", font);
        resources.insert("Font", Object::Dict(fonts));
        page.insert("Resources", Object::Dict(resources));
        let source = Object::Stream(atelier_syntax::Stream {
            dict: Default::default(),
            data: b"BT /Body 12 Tf\n1 0 0 1 54 700 Tm <4C65676163792074657874> Tj\nET\n"
                .as_slice()
                .into(),
        });
        let contents = edit.add(source);
        page.insert("Contents", Object::Reference(contents));
        page.remove(b"AtelierFlowBody");
        page.remove(b"AtelierFlowHash");
        edit.set(original.obj_ref.unwrap(), Object::Dict(page));
        let legacy =
            Arc::new(Document::open(edit.to_compact_bytes(&Default::default()).unwrap()).unwrap());
        let editor = Creator::read(legacy).unwrap();
        assert!(editor.legacy);
        assert!(
            matches!(&editor.blocks[0].content, blocks::Content::Text(text, _) if text == "Legacy text")
        );
        let upgraded = Arc::new(Document::open(editor.build().unwrap()).unwrap());
        assert!(flow::owns_pages(&upgraded, false));
        assert!(!Creator::read(upgraded).unwrap().legacy);
    }

    #[test]
    fn a_blank_pdf_opens_as_an_unsaved_draft_and_rejects_impossible_margins() {
        let mut draft = Creator::default();
        let blank = Document::open(draft.build().unwrap()).unwrap();
        assert_eq!(blank.pages().unwrap().len(), 1);
        draft.guides.margins = [360.0; 4];
        assert!(draft.build().is_err());
        let mut viewer = Viewer::blank(
            egui::Context::default(),
            crate::settings::Settings {
                check_updates: false,
                ocr: false,
                ..Default::default()
            },
        );
        viewer.run_command(crate::commands::Command::NewPdf);
        assert!(viewer.project_canvas_active());
        let open = viewer.open.as_ref().unwrap();
        assert!(open.guides.is_some() && !open.show_guides);
        assert!(viewer.is_dirty());
    }
}
