use atelier_convert::{Watermark, WatermarkBounds, watermark_content_size, watermark_tile};
use atelier_form::{WatermarkPlacement, place_watermark};
use atelier_syntax::Document;
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use std::path::Path;

#[derive(Default)]
pub(super) struct WatermarkEditor {
    pub open: bool,
    text: String,
    font: String,
    fonts: Vec<String>,
    color: Color32,
    font_size: f32,
    opacity: f32,
    rotation: f32,
    bounds: [f32; 4],
    bold: bool,
    italic: bool,
    underline: bool,
    borders: [bool; 4],
    border_color: Color32,
    stroke: bool,
    stroke_width: f32,
    stroke_color: Color32,
    background: bool,
    background_color: Color32,
    repeat_horizontal: usize,
    repeat_vertical: usize,
    horizontal_step: f32,
    vertical_step: f32,
    include_page_number: bool,
    include_page_count: bool,
    include_timestamp: bool,
    pages: String,
}

impl WatermarkEditor {
    fn watermark(&self) -> Watermark {
        Watermark {
            text: Some(self.text.clone()),
            image: None,
            font: self.font.clone(),
            color: (u32::from(self.color.r()) << 16)
                | (u32::from(self.color.g()) << 8)
                | u32::from(self.color.b()),
            bounds: WatermarkBounds {
                x: f64::from(self.bounds[0]),
                y: f64::from(self.bounds[1]),
                width: f64::from(self.bounds[2]),
                height: f64::from(self.bounds[3]),
            },
            opacity: f64::from(self.opacity),
            rotation: f64::from(self.rotation),
            foreground: true,
            font_size: f64::from(self.font_size),
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            border_top: self.borders[0],
            border_bottom: self.borders[1],
            border_left: self.borders[2],
            border_right: self.borders[3],
            border_color: (u32::from(self.border_color.r()) << 16)
                | (u32::from(self.border_color.g()) << 8)
                | u32::from(self.border_color.b()),
            stroke: self.stroke,
            stroke_color: (u32::from(self.stroke_color.r()) << 16)
                | (u32::from(self.stroke_color.g()) << 8)
                | u32::from(self.stroke_color.b()),
            stroke_width: f64::from(self.stroke_width),
            background: self.background,
            background_color: (u32::from(self.background_color.r()) << 16)
                | (u32::from(self.background_color.g()) << 8)
                | u32::from(self.background_color.b()),
            repeat_horizontal: self.repeat_horizontal,
            repeat_vertical: self.repeat_vertical,
            horizontal_step: f64::from(self.horizontal_step),
            vertical_step: f64::from(self.vertical_step),
            tile_width: None,
            tile_height: None,
            include_page_number: self.include_page_number,
            include_page_count: self.include_page_count,
            include_timestamp: self.include_timestamp,
        }
    }

    fn installed_fonts() -> Vec<String> {
        let mut roots = vec![
            Path::new("C:\\Windows\\Fonts").to_path_buf(),
            Path::new("/usr/share/fonts").to_path_buf(),
            Path::new("/usr/local/share/fonts").to_path_buf(),
            Path::new("/System/Library/Fonts").to_path_buf(),
            Path::new("/Library/Fonts").to_path_buf(),
        ];
        if let Ok(windir) = std::env::var("WINDIR") {
            roots.push(Path::new(&windir).join("Fonts"));
        }
        let mut names = vec![
            "Arial".to_string(),
            "Times New Roman".to_string(),
            "Helvetica".to_string(),
            "DejaVu Sans".to_string(),
        ];
        fn visit(path: &Path, names: &mut Vec<String>, depth: u8) {
            if depth > 3 {
                return;
            }
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    visit(&path, names, depth + 1);
                } else if path.extension().is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().to_str(),
                        Some("ttf" | "otf" | "ttc")
                    )
                }) {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        let name = stem
                            .replace('_', " ")
                            .replace('-', " ")
                            .trim_end_matches(" Regular")
                            .trim_end_matches(" Bold")
                            .trim_end_matches(" Italic")
                            .to_string();
                        if !name.is_empty() {
                            names.push(name);
                        }
                    }
                }
            }
        }
        for root in roots {
            visit(&root, &mut names, 0);
        }
        names.sort_unstable_by_key(|name| name.to_ascii_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
    }

    fn metadata(&self, page: usize, page_count: usize) -> Option<String> {
        let mut values = Vec::new();
        if self.include_page_number {
            values.push(format!("Page {}", page + 1));
        }
        if self.include_page_count {
            values.push(format!("of {page_count}"));
        }
        if self.include_timestamp {
            values.push("Generated now".to_string());
        }
        (!values.is_empty()).then(|| values.join(" "))
    }

    fn selected_pages(&self, count: usize) -> Result<Vec<usize>, String> {
        if self.pages.trim().is_empty() {
            return Ok((0..count).collect());
        }
        let mut pages = Vec::new();
        for value in self.pages.split(',') {
            let value = value.trim();
            let mut range = value.split('-');
            let start = range
                .next()
                .and_then(|part| part.trim().parse::<usize>().ok())
                .ok_or_else(|| format!("Invalid page selection: {value}"))?;
            let end = range
                .next()
                .map(|part| part.trim().parse::<usize>())
                .transpose()
                .map_err(|_| format!("Invalid page selection: {value}"))?
                .unwrap_or(start);
            if range.next().is_some() || start == 0 || end < start || end > count {
                return Err(format!("Page range {value} is outside 1-{count}"));
            }
            for page in start..=end {
                if !pages.contains(&(page - 1)) {
                    pages.push(page - 1);
                }
            }
        }
        Ok(pages)
    }
}

fn fit_watermark_bounds(mark: &mut Watermark, page_width: f64, page_height: f64) {
    let mut single = mark.clone();
    single.repeat_horizontal = 1;
    single.repeat_vertical = 1;
    single.horizontal_step = 0.0;
    single.vertical_step = 0.0;
    let Ok((content_width, content_height)) = watermark_content_size(&single) else {
        return;
    };
    let required = [
        (content_width / page_width).clamp(0.0, 1.0),
        (content_height / page_height).clamp(0.0, 1.0),
    ];
    if mark.bounds.width < required[0] {
        mark.bounds.width = required[0];
        mark.bounds.x = mark.bounds.x.min(1.0 - required[0]);
    }
    if mark.bounds.height < required[1] {
        mark.bounds.height = required[1];
        mark.bounds.y = mark.bounds.y.min(1.0 - required[1]);
    }
}

impl super::Viewer {
    pub(super) fn start_watermark_editor(&mut self) {
        let Some(open) = &self.open else { return };
        if open.doc.is_encrypted() {
            self.error = Some("Unlock the PDF before adding a watermark.".into());
            return;
        }
        self.watermark_editor.open = true;
        if self.watermark_editor.text.is_empty() {
            self.watermark_editor.text = "DRAFT".into();
            self.watermark_editor.font = "Arial".into();
            self.watermark_editor.color = Color32::from_rgb(64, 64, 64);
            self.watermark_editor.font_size = 32.0;
            self.watermark_editor.stroke_color = Color32::from_rgb(64, 64, 64);
            self.watermark_editor.border_color = Color32::from_rgb(64, 64, 64);
            self.watermark_editor.background_color = Color32::WHITE;
            self.watermark_editor.opacity = 0.25;
            self.watermark_editor.bounds = [0.1, 0.2, 0.8, 0.6];
            self.watermark_editor.repeat_horizontal = 1;
            self.watermark_editor.repeat_vertical = 1;
            self.watermark_editor.stroke_width = 1.0;
        }
        if self.watermark_editor.fonts.is_empty() {
            self.watermark_editor.fonts = WatermarkEditor::installed_fonts();
        }
    }

    pub(super) fn watermark_overlay(&self, ui: &egui::Ui, origin: Pos2) {
        let Some(editor) = self.watermark_editor.open.then_some(&self.watermark_editor) else {
            return;
        };
        let page = self.current_page();
        let Some(open) = &self.open else { return };
        let Some(page_rect) = open.layout.page_rect(page) else {
            return;
        };
        let shift = self.centre_shift() as f32;
        let page_rect = Rect::from_min_size(
            origin + Vec2::new(page_rect.x as f32 + shift, page_rect.y as f32),
            Vec2::new(page_rect.w as f32, page_rect.h as f32),
        );
        let ppp = ui.ctx().pixels_per_point();
        let page_rect = Rect::from_min_size(
            Pos2::new(
                (page_rect.left() * ppp).round() / ppp,
                (page_rect.top() * ppp).round() / ppp,
            ),
            page_rect.size(),
        );
        let angle = editor.rotation.to_radians();
        let painter = ui.painter().with_clip_rect(page_rect);
        let page_count = open.doc.pages().map_or(page + 1, |pages| pages.len());
        let mut mark = editor.watermark();
        let (page_width_points, page_height_points) = open
            .layout
            .geom(page)
            .map(|geometry| geometry.size())
            .unwrap_or((612.0, 792.0));
        if let Some(metadata) = editor.metadata(page, page_count)
            && let Some(text) = &mark.text
        {
            mark.text = Some(format!("{text}\n{metadata}"));
        }
        fit_watermark_bounds(&mut mark, page_width_points, page_height_points);
        mark.tile_width = Some(mark.bounds.width * page_width_points);
        mark.tile_height = Some(mark.bounds.height * page_height_points);
        let repeat_horizontal = mark.repeat_horizontal;
        let repeat_vertical = mark.repeat_vertical;
        let horizontal_step = mark.horizontal_step;
        let vertical_step = mark.vertical_step;
        mark.repeat_horizontal = 1;
        mark.repeat_vertical = 1;
        mark.horizontal_step = 0.0;
        mark.vertical_step = 0.0;
        let r = Rect::from_min_size(
            page_rect.min
                + Vec2::new(
                    page_rect.width() * mark.bounds.x as f32,
                    page_rect.height() * mark.bounds.y as f32,
                ),
            Vec2::new(
                page_rect.width() * mark.bounds.width as f32,
                page_rect.height() * mark.bounds.height as f32,
            ),
        );
        let Ok(tile) = watermark_tile(&mark) else {
            return;
        };
        let Ok(tile) = Document::open(tile.bytes) else {
            return;
        };
        let Ok(pages) = tile.pages() else {
            return;
        };
        let Some(tile_page) = pages.first() else {
            return;
        };
        let tile_width = tile_page.media_box.width().max(1.0);
        let tile_height = tile_page.media_box.height().max(1.0);
        let render_scale = (r.width() * f32::from(ppp) / tile_width as f32)
            .max(r.height() * f32::from(ppp) / tile_height as f32)
            .clamp(1.0, 8.0) as f64;
        let Ok(rendered) = atelier_render::render_page(
            &tile,
            &tile_page,
            &atelier_render::RenderOptions {
                scale: render_scale,
                background: atelier_raster::Color::BLACK.with_alpha(0.0),
                ..Default::default()
            },
        ) else {
            return;
        };
        let pixmap = rendered.pixmap;
        let image = egui::ColorImage::from_rgba_premultiplied(
            [pixmap.width(), pixmap.height()],
            pixmap.data(),
        );
        let texture = ui.ctx().load_texture(
            "watermark-live-preview",
            image,
            egui::TextureOptions::LINEAR,
        );
        let alpha = (editor.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        let page_width = page_rect.width();
        let page_height = page_rect.height();
        for row in 0..repeat_vertical.max(1).min(32) {
            for column in 0..repeat_horizontal.max(1).min(32) {
                let offset = Vec2::new(
                    page_width
                        * (column as f32 * mark.bounds.width as f32
                            + column as f32 * horizontal_step as f32 / page_width_points as f32),
                    page_height
                        * (row as f32 * mark.bounds.height as f32
                            + row as f32 * vertical_step as f32 / page_height_points as f32),
                );
                let repeated = r.translate(offset);
                let center = repeated.center();
                let rotate = |point: Pos2| {
                    let delta = point - center;
                    let (sin, cos) = angle.sin_cos();
                    center + Vec2::new(delta.x * cos - delta.y * sin, delta.x * sin + delta.y * cos)
                };
                let mut mesh = egui::Mesh::with_texture(texture.id());
                mesh.vertices.extend([
                    egui::epaint::Vertex {
                        pos: rotate(repeated.left_top()),
                        uv: Pos2::new(0.0, 0.0),
                        color: Color32::from_white_alpha(alpha),
                    },
                    egui::epaint::Vertex {
                        pos: rotate(repeated.right_top()),
                        uv: Pos2::new(1.0, 0.0),
                        color: Color32::from_white_alpha(alpha),
                    },
                    egui::epaint::Vertex {
                        pos: rotate(repeated.right_bottom()),
                        uv: Pos2::new(1.0, 1.0),
                        color: Color32::from_white_alpha(alpha),
                    },
                    egui::epaint::Vertex {
                        pos: rotate(repeated.left_bottom()),
                        uv: Pos2::new(0.0, 1.0),
                        color: Color32::from_white_alpha(alpha),
                    },
                ]);
                mesh.indices.extend([0, 1, 2, 0, 2, 3]);
                painter.add(mesh);
            }
        }
    }

    pub(super) fn watermark_window(&mut self, ctx: &egui::Context) {
        if !self.watermark_editor.open {
            return;
        }
        let mut open = true;
        let mut apply = false;
        egui::Window::new("Watermark layout")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                let e = &mut self.watermark_editor;
                ui.label("Changes are previewed live on the current page.");
                ui.horizontal(|ui| {
                    ui.label("Text");
                    ui.text_edit_singleline(&mut e.text);
                });
                egui::ComboBox::from_label("Font")
                    .selected_text(&e.font)
                    .show_ui(ui, |ui| {
                        for font in &e.fonts {
                            ui.selectable_value(&mut e.font, font.clone(), font);
                        }
                    });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut e.bold, "Bold");
                    ui.checkbox(&mut e.italic, "Italic");
                    ui.checkbox(&mut e.underline, "Underline");
                });
                ui.horizontal(|ui| {
                    ui.label("Color");
                    ui.push_id("watermark-text-color", |ui| {
                        ui.color_edit_button_srgba(&mut e.color);
                    });
                    ui.add(
                        egui::DragValue::new(&mut e.font_size)
                            .range(6.0..=256.0)
                            .prefix("Font size "),
                    );
                    ui.label("Border");
                    ui.push_id("watermark-border-color", |ui| {
                        ui.color_edit_button_srgba(&mut e.border_color);
                    });
                    ui.label("Stroke");
                    ui.push_id("watermark-stroke-color", |ui| {
                        ui.color_edit_button_srgba(&mut e.stroke_color);
                    });
                });
                ui.add(egui::Slider::new(&mut e.opacity, 0.0..=1.0).text("Opacity"));
                ui.add(egui::Slider::new(&mut e.rotation, -180.0..=180.0).text("Rotation"));
                ui.separator();
                ui.label("Layout (normalized page coordinates)");
                egui::ComboBox::from_label("Initial location")
                    .selected_text("Custom")
                    .show_ui(ui, |ui| {
                        for (label, bounds) in [
                            ("Top left", [0.05, 0.05, 0.35, 0.12]),
                            ("Top center", [0.325, 0.05, 0.35, 0.12]),
                            ("Top right", [0.6, 0.05, 0.35, 0.12]),
                            ("Left center", [0.05, 0.44, 0.35, 0.12]),
                            ("Center", [0.25, 0.44, 0.5, 0.12]),
                            ("Right center", [0.6, 0.44, 0.35, 0.12]),
                            ("Bottom left", [0.05, 0.83, 0.35, 0.12]),
                            ("Bottom center", [0.325, 0.83, 0.35, 0.12]),
                            ("Bottom right", [0.6, 0.83, 0.35, 0.12]),
                        ] {
                            if ui.button(label).clicked() {
                                e.bounds = bounds;
                                ui.close();
                            }
                        }
                    });
                for (value, label) in e.bounds.iter_mut().zip(["Left", "Top", "Width", "Height"]) {
                    ui.add(egui::Slider::new(value, 0.0..=1.0).text(label));
                }
                ui.horizontal(|ui| {
                    ui.label("Borders");
                    for (value, label) in
                        e.borders.iter_mut().zip(["Top", "Bottom", "Left", "Right"])
                    {
                        ui.checkbox(value, label);
                    }
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut e.stroke, "Background stroke");
                    ui.add(
                        egui::DragValue::new(&mut e.stroke_width)
                            .range(0.1..=20.0)
                            .prefix(" width "),
                    );
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut e.background, "Background");
                    ui.push_id("watermark-background-color", |ui| {
                        ui.color_edit_button_srgba(&mut e.background_color);
                    });
                });
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut e.repeat_horizontal)
                            .range(1..=32)
                            .prefix("H repeat "),
                    );
                    ui.add(
                        egui::DragValue::new(&mut e.horizontal_step)
                            .range(0.0..=500.0)
                            .prefix(" step "),
                    );
                });
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut e.repeat_vertical)
                            .range(1..=32)
                            .prefix("V repeat "),
                    );
                    ui.add(
                        egui::DragValue::new(&mut e.vertical_step)
                            .range(0.0..=500.0)
                            .prefix(" step "),
                    );
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut e.include_page_number, "Page number");
                    ui.checkbox(&mut e.include_page_count, "Page count");
                    ui.checkbox(&mut e.include_timestamp, "Timestamp");
                });
                ui.horizontal(|ui| {
                    ui.label("Pages (blank = all, e.g. 1,3-5)");
                    ui.text_edit_singleline(&mut e.pages);
                });
                if ui.button("Apply watermark").clicked() {
                    apply = true;
                }
            });
        if apply {
            if let Err(error) = self.apply_watermark() {
                self.error = Some(error);
            } else {
                self.notice = Some("Watermark applied.".into());
                open = false;
            }
        }
        self.watermark_editor.open = open;
    }

    fn apply_watermark(&mut self) -> Result<(), String> {
        let Some(open) = &self.open else {
            return Err("No PDF is open.".into());
        };
        let count = open.doc.pages().map_err(|e| e.to_string())?.len();
        let pages = self.watermark_editor.selected_pages(count)?;
        let base_mark = self.watermark_editor.watermark();
        let mut update = open.doc.update();
        for &page in &pages {
            let mut mark = base_mark.clone();
            if let Some(metadata) = self.watermark_editor.metadata(page, count) {
                if let Some(text) = &mark.text {
                    mark.text = Some(format!("{text}\n{metadata}"));
                }
            }
            let repeat_horizontal = mark.repeat_horizontal;
            let repeat_vertical = mark.repeat_vertical;
            let horizontal_step = mark.horizontal_step;
            let vertical_step = mark.vertical_step;
            if let Some(document_page) = open.doc.pages().map_err(|e| e.to_string())?.get(page) {
                let (page_width, page_height) = if document_page.rotate % 180 == 90 {
                    (
                        document_page.crop_box.height(),
                        document_page.crop_box.width(),
                    )
                } else {
                    (
                        document_page.crop_box.width(),
                        document_page.crop_box.height(),
                    )
                };
                fit_watermark_bounds(&mut mark, page_width, page_height);
                mark.tile_width = Some(mark.bounds.width * page_width);
                mark.tile_height = Some(mark.bounds.height * page_height);
            }
            mark.repeat_horizontal = 1;
            mark.repeat_vertical = 1;
            mark.horizontal_step = 0.0;
            mark.vertical_step = 0.0;
            let tile = watermark_tile(&mark)?;
            let tile = Document::open(tile.bytes).map_err(|e| e.to_string())?;
            let b = mark.bounds;
            place_watermark(
                &mut update,
                &tile,
                &[page],
                &WatermarkPlacement {
                    bounds: [b.x, b.y, b.width, b.height],
                    opacity: mark.opacity,
                    rotation: mark.rotation,
                    foreground: mark.foreground,
                    repeat_horizontal,
                    repeat_vertical,
                    horizontal_step,
                    vertical_step,
                },
            )
            .map_err(|e| e.to_string())?;
        }
        self.open_bytes(
            update.to_bytes().map_err(|e| e.to_string())?,
            "Watermarked.pdf".into(),
            None,
        );
        Ok(())
    }
}
