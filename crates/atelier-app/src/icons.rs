//! Embedded SVG controls follow the button text color.
use eframe::egui::{self, Vec2};

#[derive(Clone, Copy)]
pub enum Icon {
    Settings,
    Bookmark,
    Redo,
    Undo,
    Forms,
    Watermark,
    Redact,
    Protect,
    Print,
    Edit,
    Tools,
    Comments,
    Find,
    Left,
    Right,
    Minus,
    Plus,
    Minimize,
    Max,
    Restore,
    Close,
    Sidebar,
    SidebarRight,
    Open,
    Save,
    FitPage,
    Organize,
    Update,
    Info,
    Warning,
    Up,
    Down,
    StapleTopLeft,
    StapleBottomLeft,
    StapleTopRight,
    StapleBottomRight,
    StapleDualLeft,
}

impl Icon {
    pub fn image(self) -> egui::Image<'static> {
        let source = match self {
            Self::Print => egui::include_image!("../assets/icons/print.svg"),
            Self::Protect => egui::include_image!("../assets/icons/protect.svg"),
            Self::Redact => egui::include_image!("../assets/icons/redact.svg"),
            Self::Forms => egui::include_image!("../assets/icons/forms.svg"),
            Self::Watermark => egui::include_image!("../assets/icons/watermark.svg"),
            Self::Undo => egui::include_image!("../assets/icons/undo.svg"),
            Self::Redo => egui::include_image!("../assets/icons/redo.svg"),
            Self::Bookmark => egui::include_image!("../assets/icons/bookmark.svg"),
            Self::Find => egui::include_image!("../assets/icons/find.svg"),
            Self::Comments => egui::include_image!("../assets/icons/comments.svg"),
            Self::Settings => egui::include_image!("../assets/icons/settings.svg"),
            Self::Edit => egui::include_image!("../assets/icons/edit.svg"),
            Self::Tools => egui::include_image!("../assets/icons/tools.svg"),
            Self::Left => egui::include_image!("../assets/icons/left.svg"),
            Self::Right => egui::include_image!("../assets/icons/right.svg"),
            Self::Minus => egui::include_image!("../assets/icons/minus.svg"),
            Self::Plus => egui::include_image!("../assets/icons/plus.svg"),
            Self::Minimize => egui::include_image!("../assets/icons/minimize.svg"),
            Self::Max => egui::include_image!("../assets/icons/max.svg"),
            Self::Restore => egui::include_image!("../assets/icons/restore.svg"),
            Self::Close => egui::include_image!("../assets/icons/close.svg"),
            Self::Sidebar => egui::include_image!("../assets/icons/sidebar.svg"),
            Self::SidebarRight => egui::include_image!("../assets/icons/sidebar-right.svg"),
            Self::Open => egui::include_image!("../assets/icons/open.svg"),
            Self::Save => egui::include_image!("../assets/icons/save.svg"),
            Self::FitPage => egui::include_image!("../assets/icons/fit-page.svg"),
            Self::Organize => egui::include_image!("../assets/icons/organize.svg"),
            Self::Update => egui::include_image!("../assets/icons/update.svg"),
            Self::Info => egui::include_image!("../assets/icons/info.svg"),
            Self::Warning => egui::include_image!("../assets/icons/warning.svg"),
            Self::Up => egui::include_image!("../assets/icons/up.svg"),
            Self::Down => egui::include_image!("../assets/icons/down.svg"),
            Self::StapleTopLeft => egui::include_image!("../assets/icons/staple-top-left.svg"),
            Self::StapleBottomLeft => {
                egui::include_image!("../assets/icons/staple-bottom-left.svg")
            }
            Self::StapleTopRight => egui::include_image!("../assets/icons/staple-top-right.svg"),
            Self::StapleBottomRight => {
                egui::include_image!("../assets/icons/staple-bottom-right.svg")
            }
            Self::StapleDualLeft => egui::include_image!("../assets/icons/staple-dual-left.svg"),
        };
        let label = match self {
            Self::Settings => "Settings",
            Self::Bookmark => "Bookmark",
            Self::Redo => "Redo",
            Self::Undo => "Undo",
            Self::Forms => "Forms",
            Self::Watermark => "Watermark",
            Self::Redact => "Redact",
            Self::Protect => "Protect",
            Self::Print => "Print",
            Self::Edit => "Edit",
            Self::Tools => "Tools",
            Self::Comments => "Toggle comments pane",
            Self::Find => "Find",
            Self::Left => "Previous page",
            Self::Right => "Next page",
            Self::Minus => "Zoom out",
            Self::Plus => "Zoom in",
            Self::Minimize => "Minimize window",
            Self::Max => "Maximize window",
            Self::Restore => "Restore window",
            Self::Close => "Close",
            Self::Sidebar => "Page pictures and outline",
            Self::SidebarRight => "Inspector sidebar",
            Self::Open => "Open",
            Self::Save => "Save",
            Self::FitPage => "Fit page",
            Self::Organize => "Organize pages",
            Self::Update => "Update available",
            Self::Info => "Notice",
            Self::Warning => "Problem",
            Self::Up => "Previous",
            Self::Down => "Next",
            Self::StapleTopLeft => "Staple top-left",
            Self::StapleBottomLeft => "Staple bottom-left",
            Self::StapleTopRight => "Staple top-right",
            Self::StapleBottomRight => "Staple bottom-right",
            Self::StapleDualLeft => "Two staples on the left",
        };
        egui::Image::new(source)
            .alt_text(label)
            .fit_to_exact_size(Vec2::splat(16.0))
    }
    pub fn button(self) -> egui::Button<'static> {
        egui::Button::new(self.image())
            .image_tint_follows_text_color(true)
            .min_size(Vec2::new(30.0, 30.0))
    }
}
pub fn button(ui: &mut egui::Ui, icon: Icon, label: &str) -> egui::Response {
    let response = ui.add(icon.button());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    response.on_hover_text(label)
}
