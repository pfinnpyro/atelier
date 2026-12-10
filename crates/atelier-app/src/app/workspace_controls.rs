use eframe::egui::{self, Align2, Rect, Vec2};

use crate::{
    commands::{Command as C, Entry::Item, MARK},
    icons::{self, Icon},
    settings::ButtonDisplay,
};

use super::{CanvasTools, Viewer};

impl Viewer {
    pub(super) fn views_sidebar(&mut self, ui: &mut egui::Ui) {
        let have_document = self.open.is_some();
        let mut expanded = have_document
            && (self.views_expanded || self.inspector.open || self.annotate.comments_open);
        let collapsed = egui::Panel::right("views-rail")
            .exact_size(42.0)
            .resizable(false);
        let panel = egui::Panel::right("views-sidebar")
            .default_size(340.0)
            .size_range(super::controls::sidebar_width(ui, 150.0))
            .resizable(true);
        let was_expanded = expanded;
        egui::Panel::show_switched(ui, &mut expanded, collapsed, panel, |ui, wide| {
            ui.horizontal(|ui| {
                let label = if wide {
                    "Collapse views sidebar"
                } else {
                    "Expand views sidebar"
                };
                if ui
                    .add_enabled(
                        have_document,
                        Icon::SidebarRight.button().selected(wide),
                    )
                    .on_hover_text(label)
                    .clicked()
                {
                    self.views_expanded = !wide;
                    if self.views_expanded {
                        if !self.annotate.comments_open {
                            self.inspector.open = true;
                        }
                    } else {
                        self.inspector.open = false;
                        if self.annotate.comments_open {
                            self.annotate.toggle_comments();
                        }
                    }
                }
                if wide {
                    if icons::button(ui, Icon::Tools, "Inspector").clicked() {
                        self.run_command(C::Inspector);
                    }
                    if icons::button(ui, Icon::Comments, "Comments").clicked() {
                        self.run_command(C::Comments);
                    }
                    self.command_button(
                        ui,
                        "Highlight form fields",
                        Icon::Forms,
                        ButtonDisplay::IconOnly,
                        C::Fields,
                    );
                    self.command_button(
                        ui,
                        "Layout guides",
                        Icon::FitPage,
                        ButtonDisplay::IconOnly,
                        C::LayoutGuides,
                    );
                    if self
                        .open
                        .as_ref()
                        .is_some_and(|open| !open.warnings.is_empty())
                        && icons::button(ui, Icon::Warning, "Document warnings").clicked()
                    {
                        self.show_warnings = !self.show_warnings;
                    }
                }
            });
            if wide && have_document {
                ui.separator();
                if self.annotate.comments_open {
                    self.comments_panel(ui);
                } else if self.inspector.open {
                    self.inspector_panel(ui);
                }
            }
        });
        if was_expanded && !expanded {
            self.views_expanded = false;
            self.inspector.open = false;
            if self.annotate.comments_open {
                self.annotate.toggle_comments();
            }
        }
    }

    pub(super) fn canvas_overlays(&mut self, ctx: &egui::Context, canvas: Rect) {
        if canvas.width() < 90.0 || canvas.height() < 90.0 {
            return;
        }
        let inset = canvas.shrink(8.0);
        let overlay = |id, pivot, position| {
            egui::Area::new(egui::Id::unique(id))
                .order(egui::Order::Foreground)
                .movable(false)
                .pivot(pivot)
                .fixed_pos(position)
                .constrain_to(inset)
        };
        if self.reviewing_fields() {
            overlay(
                "canvas-forms",
                Align2::LEFT_BOTTOM,
                inset.left_bottom() - Vec2::new(0.0, 72.0),
            )
            .show(ctx, |ui| {
                ui.set_max_width(inset.width());
                self.fields_bar(ui);
            });
        } else if let Some(mode) = self.canvas_tools {
            overlay("canvas-edit-review", Align2::LEFT_TOP, inset.left_top()).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width((inset.width() - 80.0).max(100.0));
                    ui.horizontal_wrapped(|ui| {
                        let mut picked = None;
                        match mode {
                            CanvasTools::Edit => {
                                if self.content_editor.active {
                                    self.content_edit_status(ui);
                                } else if self.command_enabled(C::EditPdfCanvas)
                                    && ui.button("Edit text & layout").clicked()
                                {
                                    picked = Some(C::EditPdfCanvas);
                                }
                                ui.menu_button("Mark", |ui| {
                                    self.menu_entries(ui, MARK, &mut picked)
                                });
                            }
                            CanvasTools::Review => {
                                self.menu_entries(
                                    ui,
                                    &[Item(C::ComparePdfs, "Compare with PDF…", "")],
                                    &mut picked,
                                );
                                ui.menu_button("Draw as", |ui| {
                                    self.menu_entries(
                                        ui,
                                        &[
                                            Item(C::Draw, "Freehand", ""),
                                            Item(C::DrawRectangle, "Rectangle", ""),
                                            Item(C::DrawEllipse, "Ellipse", ""),
                                            Item(C::DrawArrow, "Arrow", ""),
                                            Item(C::DrawTextBox, "Text box", ""),
                                        ],
                                        &mut picked,
                                    )
                                });
                                ui.menu_button("Accessibility", |ui| self.accessibility_checks(ui));
                            }
                        }
                        if let Some(command) = picked {
                            self.run_command(command);
                        }
                        if icons::button(ui, Icon::Close, "Exit canvas tools").clicked() {
                            self.toggle_canvas_tools(mode);
                        }
                    });
                });
            });
        }
        overlay("canvas-rotation", Align2::RIGHT_TOP, inset.right_top()).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    self.command_button(
                        ui,
                        "Rotate left",
                        Icon::Undo,
                        ButtonDisplay::IconOnly,
                        C::RotateLeft,
                    );
                    self.command_button(
                        ui,
                        "Rotate right",
                        Icon::Redo,
                        ButtonDisplay::IconOnly,
                        C::RotateRight,
                    );
                });
            });
        });
        overlay("canvas-zoom", Align2::RIGHT_BOTTOM, inset.right_bottom()).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(inset.width());
                ui.horizontal_wrapped(|ui| {
                    let animation = ui.ctx().animate_bool_with_time(
                        egui::Id::unique("canvas-zoom-expanded"),
                        self.zoom_expanded,
                        0.18,
                    );
                    if animation > 0.0 {
                        let full_width = (inset.width() - 84.0).clamp(88.0, 190.0);
                        let height = if full_width < 175.0 { 66.0 } else { 32.0 };
                        let (visible, _) = ui.allocate_exact_size(
                            Vec2::new(full_width * animation, height),
                            egui::Sense::hover(),
                        );
                        let rect = Rect::from_min_size(
                            egui::pos2(visible.right() - full_width, visible.top()),
                            Vec2::new(full_width, height),
                        );
                        let mut child = ui.new_child(
                            egui::UiBuilder::new().id_salt("zoom-slider").max_rect(rect),
                        );
                        child.set_clip_rect(ui.clip_rect().intersect(visible));
                        child.horizontal_wrapped(|ui| {
                            self.command_button(
                                ui,
                                "Zoom out",
                                Icon::Minus,
                                ButtonDisplay::IconOnly,
                                C::ZoomOut,
                            );
                            self.zoom_amount(ui);
                            self.command_button(
                                ui,
                                "Zoom in",
                                Icon::Plus,
                                ButtonDisplay::IconOnly,
                                C::ZoomIn,
                            );
                            ui.menu_button("Fit", |ui| {
                                let mut picked = None;
                                self.menu_entries(
                                    ui,
                                    &[
                                        crate::commands::Entry::Check(C::FitWidth, "Fit Width", ""),
                                        crate::commands::Entry::Check(C::FitPage, "Fit Page", ""),
                                        Item(C::ActualSize, "Actual Size", "Mod+0"),
                                        crate::commands::Entry::Check(
                                            C::SideBySide,
                                            "Side by Side",
                                            "",
                                        ),
                                    ],
                                    &mut picked,
                                );
                                if let Some(command) = picked {
                                    self.run_command(command);
                                }
                            });
                        });
                    }
                    let icon = if self.zoom_expanded {
                        Icon::Right
                    } else {
                        Icon::Left
                    };
                    if icons::button(ui, icon, "Expand or collapse zoom controls").clicked() {
                        self.zoom_expanded = !self.zoom_expanded;
                    }
                    let zoom = icons::button(ui, Icon::Find, "Zoom controls (click or hold)");
                    let now = ui.input(|i| i.time);
                    if zoom.is_pointer_button_down_on() {
                        let since = *self.zoom_pressed_at.get_or_insert(now);
                        if now - since >= 0.45 {
                            self.zoom_expanded = !self.zoom_expanded;
                            self.zoom_pressed_at = Some(f64::INFINITY);
                        } else if since.is_finite() {
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_secs_f64(
                                    0.45 - (now - since),
                                ));
                        }
                    } else {
                        let held = self
                            .zoom_pressed_at
                            .take()
                            .is_some_and(|since| !since.is_finite());
                        if zoom.clicked() && !held {
                            self.zoom_expanded = !self.zoom_expanded;
                        }
                    }
                });
            });
        });
    }

    fn accessibility_checks(&self, ui: &mut egui::Ui) {
        let Some(open) = &self.open else { return };
        let Ok(catalog) = open.doc.catalog() else {
            ui.label("Document catalog unavailable");
            return;
        };
        ui.label(if catalog.contains_key(b"StructTreeRoot") {
            "Structure tree present"
        } else {
            "Structure tree missing"
        });
        ui.label(if catalog.contains_key(b"Lang") {
            "Document language present"
        } else {
            "Document language missing"
        });
    }
}
