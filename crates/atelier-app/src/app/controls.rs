//! Shared, theme-derived desktop controls. Native widgets keep keyboard and
//! accessibility semantics; the connected geometry is drawn as one surface.
use eframe::egui::{self, CornerRadius, Response, Stroke, Vec2};

pub(super) const HEIGHT: f32 = 30.0;
const TOOLBAR_WIDTH: f32 = 150.0;
use crate::settings::ButtonDisplay;

/// The toolbar's icons are the app's SVG icons, which stay sharp at any
/// display scale.
pub(super) use crate::icons::Icon;

pub(super) fn wrapped_tool_row(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    let reserved_height = ui.available_height();
    ui.horizontal_wrapped(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        contents(ui);
    });
    // Panels anchor and clip using their previous height. Lay out again when
    // a resize or tool switch changes the number of rows.
    if (ui.min_rect().height() - reserved_height).abs() > 1.0 {
        ui.ctx().request_discard("tool panel height changed");
        ui.ctx().request_repaint();
    }
}

fn icon(ui: &egui::Ui, rect: egui::Rect, kind: Icon, color: egui::Color32) {
    kind.image().tint(color).paint_at(
        ui,
        egui::Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
    );
}

fn content_width(ui: &egui::Ui, label: &str, display: ButtonDisplay) -> f32 {
    let text = ui
        .painter()
        .layout_no_wrap(
            label.into(),
            egui::FontId::proportional(13.0),
            ui.visuals().text_color(),
        )
        .size()
        .x;
    match display {
        ButtonDisplay::IconOnly => 32.0,
        ButtonDisplay::TextOnly => text + 20.0,
        ButtonDisplay::IconAndText => text + 44.0,
    }
}
fn content(
    ui: &egui::Ui,
    rect: egui::Rect,
    label: &str,
    kind: Icon,
    display: ButtonDisplay,
    color: egui::Color32,
) {
    if display != ButtonDisplay::TextOnly {
        icon(
            ui,
            egui::Rect::from_center_size(
                egui::pos2(rect.min.x + 16.0, rect.center().y),
                Vec2::splat(16.0),
            ),
            kind,
            color,
        );
    }
    if display != ButtonDisplay::IconOnly {
        let x = rect.min.x
            + if display == ButtonDisplay::IconAndText {
                32.0
            } else {
                10.0
            };
        ui.painter().text(
            egui::pos2(x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.0),
            color,
        );
    }
}
fn response(ui: &mut egui::Ui, rect: egui::Rect, id: egui::Id, label: &str) -> Response {
    let response = ui.interact(rect, id, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    response
}

pub(super) fn toolbar_button(
    ui: &mut egui::Ui,
    label: &str,
    kind: Icon,
    display: ButtonDisplay,
    enabled: bool,
    selected: bool,
) -> Response {
    ui.add_enabled(enabled, |ui: &mut egui::Ui| {
        let width = if display == ButtonDisplay::IconOnly
            && ui.layout().main_dir() == egui::Direction::TopDown
        {
            57.0 // The collapsed split button's 32-point main control plus its 25-point menu.
        } else if display == ButtonDisplay::IconOnly {
            32.0
        } else {
            TOOLBAR_WIDTH
        };
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, HEIGHT), egui::Sense::hover());
        let response = response(ui, rect, ui.auto_id_with(label), label);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label)
        });
        let visuals = ui.style().interact_selectable(&response, selected);
        let fill = if selected {
            ui.visuals().selection.bg_fill
        } else {
            visuals.weak_bg_fill
        };
        ui.painter().rect(
            rect,
            6.0,
            fill,
            Stroke::new(1.0, visuals.bg_stroke.color),
            egui::StrokeKind::Inside,
        );
        if display == ButtonDisplay::IconOnly {
            icon(ui, rect, kind, visuals.text_color());
        } else {
            content(ui, rect, label, kind, display, visuals.text_color());
        }
        response.on_hover_text(label)
    })
}

/// Fixed geometry: hover changes only paint, never margins or border width.
pub(super) fn split_button(
    ui: &mut egui::Ui,
    label: &str,
    kind: Icon,
    display: ButtonDisplay,
    menu_help: &str,
) -> (Response, Response) {
    split_button_with_menu_icon(ui, label, kind, display, menu_help, None)
}

pub(super) fn split_button_with_menu_icon(
    ui: &mut egui::Ui,
    label: &str,
    kind: Icon,
    display: ButtonDisplay,
    menu_help: &str,
    menu_icon: Option<Icon>,
) -> (Response, Response) {
    let menu_width = if menu_icon.is_some() && display == ButtonDisplay::IconAndText {
        content_width(ui, menu_help, display)
    } else {
        25.0
    };
    let size = Vec2::new(
        if display == ButtonDisplay::IconOnly {
            content_width(ui, label, display) + menu_width
        } else {
            TOOLBAR_WIDTH
        },
        HEIGHT,
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let main_rect = rect.with_max_x(rect.max.x - menu_width);
    let arrow_rect = rect.with_min_x(main_rect.max.x);
    let main = response(ui, main_rect, ui.auto_id_with((label, "primary")), label);
    let arrow = response(ui, arrow_rect, ui.auto_id_with((label, "menu")), menu_help);
    let base = ui.visuals().widgets.inactive;
    let main_visual = ui.style().interact(&main);
    let arrow_visual = ui.style().interact(&arrow);
    ui.painter().rect_filled(
        main_rect,
        CornerRadius {
            nw: 6,
            sw: 6,
            ne: 0,
            se: 0,
        },
        main_visual.weak_bg_fill,
    );
    ui.painter().rect_filled(
        arrow_rect,
        CornerRadius {
            nw: 0,
            sw: 0,
            ne: 6,
            se: 6,
        },
        arrow_visual.weak_bg_fill,
    );
    ui.painter().rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0, base.bg_stroke.color),
        egui::StrokeKind::Inside,
    );
    ui.painter().line_segment(
        [
            arrow_rect.left_top() + Vec2::new(0.0, 6.0),
            arrow_rect.left_bottom() - Vec2::new(0.0, 6.0),
        ],
        Stroke::new(1.0, base.bg_stroke.color),
    );
    content(
        ui,
        main_rect,
        label,
        kind,
        display,
        main_visual.text_color(),
    );
    if let Some(menu_icon) = menu_icon {
        if display == ButtonDisplay::IconAndText {
            content(
                ui,
                arrow_rect,
                menu_help,
                menu_icon,
                display,
                arrow_visual.text_color(),
            );
        } else {
            icon(ui, arrow_rect, menu_icon, arrow_visual.text_color());
        }
    } else {
        let c = arrow_rect.center();
        ui.painter().add(egui::Shape::line(
            vec![
                c + Vec2::new(-3.0, -1.5),
                c + Vec2::new(0.0, 1.5),
                c + Vec2::new(3.0, -1.5),
            ],
            Stroke::new(1.5, arrow_visual.text_color()),
        ));
    }
    (main, arrow.on_hover_text(menu_help))
}

/// A single tab surface; the close target is embedded rather than a sibling button.
pub(super) fn document_tab(
    ui: &mut egui::Ui,
    id: usize,
    label: &str,
    selected: bool,
    close_tip: &str,
) -> (Response, Response) {
    let font = egui::FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font, ui.visuals().text_color());
    let width = (galley.size().x + 52.0).clamp(110.0, 280.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 32.0), egui::Sense::hover());
    let close_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 17.0, rect.center().y),
        Vec2::splat(24.0),
    );
    // Tabs are dragged to put them in another order or out of the window.
    let tab = ui.interact(
        rect.with_max_x(close_rect.left()),
        ui.auto_id_with(("document-tab", id)),
        egui::Sense::click_and_drag(),
    );
    tab.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), selected, label)
    });
    let close = response(
        ui,
        close_rect,
        ui.auto_id_with(("close-tab", id)),
        "Close tab",
    );
    let fill = if selected {
        ui.visuals().widgets.active.weak_bg_fill
    } else if tab.hovered() || close.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    if selected {
        ui.painter().line_segment(
            [
                rect.left_bottom() + Vec2::new(6.0, -1.0),
                rect.right_bottom() - Vec2::new(6.0, 1.0),
            ],
            Stroke::new(2.0, ui.visuals().selection.bg_fill),
        );
    }
    ui.painter_at(rect.with_max_x(close_rect.left() - 4.0))
        .galley(
            egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
            galley,
            ui.visuals().text_color(),
        );
    if close.hovered() || close.has_focus() {
        ui.painter()
            .rect_filled(close_rect, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    crate::icons::Icon::Close
        .image()
        .tint(ui.style().interact(&close).text_color())
        .paint_at(
            ui,
            egui::Rect::from_center_size(close_rect.center(), Vec2::splat(12.0)),
        );
    (tab, close.on_hover_text(close_tip))
}

pub(super) fn style(ctx: &egui::Context) {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            style.spacing.item_spacing = Vec2::new(8.0, 7.0);
            style.spacing.button_padding = Vec2::new(10.0, 5.0);
            style.spacing.interact_size.y = 28.0;
            style.visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
            style.visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
            style.visuals.widgets.active.corner_radius = CornerRadius::same(6);
            style.visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);
        });
    }
}

pub(super) fn high_contrast_black(ctx: &egui::Context) {
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let mut visuals = egui::Visuals::dark();
        visuals.override_text_color = Some(egui::Color32::WHITE);
        visuals.panel_fill = egui::Color32::BLACK;
        visuals.window_fill = egui::Color32::BLACK;
        visuals.extreme_bg_color = egui::Color32::BLACK;
        visuals.faint_bg_color = egui::Color32::from_gray(18);
        visuals.code_bg_color = egui::Color32::BLACK;
        visuals.selection.bg_fill = egui::Color32::WHITE;
        visuals.selection.stroke.color = egui::Color32::BLACK;
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.bg_fill = egui::Color32::BLACK;
            widget.weak_bg_fill = egui::Color32::from_gray(18);
            widget.bg_stroke.color = egui::Color32::WHITE;
            widget.fg_stroke.color = egui::Color32::WHITE;
        }
        style.visuals = visuals;
    });
}

pub(super) fn parse_zoom(text: &str) -> Option<f64> {
    let value = text
        .trim()
        .trim_end_matches('%')
        .trim()
        .parse::<f64>()
        .ok()?;
    (value.is_finite() && (10.0..=800.0).contains(&value)).then_some(value / 100.0)
}

/// Keep enough of the remaining window available for the document.
pub(super) fn sidebar_width(ui: &egui::Ui, minimum: f32) -> std::ops::RangeInclusive<f32> {
    let available = ui.available_width();
    let maximum = (available - 150.0).max(available * 0.42).max(1.0);
    minimum.min(maximum)..=maximum
}

#[cfg(test)]
mod tests {
    use super::parse_zoom;
    #[test]
    fn custom_zoom_rejects_invalid_values() {
        assert_eq!(parse_zoom(" 125.5% "), Some(1.255));
        assert_eq!(parse_zoom("10"), Some(0.1));
        assert_eq!(parse_zoom("800%"), Some(8.0));
        for value in ["NaN", "inf", "0", "-20", "801", "hello", ""] {
            assert_eq!(parse_zoom(value), None);
        }
    }
    #[test]
    fn split_hover_preserves_bounds_and_following_controls_in_every_mode() {
        use super::*;
        let ctx = egui::Context::default();
        for display in [
            ButtonDisplay::IconOnly,
            ButtonDisplay::IconAndText,
            ButtonDisplay::TextOnly,
        ] {
            let mut positions = Vec::new();
            for step in 0..4 {
                let pointer = match step {
                    1 => positions
                        .first()
                        .map(|(main, _, _): &(egui::Rect, egui::Rect, egui::Rect)| main.center()),
                    2 => positions.first().map(|(_, arrow, _)| arrow.center()),
                    _ => None,
                };
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(800.0, 200.0),
                        )),
                        events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                        ..Default::default()
                    },
                    |ui| {
                        ui.horizontal(|ui| {
                            let (main, arrow) =
                                split_button(ui, "Open", Icon::Open, display, "Recent files");
                            let next =
                                toolbar_button(ui, "Fit page", Icon::FitPage, display, true, false);
                            assert_eq!(main.rect.height(), HEIGHT);
                            assert_eq!(arrow.rect.height(), HEIGHT);
                            assert_eq!(main.rect.right(), arrow.rect.left());
                            assert_eq!(main.rect.center().y, next.rect.center().y);
                            positions.push((main.rect, arrow.rect, next.rect));
                        });
                    },
                );
                output.textures_delta.clear();
            }
            assert!(
                positions.windows(2).all(|pair| pair[0] == pair[1]),
                "hover changed geometry in {display:?}"
            );
        }
    }
}
