use std::collections::HashSet;

use atelier_form::{Graphic, Markup, NewAnnot};
use atelier_raster::{Point, Transform};
use eframe::egui::{self, Pos2, Rect, Response, Stroke, StrokeKind, Vec2};

use super::Viewer;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Rectangle,
    Ellipse,
    Arrow,
    Text,
    Edit,
}

struct Drag {
    page: usize,
    from: Point,
    to: Point,
    editing: Option<(usize, Option<Point>)>,
}

struct TextBox {
    area: Drag,
    text: String,
}

#[derive(Default)]
pub(super) struct Geometry {
    tool: Option<Tool>,
    selected: Option<usize>,
    drag: Option<Drag>,
    text_box: Option<TextBox>,
}

fn reshape(drag: &Drag, anchor: Option<Point>) -> Transform {
    if let Some(anchor) = anchor {
        let ratio = |end: f64, start: f64, anchor: f64| {
            if (start - anchor).abs() < 1.0 {
                1.0
            } else {
                ((end - anchor) / (start - anchor)).clamp(0.1, 10.0)
            }
        };
        Transform::translate(-anchor.x, -anchor.y)
            .then(&Transform::scale(
                ratio(drag.to.x, drag.from.x, anchor.x),
                ratio(drag.to.y, drag.from.y, anchor.y),
            ))
            .then(&Transform::translate(anchor.x, anchor.y))
    } else {
        Transform::translate(drag.to.x - drag.from.x, drag.to.y - drag.from.y)
    }
}

impl Viewer {
    pub(super) fn begin_geometry(&mut self, tool: Tool) {
        self.set_tool(super::annotate::Tool::Select);
        self.geometry = Geometry {
            tool: Some(tool),
            ..Geometry::default()
        };
    }

    pub(super) fn geometry_bar(&mut self, ui: &mut egui::Ui) {
        let Some(tool) = self.geometry.tool else {
            return;
        };
        if self.organize.grid
            || self.annotate.tool != super::annotate::Tool::Select
            || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.geometry = Geometry::default();
            return;
        }
        egui::Panel::bottom("geometry-tools").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(match tool {
                    Tool::Rectangle => "Drag to draw a rectangle",
                    Tool::Ellipse => "Drag to draw an ellipse",
                    Tool::Arrow => "Drag from the tail to the arrow tip",
                    Tool::Text => "Drag to place a text box",
                    Tool::Edit => "Select a mark added in this session. Drag to move it or drag its corner to resize.",
                });
                if ui.button("Done").clicked() { self.geometry = Geometry::default(); }
            });
        });
    }

    pub(super) fn geometry_pointer(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        origin: Pos2,
    ) -> bool {
        let Some(tool) = self.geometry.tool else {
            return false;
        };
        let Some(open) = &self.open else {
            return false;
        };
        let to_pos = |page: usize, point: Point| {
            let at = open.layout.user_to_layout(page)?.apply(point);
            Some(origin + Vec2::new(at.x as f32, at.y as f32))
        };
        let to_point = |page, pos: Pos2| {
            let delta = pos - origin;
            open.layout
                .to_user(page, f64::from(delta.x), f64::from(delta.y))
        };
        let added = if tool == Tool::Edit {
            open.session.added_annots()
        } else {
            Vec::new()
        };
        let annotation_rect = |index: usize| {
            let &(page, annot) = added.get(index)?;
            let [x0, y0, x1, y1] = annot.rect();
            Some((
                page,
                Rect::from_two_pos(
                    to_pos(page, Point::new(x0, y0))?,
                    to_pos(page, Point::new(x1, y1))?,
                ),
            ))
        };
        let hit = |pos| {
            (0..added.len()).rev().find(|&index| {
                annotation_rect(index).is_some_and(|(_, rect)| rect.expand(3.0).contains(pos))
            })
        };
        if response.hovered() {
            ui.ctx().set_cursor_icon(if tool == Tool::Edit {
                egui::CursorIcon::Move
            } else {
                egui::CursorIcon::Crosshair
            });
        }
        if response.clicked() && tool == Tool::Edit {
            self.geometry.selected = response.interact_pointer_pos().and_then(hit);
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(start) = ui.input(|i| i.pointer.press_origin())
        {
            if tool == Tool::Edit {
                if let Some(index) = self
                    .geometry
                    .selected
                    .filter(|&index| {
                        annotation_rect(index)
                            .is_some_and(|(_, rect)| rect.expand(7.0).contains(start))
                    })
                    .or_else(|| hit(start))
                    && let Some((page, rect)) = annotation_rect(index)
                    && let Some(from) = to_point(page, start)
                {
                    self.geometry.selected = Some(index);
                    let anchor = if start.distance(rect.right_bottom()) <= 9.0 {
                        to_point(page, rect.left_top())
                    } else {
                        None
                    };
                    self.geometry.drag = Some(Drag {
                        page,
                        from,
                        to: from,
                        editing: Some((index, anchor)),
                    });
                }
            } else {
                let delta = start - origin;
                if let Some((page, _, _)) =
                    open.layout.page_at(f64::from(delta.x), f64::from(delta.y))
                    && let Some(from) = to_point(page, start)
                {
                    self.geometry.drag = Some(Drag {
                        page,
                        from,
                        to: from,
                        editing: None,
                    });
                }
            }
        }
        if let Some(drag) = &mut self.geometry.drag
            && let Some(pos) = response.interact_pointer_pos()
            && let Some(to) = to_point(drag.page, pos)
            && let Ok(pages) = open.doc.pages()
            && let Some(page) = pages.get(drag.page)
        {
            drag.to = Point::new(
                to.x.clamp(page.crop_box.x0, page.crop_box.x1),
                to.y.clamp(page.crop_box.y0, page.crop_box.y1),
            );
        }
        let stroke = Stroke::new(2.0, ui.visuals().selection.bg_fill);
        if let Some(drag) = &self.geometry.drag {
            if let Some((index, anchor)) = drag.editing
                && let Some(&(_, annot)) = added.get(index)
            {
                let [x0, y0, x1, y1] = annot.rect();
                let trans = reshape(drag, anchor);
                if let (Some(a), Some(b)) = (
                    to_pos(drag.page, trans.apply(Point::new(x0, y0))),
                    to_pos(drag.page, trans.apply(Point::new(x1, y1))),
                ) {
                    ui.painter().rect_stroke(
                        Rect::from_two_pos(a, b),
                        0.0,
                        stroke,
                        StrokeKind::Outside,
                    );
                }
            } else if let (Some(from), Some(to)) =
                (to_pos(drag.page, drag.from), to_pos(drag.page, drag.to))
            {
                let rect = Rect::from_two_pos(from, to);
                match tool {
                    Tool::Ellipse => {
                        ui.painter().add(egui::Shape::ellipse_stroke(
                            rect.center(),
                            rect.size() / 2.0,
                            stroke,
                        ));
                    }
                    Tool::Arrow => ui.painter().arrow(from, to - from, stroke),
                    _ => {
                        ui.painter()
                            .rect_stroke(rect, 0.0, stroke, StrokeKind::Outside);
                    }
                }
            }
        } else if let Some(index) = self.geometry.selected
            && let Some((_, rect)) = annotation_rect(index)
        {
            ui.painter()
                .rect_stroke(rect, 0.0, stroke, StrokeKind::Outside);
            ui.painter().rect_filled(
                Rect::from_center_size(rect.right_bottom(), Vec2::splat(9.0)),
                1.0,
                stroke.color,
            );
        }
        if response.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(drag) = self.geometry.drag.take()
            && (drag.to - drag.from).length() >= 3.0
        {
            if let Some((index, anchor)) = drag.editing {
                let open = self.open.as_mut().unwrap();
                let previous = open.session.clone();
                if let Some(page) = open
                    .session
                    .transform_added_annot(index, reshape(&drag, anchor))
                    && !self.try_rebuild(&HashSet::from([page]), false)
                {
                    self.open.as_mut().unwrap().session = previous;
                }
            } else if tool == Tool::Text {
                if (drag.to.x - drag.from.x).abs() >= 20.0
                    && (drag.to.y - drag.from.y).abs() >= 12.0
                {
                    self.geometry.text_box = Some(TextBox {
                        area: drag,
                        text: String::new(),
                    });
                }
            } else if let Some(kind) = match tool {
                Tool::Rectangle => Some(Graphic::Rectangle),
                Tool::Ellipse => Some(Graphic::Ellipse),
                Tool::Arrow => Some(Graphic::Arrow),
                _ => None,
            } {
                self.commit_graphic(drag, kind);
            }
        }
        true
    }

    fn commit_graphic(&mut self, drag: Drag, kind: Graphic) {
        let Some(open) = &mut self.open else {
            return;
        };
        let previous = open.session.clone();
        open.session.add_annot(
            drag.page,
            NewAnnot {
                markup: Markup::Graphic {
                    kind,
                    from: drag.from,
                    to: drag.to,
                    width: 1.6,
                },
                color: [0.05, 0.18, 0.55],
            },
        );
        if !self.try_rebuild(&HashSet::from([drag.page]), false) {
            self.open.as_mut().unwrap().session = previous;
        }
    }

    pub(super) fn geometry_text_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.geometry.text_box.take() else {
            return;
        };
        let mut done = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("annotation-text-box")).show(ctx, |ui| {
            ui.heading("Text box");
            ui.add(
                egui::TextEdit::multiline(&mut draft.text)
                    .char_limit(512)
                    .hint_text("Annotation text"),
            );
            ui.horizontal(|ui| {
                done = ui
                    .add_enabled(
                        !draft.text.trim().is_empty(),
                        egui::Button::new("Add text box"),
                    )
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if done {
            self.commit_graphic(draft.area, Graphic::Text(draft.text));
        } else if !cancel {
            self.geometry.text_box = Some(draft);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_and_form_edits_share_undo_and_redo_with_page_removal() {
        let mut viewer = Viewer::blank(
            egui::Context::default(),
            crate::settings::Settings {
                ocr: false,
                orient_on_open: false,
                check_updates: false,
                ..Default::default()
            },
        );
        viewer.open_bytes(
            super::super::quality_tests::fixture(2),
            "Markup.pdf".into(),
            None,
        );
        viewer
            .open
            .as_mut()
            .unwrap()
            .session
            .set(0, atelier_form::Value::Text("Edited".into()));
        viewer.rebuild(&HashSet::from([0]), false);
        viewer.commit_graphic(
            Drag {
                page: 1,
                from: Point::new(50.0, 100.0),
                to: Point::new(150.0, 160.0),
                editing: None,
            },
            Graphic::Arrow,
        );
        let open = viewer.open.as_ref().unwrap();
        assert!(open.doc.pages().unwrap()[1].dict.contains_key(b"Annots"));
        viewer.delete_pages(&[1]);
        assert_eq!(viewer.open.as_ref().unwrap().session.page_count(), 1);
        assert!(viewer.apply_edit_history(false));
        let open = viewer.open.as_ref().unwrap();
        assert!(open.doc.pages().unwrap()[1].dict.contains_key(b"Annots"));
        assert!(viewer.apply_edit_history(false));
        let open = viewer.open.as_ref().unwrap();
        assert!(!open.doc.pages().unwrap()[1].dict.contains_key(b"Annots"));
        assert_eq!(
            open.form.as_ref().unwrap().form.fields[0].value.display(),
            "Edited"
        );
        assert!(viewer.apply_edit_history(false));
        assert!(!viewer.is_dirty());
        for _ in 0..3 {
            assert!(viewer.apply_edit_history(true));
        }
        assert_eq!(viewer.open.as_ref().unwrap().session.page_count(), 1);
    }
}
