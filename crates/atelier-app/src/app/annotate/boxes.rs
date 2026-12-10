use std::collections::HashSet;
use std::sync::Arc;

use atelier_form::{BoxContent, Markup, NewAnnot};
use atelier_raster::Point;
use atelier_syntax::{Document, Rect};
use eframe::egui;

use super::Tool;
use super::Viewer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum BoxTool {
    Rectangle,
    Ellipse,
    Text,
}

impl BoxTool {
    pub(super) fn placement_help(self) -> &'static str {
        match self {
            Self::Rectangle => "Click to place a rectangle.",
            Self::Ellipse => "Click to place an ellipse.",
            Self::Text => "Click to place a text box.",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    New,
    Added(usize),
    Saved(usize),
}

#[derive(Clone)]
pub(super) struct BoxEditor {
    source: Arc<Document>,
    page: usize,
    target: Target,
    content: BoxContent,
    /// Left and bottom offsets from the crop box, then width and height.
    geometry: [f64; 4],
    crop: Rect,
    color: [u8; 3],
}

const HANDLE_SIZE: f32 = 9.0;
const MIN_BOX_SIZE: f64 = 8.0;

#[derive(Clone, Copy)]
enum Handle {
    Move,
    Corner { left: bool, bottom: bool },
}

pub(super) struct BoxDrag {
    start: Point,
    geometry: [f64; 4],
    handle: Handle,
}

const CORNERS: [(bool, bool); 4] = [(true, true), (false, true), (false, false), (true, false)];

impl BoxEditor {
    fn new(source: Arc<Document>, page: usize, target: Target, annot: NewAnnot) -> Option<Self> {
        let Markup::Box {
            bounds: [x0, y0, x1, y1],
            content,
        } = annot.markup
        else {
            return None;
        };
        let crop = source.pages().ok()?.get(page)?.crop_box;
        let geometry = [x0 - crop.x0, y0 - crop.y0, x1 - x0, y1 - y0];
        let color = annot
            .color
            .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        Some(Self {
            source,
            page,
            target,
            content,
            geometry,
            crop,
            color,
        })
    }

    fn bounds(&self) -> [f64; 4] {
        let [x, y, w, h] = self.geometry;
        let (x, y) = (x + self.crop.x0, y + self.crop.y0);
        [x, y, x + w, y + h]
    }

    fn corner(&self, left: bool, bottom: bool) -> Point {
        let [x0, y0, x1, y1] = self.bounds();
        Point::new(if left { x0 } else { x1 }, if bottom { y0 } else { y1 })
    }

    fn drag_to(&mut self, drag: &BoxDrag, point: Point) {
        let delta = point - drag.start;
        let [x, y, w, h] = drag.geometry;
        let (page_w, page_h) = (self.crop.width(), self.crop.height());
        let resize = |start: f64, size: f64, delta: f64, limit: f64, low: bool| {
            if low {
                let end = start + size;
                let edge = (start + delta).clamp(0.0, (end - MIN_BOX_SIZE).max(0.0));
                (edge, end - edge)
            } else {
                (
                    start,
                    (size + delta).clamp(MIN_BOX_SIZE.min(limit - start), limit - start),
                )
            }
        };
        self.geometry = match drag.handle {
            Handle::Move => [
                (x + delta.x).clamp(0.0, (page_w - w).max(0.0)),
                (y + delta.y).clamp(0.0, (page_h - h).max(0.0)),
                w,
                h,
            ],
            Handle::Corner { left, bottom } => {
                let (x, w) = resize(x, w, delta.x, page_w, left);
                let (y, h) = resize(y, h, delta.y, page_h, bottom);
                [x, y, w, h]
            }
        };
    }

    fn annotation(&self) -> NewAnnot {
        NewAnnot {
            markup: Markup::Box {
                bounds: self.bounds(),
                content: self.content.clone(),
            },
            color: self.color.map(|c| f64::from(c) / 255.0),
        }
    }
}

impl Viewer {
    fn editable_box_at(&self, x: f64, y: f64) -> Option<BoxEditor> {
        let open = self.open.as_ref()?;
        if let Some(index) = self.mark_at(x, y) {
            let added = open.session.added_annots();
            let &(page, annotation) = added.get(index)?;
            return BoxEditor::new(
                open.doc.clone(),
                page,
                Target::Added(index),
                annotation.clone(),
            );
        }
        let (page, visible) = self.saved_mark_at(x, y)?;
        let annotation = self.saved_annotation_box(page, visible)?;
        let ordinal = open.session.original_annot_ordinal(page, visible)?;
        BoxEditor::new(open.doc.clone(), page, Target::Saved(ordinal), annotation)
    }

    pub(in crate::app) fn box_pointer(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        origin: egui::Pos2,
    ) -> bool {
        if self.annotate.tool != Tool::Select || self.annotate.box_editor.is_some() {
            self.annotate.selected_box = None;
            self.annotate.box_drag = None;
            return false;
        }
        let Some(open) = &self.open else { return false };
        if self
            .annotate
            .selected_box
            .as_ref()
            .is_some_and(|editor| !Arc::ptr_eq(&editor.source, &open.doc))
        {
            self.annotate.selected_box = None;
            self.annotate.box_drag = None;
        }
        if self.annotate.box_drag.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.annotate.selected_box = None;
        }
        let shift = self.centre_shift();
        let layout_point = |pos: egui::Pos2| {
            (
                f64::from(pos.x - origin.x) - shift,
                f64::from(pos.y - origin.y),
            )
        };
        if let (Some(drag), Some(editor)) =
            (&self.annotate.box_drag, &mut self.annotate.selected_box)
        {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                editor.geometry = drag.geometry;
                self.annotate.box_drag = None;
                return true;
            }
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                let (x, y) = layout_point(pos);
                if let Some(point) = open.layout.to_user(editor.page, x, y) {
                    editor.drag_to(drag, point);
                }
            }
            if response.drag_stopped_by(egui::PointerButton::Primary) {
                let original = drag.geometry;
                self.annotate.box_drag = None;
                if editor.geometry != original {
                    let [_, _, w, h] = editor.geometry;
                    if matches!(&editor.content, BoxContent::Text(text) if !atelier_form::box_text_fits(&editor.source, text, w, h))
                    {
                        editor.geometry = original;
                        self.notice = Some("The text needs a larger box.".into());
                    } else if let Some(edit) = self.annotate.selected_box.take() {
                        self.commit_annotation_box(edit);
                    }
                }
            }
            return true;
        }

        let corner = |pos: egui::Pos2, editor: &BoxEditor| {
            let matrix = open.layout.user_to_layout(editor.page)?;
            CORNERS.into_iter().find(|&(left, bottom)| {
                let p = matrix.apply(editor.corner(left, bottom));
                let center = origin + egui::vec2((p.x + shift) as f32, p.y as f32);
                center.distance(pos) <= HANDLE_SIZE
            })
        };
        if let Some(pos) = response.hover_pos()
            && let Some(editor) = &self.annotate.selected_box
            && let Some((left, bottom)) = corner(pos, editor)
        {
            let p = open.layout.user_to_layout(editor.page).unwrap();
            let a = p.apply(editor.corner(left, bottom));
            let b = p.apply(editor.corner(!left, !bottom));
            ui.ctx()
                .set_cursor_icon(if (a.x - b.x) * (a.y - b.y) > 0.0 {
                    egui::CursorIcon::ResizeNwSe
                } else {
                    egui::CursorIcon::ResizeNeSw
                });
            if !response.drag_started() && !response.clicked() {
                return true;
            }
        }

        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(pos) = ui.input(|i| i.pointer.press_origin())
        {
            let (x, y) = layout_point(pos);
            let picked = self
                .annotate
                .selected_box
                .as_ref()
                .and_then(|editor| {
                    let (left, bottom) = corner(pos, editor)?;
                    Some((editor.clone(), Handle::Corner { left, bottom }))
                })
                .or_else(|| {
                    self.editable_box_at(x, y)
                        .map(|editor| (editor, Handle::Move))
                });
            if let Some((mut editor, handle)) = picked
                && let Some(start) = open.layout.to_user(editor.page, x, y)
            {
                let drag = BoxDrag {
                    start,
                    geometry: editor.geometry,
                    handle,
                };
                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                    let (x, y) = layout_point(pos);
                    if let Some(point) = open.layout.to_user(editor.page, x, y) {
                        editor.drag_to(&drag, point);
                    }
                }
                self.annotate.selected_box = Some(editor);
                self.annotate.box_drag = Some(drag);
                self.selection = None;
                return true;
            }
        }
        if response.clicked_by(egui::PointerButton::Primary)
            && let Some(pos) = response.interact_pointer_pos()
        {
            let (x, y) = layout_point(pos);
            if self
                .annotate
                .selected_box
                .as_ref()
                .is_some_and(|editor| corner(pos, editor).is_some())
            {
                return true;
            }
            self.annotate.selected_box = self.editable_box_at(x, y);
            if self.annotate.selected_box.is_some() {
                self.selection = None;
                return true;
            }
        }
        false
    }

    pub(in crate::app) fn draw_box_handles(&self, ui: &egui::Ui, origin: egui::Pos2) {
        let Some(editor) = &self.annotate.selected_box else {
            return;
        };
        let Some(matrix) = self
            .open
            .as_ref()
            .and_then(|open| open.layout.user_to_layout(editor.page))
        else {
            return;
        };
        let shift = self.centre_shift();
        let corners = CORNERS.map(|(left, bottom)| {
            let point = matrix.apply(editor.corner(left, bottom));
            origin + egui::vec2((point.x + shift) as f32, point.y as f32)
        });
        let paint = ui.painter();
        let accent = egui::Color32::from_rgb(25, 104, 205);
        let stroke = egui::Stroke::new(1.5, accent);
        paint.add(egui::Shape::closed_line(corners.to_vec(), stroke));
        for point in corners {
            let handle = egui::Rect::from_center_size(point, egui::Vec2::splat(HANDLE_SIZE));
            paint.rect(
                handle,
                2.0,
                egui::Color32::WHITE,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
    }

    pub(super) fn place_annotation_box(&mut self, page: usize, point: Point, tool: BoxTool) {
        self.place_box(page, point, tool, String::new());
    }

    pub(in crate::app) fn paste_annotation_text(
        &mut self,
        page: usize,
        point: Point,
        text: String,
    ) {
        self.place_box(page, point, BoxTool::Text, text);
    }

    fn place_box(&mut self, page: usize, point: Point, tool: BoxTool, text: String) {
        let Some(open) = &self.open else { return };
        let Some(crop) = open
            .doc
            .pages()
            .ok()
            .and_then(|pages| pages.get(page))
            .map(|page| page.crop_box)
        else {
            return;
        };
        let (w, h, content) = match tool {
            BoxTool::Rectangle => (96.0, 54.0, BoxContent::Rectangle),
            BoxTool::Ellipse => (96.0, 54.0, BoxContent::Ellipse),
            BoxTool::Text => (168.0, 66.0, BoxContent::Text(text)),
        };
        let (w, h) = (crop.width().min(w), crop.height().min(h));
        if w < 8.0 || h < 8.0 {
            return;
        }
        let x = point.x.clamp(crop.x0, crop.x1 - w);
        let y = (point.y - h).clamp(crop.y0, crop.y1 - h);
        self.annotate.box_editor = BoxEditor::new(
            open.doc.clone(),
            page,
            Target::New,
            NewAnnot {
                markup: Markup::Box {
                    bounds: [x, y, x + w, y + h],
                    content,
                },
                color: self.annotate.ink,
            },
        );
        self.annotate.tool = Tool::Select;
        self.selection = None;
    }

    pub(in crate::app) fn edit_added_annotation_box(&mut self, index: usize) {
        let Some(open) = &self.open else { return };
        if let Some(&(page, annot)) = open.session.added_annots().get(index) {
            self.annotate.box_editor =
                BoxEditor::new(open.doc.clone(), page, Target::Added(index), annot.clone());
        }
    }

    pub(in crate::app) fn saved_annotation_box(
        &self,
        page: usize,
        visible: usize,
    ) -> Option<NewAnnot> {
        let doc = &self.open.as_ref()?.doc;
        let annots = doc
            .get_key(&doc.pages().ok()?.get(page)?.dict, b"Annots")
            .ok()?;
        let dict = doc.resolve_dict(annots.as_array()?.get(visible)?).ok()?;
        // Replacing an external annotation could discard styling that the editor
        // does not model. Atelier's names identify boxes created by this tool.
        if !dict
            .get(b"NM")?
            .as_string()?
            .to_text()
            .starts_with("atelier-")
        {
            return None;
        }
        let content = match dict.get(b"Subtype")?.as_name()?.0.as_slice() {
            b"Square" => BoxContent::Rectangle,
            b"Circle" => BoxContent::Ellipse,
            b"FreeText" => BoxContent::Text(dict.get(b"Contents")?.as_string()?.to_text()),
            _ => return None,
        };
        let rect = doc.get_key(&dict, b"Rect").ok()?;
        let bounds = Rect::from_array(rect.as_array()?)?;
        let c = doc.get_key(&dict, b"C").ok()?;
        let c = c.as_array()?;
        let color = [
            c.first()?.as_f64()?,
            c.get(1)?.as_f64()?,
            c.get(2)?.as_f64()?,
        ];
        Some(NewAnnot {
            markup: Markup::Box {
                bounds: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
                content,
            },
            color,
        })
    }

    pub(in crate::app) fn edit_saved_annotation_box(&mut self, page: usize, visible: usize) {
        let Some(annot) = self.saved_annotation_box(page, visible) else {
            return;
        };
        let Some(open) = &self.open else { return };
        let Some(ordinal) = open.session.original_annot_ordinal(page, visible) else {
            return;
        };
        self.annotate.box_editor =
            BoxEditor::new(open.doc.clone(), page, Target::Saved(ordinal), annot);
    }

    pub(in crate::app) fn annotation_box_window(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.annotate.box_editor.take() else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("annotation-box")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 42.0).clamp(180.0, 380.0));
            ui.heading(match &editor.content {
                BoxContent::Rectangle => "Rectangle",
                BoxContent::Ellipse => "Ellipse",
                BoxContent::Text(_) => "Text box",
            });
            if let BoxContent::Text(text) = &mut editor.content {
                ui.add(
                    egui::TextEdit::multiline(text)
                        .desired_rows(3)
                        .hint_text("Text to place on the page")
                        .char_limit(2000),
                );
            }
            egui::Grid::new("box-geometry").show(ui, |ui| {
                for (label, value) in ["From left", "From bottom", "Width", "Height"]
                    .into_iter()
                    .zip(&mut editor.geometry)
                {
                    let name = ui.label(label);
                    ui.add(egui::DragValue::new(value).suffix(" pt").fixed_decimals(1))
                        .labelled_by(name.id);
                    ui.end_row();
                }
                let name = ui.label("Color");
                ui.color_edit_button_srgb(&mut editor.color)
                    .labelled_by(name.id);
                ui.end_row();
            });
            let [x, y, w, h] = editor.geometry;
            let inside = x >= 0.0
                && y >= 0.0
                && w >= 8.0
                && h >= 8.0
                && x + w <= editor.crop.width() + 0.01
                && y + h <= editor.crop.height() + 0.01;
            let fits = match &editor.content {
                BoxContent::Text(text) => atelier_form::box_text_fits(&editor.source, text, w, h),
                _ => true,
            };
            if !inside {
                ui.label(
                    "Keep the annotation within the page. Width and height must be at least 8 pt.",
                );
            } else if !fits {
                ui.label(
                    "Enter text that fits the box and uses characters supported by Helvetica.",
                );
            }
            ui.horizontal_wrapped(|ui| {
                apply = ui
                    .add_enabled(inside && fits, egui::Button::new("Apply"))
                    .clicked();
                cancel =
                    ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if apply {
            self.commit_annotation_box(editor);
        } else if !cancel {
            self.annotate.box_editor = Some(editor);
        }
    }

    fn commit_annotation_box(&mut self, editor: BoxEditor) {
        let Some(open) = &mut self.open else { return };
        if !Arc::ptr_eq(&editor.source, &open.doc) {
            self.notice =
                Some("The document changed. Open the annotation again to edit it.".into());
            return;
        }
        let page = editor.page;
        let annotation = editor.annotation();
        let mut selected = editor;
        match selected.target {
            Target::New => {
                open.session.add_annot(page, annotation);
                selected.target =
                    Target::Added(open.session.added_annots().len().saturating_sub(1));
            }
            Target::Added(index) => {
                if open.session.replace_annot(index, annotation).is_none() {
                    return;
                }
            }
            Target::Saved(ordinal) => {
                open.session.replace_saved_annot(page, ordinal, annotation);
                selected.target =
                    Target::Added(open.session.added_annots().len().saturating_sub(1));
            }
        }
        self.rebuild(&HashSet::from([page]), false);
        if let Some(open) = &self.open {
            selected.source = open.doc.clone();
            self.annotate.selected_box = Some(selected);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_moves_and_resizes_each_kind_at_a_narrow_width() {
        use egui::{Event, Modifiers, PointerButton, Pos2, Vec2};
        let ctx = egui::Context::default();
        let mut viewer = Viewer::blank(
            ctx.clone(),
            crate::settings::Settings {
                check_updates: false,
                orient_on_open: false,
                ocr: false,
                ..Default::default()
            },
        );
        let frame = |viewer: &mut Viewer, events| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(280.0, 500.0),
                )),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(2.0);
            let mut output = ctx.run_ui(input, |ui| {
                egui::CentralPanel::no_frame().show(ui, |ui| viewer.page_view(ui));
            });
            output.textures_delta.clear();
        };
        let project = |viewer: &Viewer, point: Point| {
            let p = viewer
                .open
                .as_ref()
                .unwrap()
                .layout
                .user_to_layout(0)
                .unwrap()
                .apply(point);
            egui::pos2(
                (p.x + viewer.centre_shift()) as f32 - viewer.offset.x,
                p.y as f32 - viewer.offset.y,
            )
        };
        let drag = |viewer: &mut Viewer, start, end| {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            };
            frame(
                viewer,
                vec![Event::PointerMoved(start), button(start, true)],
            );
            frame(viewer, vec![Event::PointerMoved(end)]);
            frame(viewer, vec![button(end, false)]);
        };
        for kind in [BoxTool::Rectangle, BoxTool::Ellipse, BoxTool::Text] {
            viewer.open_bytes(
                crate::app::quality_tests::fixture(1),
                "Handles.pdf".into(),
                None,
            );
            viewer.place_annotation_box(0, Point::new(15.0, 150.0), kind);
            let mut editor = viewer.annotate.box_editor.take().unwrap();
            if kind == BoxTool::Text {
                editor.content = BoxContent::Text("Drag this box".into());
            }
            viewer.commit_annotation_box(editor);
            if kind == BoxTool::Ellipse {
                let saved = viewer.open.as_ref().unwrap().doc.data().to_vec();
                viewer.open_bytes(saved, "Reopened ellipse.pdf".into(), None);
            }
            frame(&mut viewer, vec![]);
            let bounds = |viewer: &Viewer| {
                let open = viewer.open.as_ref().unwrap();
                open.session
                    .added_annots()
                    .first()
                    .map(|(_, annot)| annot.rect())
                    .or_else(|| viewer.saved_annotation_box(0, 1).map(|annot| annot.rect()))
                    .unwrap()
            };
            let initial = bounds(&viewer);
            let center = project(
                &viewer,
                Point::new(
                    (initial[0] + initial[2]) / 2.0,
                    (initial[1] + initial[3]) / 2.0,
                ),
            );
            drag(&mut viewer, center, center + Vec2::new(9.0, -10.0));
            let moved = bounds(&viewer);
            assert!(
                moved[0] > initial[0] && moved[1] > initial[1],
                "{kind:?}: {moved:?}"
            );
            assert!((moved[2] - moved[0] - (initial[2] - initial[0])).abs() < 0.01);
            let corner = project(&viewer, Point::new(moved[2], moved[3]));
            drag(&mut viewer, corner, corner + Vec2::new(12.0, -9.0));
            let resized = bounds(&viewer);
            assert!(
                resized[2] > moved[2] && resized[3] > moved[3],
                "{kind:?}: {resized:?}"
            );
            assert_eq!(&resized[..2], &moved[..2]);
            viewer.undo_mark();
            assert_eq!(bounds(&viewer), moved);
        }
    }

    #[test]
    fn can_edit_an_added_box_and_a_saved_text_box_then_undo() {
        let ctx = egui::Context::default();
        let mut viewer = Viewer::blank(
            ctx,
            crate::settings::Settings {
                check_updates: false,
                orient_on_open: false,
                ocr: false,
                ..Default::default()
            },
        );
        viewer.open_bytes(
            crate::app::quality_tests::fixture(1),
            "Boxes.pdf".into(),
            None,
        );
        viewer.place_annotation_box(0, Point::new(20.0, 174.0), BoxTool::Text);
        let mut editor = viewer.annotate.box_editor.take().unwrap();
        editor.content = BoxContent::Text("First text".into());
        viewer.commit_annotation_box(editor);
        viewer.edit_added_annotation_box(0);
        let mut editor = viewer.annotate.box_editor.take().unwrap();
        editor.geometry[0] += 4.0;
        editor.content = BoxContent::Text("Edited text".into());
        viewer.commit_annotation_box(editor);
        let edited = viewer.open.as_ref().unwrap().session.added_annots()[0]
            .1
            .clone();
        assert_eq!(edited.rect()[0], 24.0);
        let saved = viewer.open.as_ref().unwrap().doc.data().to_vec();
        viewer.open_bytes(saved, "Saved boxes.pdf".into(), None);
        let reopened = viewer.saved_annotation_box(0, 1).unwrap();
        assert_eq!(reopened.markup, edited.markup);
        assert!(
            reopened
                .color
                .iter()
                .zip(edited.color)
                .all(|(a, b)| (a - b).abs() < 0.000001)
        );
        viewer.edit_saved_annotation_box(0, 1);
        let mut editor = viewer.annotate.box_editor.take().unwrap();
        editor.content = BoxContent::Text("Reopened edit".into());
        viewer.commit_annotation_box(editor);
        viewer.undo_mark();
        assert_eq!(viewer.saved_annotation_box(0, 1), Some(reopened));
    }
}
