//! Platform window chrome: on macOS the toolbar fills the title bar, with
//! the native traffic lights at its start; Linux retains the compositor's
//! decoration behavior. Windows has a client-drawn titlebar with native
//! viewport commands. ATELIER_NATIVE_TITLEBAR opts out everywhere.
use eframe::egui::{
    self, Align, CursorIcon, Layout, ResizeDirection, Sense, Vec2, ViewportCommand,
};

fn native_titlebar() -> bool {
    std::env::var_os("ATELIER_NATIVE_TITLEBAR").is_some()
}

pub fn custom_windows() -> bool {
    cfg!(target_os = "windows") && !native_titlebar()
}

/// The window content runs under a transparent macOS title bar, so the
/// toolbar is the title bar.
pub fn integrated_mac() -> bool {
    cfg!(target_os = "macos") && !native_titlebar()
}

/// A window of Atelier's, with the given icon. Every window has the same
/// app id, so the desktop shows them together.
pub fn window(icon: Option<std::sync::Arc<egui::IconData>>) -> egui::ViewportBuilder {
    let mut builder = egui::ViewportBuilder::default()
        .with_title("Atelier")
        .with_app_id("org.atelier.Viewer")
        .with_inner_size([1100.0, 800.0])
        // Keep the viewer chrome usable, including at high display scaling.
        .with_min_inner_size([800.0, 600.0])
        .with_drag_and_drop(true);
    if let Some(icon) = icon {
        builder = builder.with_icon(icon);
    }
    viewport(builder)
}

pub fn viewport(builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
    if custom_windows() {
        builder.with_decorations(false)
    } else if integrated_mac() {
        builder
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
    } else {
        builder
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ToolbarChrome {
    Native,
    Windows,
    Mac { traffic_light_width: f32 },
}

impl ToolbarChrome {
    /// The content can defer document actions when the title row is compact.
    pub fn show<R>(self, ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui, bool) -> R) -> R {
        let height = ui.spacing().interact_size.y;
        let left = |ui: &mut egui::Ui, compact| {
            if let Self::Mac {
                traffic_light_width,
            } = self
                && !ui.input(|i| i.viewport().fullscreen.unwrap_or(false))
            {
                let width = (traffic_light_width - ui.spacing().item_spacing.x).max(0.0);
                drag_area(ui, Vec2::new(width, height));
            }
            let result = contents(ui, compact);
            self.drag_remaining(ui);
            result
        };
        if matches!(self, Self::Windows) {
            // Allocate the non-wrapping buttons first so the toolbar never
            // competes with them for the right edge of the first row.
            let size = Vec2::new(ui.available_width(), height);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Min), |ui| {
                window_buttons(ui);
                drag_area(ui, Vec2::new(16.0, height));
                let size = ui.available_size_before_wrap();
                // Give the document controls the full width on compact windows.
                let compact = size.x < 300.0;
                let layout = Layout::left_to_right(Align::Center).with_main_wrap(true);
                ui.allocate_ui_with_layout(size, layout, |ui| left(ui, compact))
                    .inner
            })
            .inner
        } else {
            ui.horizontal_wrapped(|ui| left(ui, false)).inner
        }
    }

    pub fn drag_remaining(self, ui: &mut egui::Ui) {
        let width = ui.available_size_before_wrap().x;
        if !matches!(self, Self::Native) && width > 0.0 {
            drag_area(ui, Vec2::new(width, ui.spacing().interact_size.y));
        }
    }
}

fn window_buttons(ui: &mut egui::Ui) {
    if crate::icons::button(ui, crate::icons::Icon::Close, "Close window")
        .on_hover_text("Close window")
        .clicked()
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    if ui
        .add(
            if maximized {
                crate::icons::Icon::Restore
            } else {
                crate::icons::Icon::Max
            }
            .button(),
        )
        .on_hover_text("Maximize / restore")
        .clicked()
    {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    if crate::icons::button(ui, crate::icons::Icon::Minimize, "Minimize window")
        .on_hover_text("Minimize window")
        .clicked()
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// Space that moves the window when dragged and zooms it when double
/// clicked, as a title bar does.
fn drag_area(ui: &mut egui::Ui, size: Vec2) {
    let (_, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    if response.double_clicked() {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if response.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

pub fn resize_edges(ctx: &egui::Context) {
    if !custom_windows()
        || ctx.input(|i| {
            i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
        })
    {
        return;
    }
    let rect = ctx.viewport_rect();
    let t = 5.0;
    let corner = 10.0;
    let edges = [
        (
            ResizeDirection::NorthWest,
            rect.min,
            Vec2::splat(corner),
            CursorIcon::ResizeNwSe,
        ),
        (
            ResizeDirection::NorthEast,
            rect.right_top() - Vec2::new(corner, 0.0),
            Vec2::splat(corner),
            CursorIcon::ResizeNeSw,
        ),
        (
            ResizeDirection::SouthWest,
            rect.left_bottom() - Vec2::new(0.0, corner),
            Vec2::splat(corner),
            CursorIcon::ResizeNeSw,
        ),
        (
            ResizeDirection::SouthEast,
            rect.max - Vec2::splat(corner),
            Vec2::splat(corner),
            CursorIcon::ResizeNwSe,
        ),
        (
            ResizeDirection::North,
            rect.min + Vec2::new(corner, 0.0),
            Vec2::new((rect.width() - 2.0 * corner).max(0.0), t),
            CursorIcon::ResizeVertical,
        ),
        (
            ResizeDirection::South,
            rect.left_bottom() + Vec2::new(corner, -t),
            Vec2::new((rect.width() - 2.0 * corner).max(0.0), t),
            CursorIcon::ResizeVertical,
        ),
        (
            ResizeDirection::West,
            rect.min + Vec2::new(0.0, corner),
            Vec2::new(t, (rect.height() - 2.0 * corner).max(0.0)),
            CursorIcon::ResizeHorizontal,
        ),
        (
            ResizeDirection::East,
            rect.right_top() + Vec2::new(-t, corner),
            Vec2::new(t, (rect.height() - 2.0 * corner).max(0.0)),
            CursorIcon::ResizeHorizontal,
        ),
    ];
    for (index, (direction, position, size, cursor)) in edges.into_iter().enumerate() {
        egui::Area::new(egui::Id::unique(("window-edge", index)))
            .order(egui::Order::Foreground)
            .fixed_pos(position)
            .show(ctx, |ui| {
                let (_, response) = ui.allocate_exact_size(size, Sense::drag());
                if response.hovered() {
                    ui.ctx().set_cursor_icon(cursor);
                }
                if response.drag_started() {
                    ui.ctx()
                        .send_viewport_cmd(ViewportCommand::BeginResize(direction));
                }
            });
    }
}
