use std::collections::HashSet;
use std::sync::Arc;

use atelier_raster::Point;
use atelier_render::{PageEdit, PageItemEdit, inspect_page_content};
use atelier_syntax::Document;
use eframe::egui::{self, Pos2, Response, Stroke, StrokeKind};

use super::{CanvasTools, Viewer};

#[derive(Default)]
pub(super) struct ContentEditor {
    pub active: bool,
    page: Option<InspectedPage>,
    drag: Option<Drag>,
    draft: Option<Draft>,
}

struct InspectedPage {
    source: Arc<Document>,
    number: usize,
    content: Result<PageEdit, String>,
}

struct Drag {
    item: usize,
    from: Point,
    to: Point,
}

struct Draft {
    item: usize,
    text: Option<String>,
    offset: Point,
    scale: f64,
    error: Option<String>,
}

impl Viewer {
    pub(super) fn start_content_editor(&mut self) {
        let Some(open) = &self.open else { return };
        if let Err(error) = open.doc.signature_write_policy().check(false) {
            self.error = Some(error.to_string());
            return;
        }
        if self.has_redaction_marks() || open.readers.is_some() || open.doc.is_encrypted() {
            self.error =
                Some("Use an unlocked PDF with no pending redactions to edit page content.".into());
            return;
        }
        self.finish_editing(true);
        self.close_detect();
        self.set_tool(super::annotate::Tool::Select);
        self.geometry = Default::default();
        self.compare = None;
        self.canvas_tools = Some(CanvasTools::Edit);
        self.content_editor = ContentEditor {
            active: true,
            ..ContentEditor::default()
        };
        self.selection = None;
        if self.organize.grid {
            self.toggle_page_grid();
        }
    }

    pub(super) fn content_editor_pointer(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        origin: Pos2,
    ) -> bool {
        if !self.content_editor.active || self.content_editor.draft.is_some() {
            return self.content_editor.active;
        }
        let Some(open) = &self.open else { return false };
        let shift = self.centre_shift();
        let layout = |pos: Pos2| {
            (
                f64::from(pos.x - origin.x) - shift,
                f64::from(pos.y - origin.y),
            )
        };
        let press = ui.input(|i| i.pointer.press_origin());
        let pointer = response.interact_pointer_pos().or(response.hover_pos());
        let targeting = if response.drag_started_by(egui::PointerButton::Primary) {
            press.or(pointer)
        } else {
            pointer
        };
        let number = if self.content_editor.drag.is_some() {
            self.content_editor.page.as_ref().map(|page| page.number)
        } else {
            targeting.and_then(|pos| {
                let (x, y) = layout(pos);
                open.layout.page_at(x, y).map(|(page, _, _)| page)
            })
        }
        .unwrap_or_else(|| self.current_page());
        let source = open.doc.clone();
        if self
            .content_editor
            .page
            .as_ref()
            .is_none_or(|page| !Arc::ptr_eq(&source, &page.source) || page.number != number)
        {
            let content = source
                .pages()
                .and_then(|pages| {
                    let page = pages.get(number).ok_or_else(|| {
                        atelier_syntax::Error::Structure("Page is unavailable".into())
                    })?;
                    inspect_page_content(&source, page)
                })
                .map_err(|error| error.to_string());
            self.content_editor.drag = None;
            self.content_editor.page = Some(InspectedPage {
                source,
                number,
                content,
            });
        }
        let Some(content) = self
            .content_editor
            .page
            .as_ref()
            .and_then(|page| page.content.as_ref().ok())
        else {
            return true;
        };
        let user = |p: Pos2| {
            let (x, y) = layout(p);
            open.layout.to_user(number, x, y)
        };
        let hit = targeting.and_then(|p| {
            // Text stays easy to select when it sits on top of an image.
            content
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    self.user_rect(number, &item.bounds, origin)
                        .is_some_and(|r| r.expand(2.0).contains(p))
                })
                .min_by(|(_, a), (_, b)| {
                    (!a.is_text()).cmp(&!b.is_text()).then_with(|| {
                        let area = |item: &atelier_render::PageItem| {
                            item.bounds.width() * item.bounds.height()
                        };
                        area(a).total_cmp(&area(b))
                    })
                })
                .map(|(index, _)| index)
        });
        if let Some((item, from)) = hit.zip(press.and_then(user))
            && response.drag_started_by(egui::PointerButton::Primary)
        {
            self.content_editor.drag = Some(Drag {
                item,
                from,
                to: from,
            });
        }
        if let Some(drag) = &mut self.content_editor.drag
            && let Some(to) = pointer.and_then(user)
        {
            drag.to = to;
        }
        if response.drag_stopped_by(egui::PointerButton::Primary) {
            if let Some(drag) = self.content_editor.drag.take() {
                let offset = drag.to - drag.from;
                if offset.length() > 0.05 {
                    if let Err(error) = self.apply_content_edit(drag.item, None, offset, 1.0) {
                        self.error = Some(error);
                    }
                    return true;
                }
            }
        } else if response.clicked_by(egui::PointerButton::Primary)
            && let Some(item) = hit
        {
            self.content_editor.draft = Some(Draft {
                item,
                text: content.items[item].text.clone(),
                offset: Point::new(0., 0.),
                scale: 100.0,
                error: None,
            });
        }
        if hit.is_some() || self.content_editor.drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let stroke = ui.visuals().selection.bg_fill;
        for (index, item) in content.items.iter().enumerate() {
            let mut bounds = item.bounds;
            if let Some(drag) = self
                .content_editor
                .drag
                .as_ref()
                .filter(|drag| drag.item == index)
            {
                let offset = drag.to - drag.from;
                bounds.x0 += offset.x;
                bounds.x1 += offset.x;
                bounds.y0 += offset.y;
                bounds.y1 += offset.y;
            }
            if let Some(r) = self.user_rect(number, &bounds, origin)
                && ui.clip_rect().intersects(r)
            {
                ui.painter().rect_stroke(
                    r.expand(1.0),
                    2.0,
                    if hit == Some(index) {
                        Stroke::new(2.0, stroke)
                    } else {
                        Stroke::new(1.0, stroke.gamma_multiply(0.55))
                    },
                    StrokeKind::Outside,
                );
            }
        }
        true
    }

    pub(super) fn content_edit_status(&self, ui: &mut egui::Ui) {
        match self.content_editor.page.as_ref().map(|page| &page.content) {
            Some(Ok(content)) if content.items.is_empty() => {
                ui.label("No editable text or page objects on this page.");
            }
            Some(Err(error)) => {
                ui.label(error);
            }
            _ => {
                ui.label("Click to edit · Drag to move");
            }
        }
    }

    pub(super) fn content_edit_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.content_editor.draft.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        egui::Window::new(if draft.text.is_some() {
            "Edit PDF Text"
        } else {
            "Edit PDF Placement"
        })
        .open(&mut open)
        .collapsible(false)
        .show(ctx, |ui| {
            if let Some(text) = &mut draft.text {
                let edit = ui.add(
                    egui::TextEdit::singleline(text)
                        .desired_width(340.0)
                        .char_limit(8192),
                );
                if ui.memory(|m| m.focused().is_none()) {
                    edit.request_focus();
                }
                apply = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            }
            ui.horizontal_wrapped(|ui| {
                let x = ui.label("Move right");
                ui.add(
                    egui::DragValue::new(&mut draft.offset.x)
                        .speed(0.5)
                        .suffix(" pt"),
                )
                .labelled_by(x.id);
                let y = ui.label("Move up");
                ui.add(
                    egui::DragValue::new(&mut draft.offset.y)
                        .speed(0.5)
                        .suffix(" pt"),
                )
                .labelled_by(y.id);
                let scale = ui.label("Scale");
                ui.add(
                    egui::DragValue::new(&mut draft.scale)
                        .range(10.0..=1000.0)
                        .suffix("%"),
                )
                .labelled_by(scale.id);
            });
            if let Some(error) = &draft.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            apply |= ui.button("Apply").clicked();
        });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return;
        }
        if apply {
            match self.apply_content_edit(
                draft.item,
                draft.text.as_deref(),
                draft.offset,
                draft.scale / 100.0,
            ) {
                Ok(()) => return,
                Err(error) => draft.error = Some(error),
            }
        }
        self.content_editor.draft = Some(draft);
    }

    fn apply_content_edit(
        &mut self,
        item: usize,
        text: Option<&str>,
        offset: Point,
        scale: f64,
    ) -> Result<(), String> {
        let open = self.open.as_ref().ok_or("The document was closed.")?;
        let inspected = self
            .content_editor
            .page
            .as_ref()
            .filter(|page| Arc::ptr_eq(&open.doc, &page.source))
            .ok_or("The document changed. Close this editor and pick the page item again.")?;
        let page = inspected.number;
        let editable = inspected.content.as_ref().map_err(Clone::clone)?;
        let source = open
            .doc
            .pages()
            .map_err(|e| e.to_string())?
            .get(page)
            .ok_or("The page is unavailable.")?;
        let Some(edit) = editable
            .rewrite(
                &open.doc,
                source,
                item,
                PageItemEdit {
                    text,
                    offset,
                    scale,
                },
            )
            .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        let substituted = edit.fallback_font.is_some();
        let old = &editable.items[item].text;
        let before = old
            .as_deref()
            .unwrap_or("Page object")
            .chars()
            .take(256)
            .collect();
        let after = format!(
            "{} [move {:.1}, {:.1} pt; scale {:.0}%]",
            text.or(old.as_deref())
                .unwrap_or("Page object")
                .chars()
                .take(256)
                .collect::<String>(),
            offset.x,
            offset.y,
            scale * 100.0,
        );
        let open = self.open.as_mut().unwrap();
        let session = open.session.clone();
        open.session
            .replace_page_content(page, edit, before, after)
            .map_err(|e| e.to_string())?;
        if !self.try_rebuild(&HashSet::from([page]), false) {
            self.open.as_mut().unwrap().session = session;
            return Err(self
                .error
                .take()
                .unwrap_or_else(|| "Could not make the content change.".into()));
        }
        let open = self.open.as_mut().unwrap();
        open.text.remove(&page);
        open.outline = None;
        open.outline_asked = false;
        open.ocr_texts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&page);
        self.content_editor.page = None;
        if substituted {
            self.notice =
                Some("Used Helvetica for characters unavailable in the original font.".into());
        }
        self.selection = None;
        if !self.search.query.is_empty() {
            self.start_search(self.search.query.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::quality_tests::{fixture, toolbar_click};
    use crate::commands::Command;
    use crate::settings::Settings;
    use atelier_render::{extract_graphics, extract_text};
    use atelier_syntax::{Dict, ObjRef, Object, Stream};
    use eframe::egui::{Rect, Sense, Vec2};

    const CONTENT: &[u8] = b"q 30 0 0 20 100 130 cm BI /W 1 /H 1 /BPC 8 /CS /G ID x EI Q
BT /Helv 12 Tf 15 TL 20 120 Td [-150 (Before) -200] TJ (Neighbor) Tj (Below) ' ET
1 0 0 rg 25 30 50 10 re f";

    fn make_viewer() -> Viewer {
        let pdf = Document::open(fixture(2)).unwrap();
        let mut update = pdf.update();
        update.set(
            ObjRef::new(5, 0),
            Object::Stream(Stream {
                dict: Dict::new(),
                data: CONTENT.into(),
            }),
        );
        let mut viewer = Viewer::blank(
            egui::Context::default(),
            Settings {
                ocr: false,
                orient_on_open: false,
                check_updates: false,
                ..Settings::default()
            },
        );
        viewer.open_bytes(update.to_bytes().unwrap(), "External.pdf".into(), None);
        assert!(!viewer.can_edit_project());
        viewer.run_command(Command::EditPdfCanvas);
        assert!(viewer.content_editor.active);
        viewer
    }

    fn frame(viewer: &mut Viewer, events: Vec<egui::Event>) {
        let ctx = viewer.ctx.clone();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(800.0))),
                events,
                ..Default::default()
            },
            |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::splat(800.0), Sense::click_and_drag());
                viewer.content_editor_pointer(ui, &response, rect.min);
            },
        );
        output.textures_delta.clear();
    }

    fn glyph(doc: &Document, page: usize, letter: &str) -> atelier_render::TextGlyph {
        extract_text(doc, &doc.pages().unwrap()[page])
            .unwrap()
            .glyphs
            .into_iter()
            .find(|glyph| glyph.text == letter)
            .unwrap()
    }

    fn close(a: Point, b: Point) {
        assert!((a - b).length() < 0.001, "{a:?} differs from {b:?}");
    }

    #[test]
    fn replaces_selectable_text_and_preserves_neighbors_save_and_undo() {
        let mut viewer = make_viewer();
        let original = viewer.open.as_ref().unwrap().doc.clone();
        let first = glyph(&original, 0, "B");
        let neighbor = glyph(&original, 0, "N");
        let next_line = glyph(&original, 0, "w");
        frame(&mut viewer, vec![]);
        let page = viewer.content_editor.page.as_ref().unwrap();
        let bounds = &page.content.as_ref().unwrap().items[1].bounds;
        let position = viewer.user_rect(0, bounds, Pos2::ZERO).unwrap().center();
        frame(&mut viewer, toolbar_click(position));
        let draft = viewer.content_editor.draft.take().unwrap();
        assert_eq!(draft.text.as_deref(), Some("Before"));
        let offset = Point::new(11.0, 9.0);
        viewer
            .apply_content_edit(draft.item, Some("Replacement €"), offset, 1.5)
            .unwrap();
        let open = viewer.open.as_ref().unwrap();
        let doc = &open.doc;
        let replacement = glyph(doc, 0, "R");
        close(replacement.baseline.0, first.baseline.0 + offset);
        assert!((replacement.size - first.size * 1.5).abs() < 0.001);
        close(glyph(doc, 0, "N").baseline.0, neighbor.baseline.0);
        close(glyph(doc, 0, "w").baseline.0, next_line.baseline.0);
        assert_eq!(glyph(doc, 0, "€").text, "€");
        assert_eq!(glyph(doc, 1, "B"), first);
        let form = atelier_form::Form::load(doc).unwrap().unwrap();
        assert_eq!(
            form.fields[0].value,
            atelier_form::Value::Text("Before".into())
        );
        assert!(viewer.is_dirty());
        let reopened = Document::open(doc.data().to_vec()).unwrap();
        assert_eq!(glyph(&reopened, 0, "R"), replacement);
        assert!(viewer.apply_edit_history(false));
        assert_eq!(glyph(&viewer.open.as_ref().unwrap().doc, 0, "B"), first);
        assert!(viewer.apply_edit_history(true));
        assert_eq!(
            glyph(&viewer.open.as_ref().unwrap().doc, 0, "R"),
            replacement
        );
    }

    #[test]
    fn moves_and_scales_an_image_without_rewriting_the_shared_stream() {
        let mut viewer = make_viewer();
        frame(&mut viewer, vec![]);
        viewer
            .apply_content_edit(0, None, Point::new(-12.0, 4.0), 2.0)
            .unwrap();
        let doc = &viewer.open.as_ref().unwrap().doc;
        let pages = doc.pages().unwrap();
        let image = extract_graphics(doc, &pages[0]).unwrap().images[0];
        close(image[0], Point::new(88.0, 134.0));
        close(image[2], Point::new(148.0, 174.0));
        assert!(pages[1].contents(doc).unwrap().starts_with(CONTENT));
    }

    #[test]
    fn moves_a_painted_path_without_moving_the_text_or_image() {
        let mut viewer = make_viewer();
        let original = viewer.open.as_ref().unwrap().doc.clone();
        frame(&mut viewer, vec![]);
        viewer
            .apply_content_edit(4, None, Point::new(12.0, 4.0), 1.0)
            .unwrap();
        let doc = &viewer.open.as_ref().unwrap().doc;
        assert_eq!(glyph(doc, 0, "B"), glyph(&original, 0, "B"));
        let page = &doc.pages().unwrap()[0];
        let graphics = extract_graphics(doc, page).unwrap();
        close(graphics.images[0][0], Point::new(100.0, 130.0));
        let data = String::from_utf8(page.contents(doc).unwrap()).unwrap();
        assert!(data.contains("1 0 0 1 12 4 cm"));
        let render = atelier_render::render_page(
            doc,
            page,
            &atelier_render::RenderOptions {
                scale: 1.0,
                ..Default::default()
            },
        )
        .unwrap();
        let pixels = render.pixmap.data();
        let pixel = |x: usize, y: usize| &pixels[(y * 200 + x) * 4..(y * 200 + x) * 4 + 4];
        assert_eq!(pixel(80, 160), &[255, 0, 0, 255]);
        assert_eq!(pixel(28, 164), &[255, 255, 255, 255]);
    }
}
