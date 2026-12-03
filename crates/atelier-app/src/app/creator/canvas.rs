//! Project editing against a live, paginated preview of the PDF flow.

use std::collections::HashMap;
use std::sync::Arc;

use atelier_raster::Point;
use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Stroke, Vec2};

use super::blocks::{Alignment, Block, Content, MAX_BLOCKS};
use super::flow::{self, Paint, Piece, PreviewPage};
use super::surface_text::{Caret, SurfaceText};
use super::table_surface::{PageViewport, TableSurface};
use super::{Creator, Guides, Viewer};
use crate::app::ZoomMode;

const HANDLE_OFFSET: f32 = 7.0;
const MOVE_GRIP: i8 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inspector {
    Layout,
    Block,
}

pub(in crate::app) struct Canvas {
    pub(super) draft: Creator,
    original: Creator,
    id: Id,
    pages: Vec<PreviewPage>,
    preview_size: (f64, f64),
    preview_guides: Guides,
    selected: Option<usize>,
    drag: Option<Drag>,
    text: Option<SurfaceText>,
    table: TableSurface,
    text_drag: bool,
    focus_text: bool,
    inspector: Option<Inspector>,
    show_guides: bool,
    pub(in crate::app) zoom: f32,
    zoom_mode: ZoomMode,
    snap: bool,
    error: Option<String>,
    insert_at: Option<usize>,
    // Raster textures survive layout changes and block reordering.
    images: HashMap<usize, (Arc<[u8]>, egui::TextureHandle)>,
}

struct Drag {
    block: usize,
    blocks: Vec<Block>,
    pieces: Vec<Vec<Piece>>,
    piece: Piece,
    start: Pos2,
    resize: i8,
    latest: Option<(usize, u8, Alignment)>,
}

impl Canvas {
    fn new(draft: Creator) -> Result<Self, String> {
        let source = draft
            .edit_source
            .as_ref()
            .ok_or("Save the project before editing on the page.")?;
        let pages = flow::preview(&draft, source)?;
        Ok(Self {
            original: draft.clone(),
            id: Id::unique(("project-editor", Arc::as_ptr(source) as usize)),
            preview_size: draft.size(),
            preview_guides: draft.guides.clone(),
            draft,
            pages,
            selected: None,
            drag: None,
            text: None,
            table: Default::default(),
            text_drag: false,
            focus_text: false,
            inspector: None,
            show_guides: false,
            zoom: 1.0,
            zoom_mode: ZoomMode::FitWidth,
            snap: true,
            insert_at: None,
            error: None,
            images: HashMap::new(),
        })
    }

    pub(in crate::app) fn dirty(&self) -> bool {
        self.draft.blocks != self.original.blocks
            || self.draft.guides != self.original.guides
            || self.draft.paper != self.original.paper
            || self.draft.landscape != self.original.landscape
            || self.draft.font != self.original.font
    }

    fn refresh(&mut self) {
        self.images.retain(|key, _| self.draft.blocks.iter().any(|block| {
            matches!(&block.content, Content::Image(image, _) if image.rgba.as_ptr() as usize == *key)
        }));
        let source = self.draft.edit_source.as_ref().unwrap();
        match flow::preview(&self.draft, source) {
            Ok(pages) => {
                self.pages = pages;
                self.preview_size = self.draft.size();
                self.preview_guides = self.draft.guides.clone();
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn select(&mut self, block: usize) {
        if self.selected != Some(block) {
            self.table.clear(&self.draft.blocks);
            self.text = None;
        }
        self.selected = Some(block);
    }

    fn place_text(&mut self, block: usize, caret: Caret, extend: bool) {
        self.select(block);
        self.text
            .get_or_insert_with(Default::default)
            .place(caret, extend);
        self.focus_text = true;
    }

    fn insert_block(&mut self, at: usize, block: Block) {
        let replace_blank = self.selected.is_some_and(|selected| {
            selected + 1 == at
                && matches!(&self.draft.blocks[selected].content, Content::Text(text, _) if text.is_empty())
        });
        self.table.clear(&self.draft.blocks);
        let mut index = at.min(self.draft.blocks.len());
        if replace_blank {
            index = self.selected.unwrap();
            self.draft.blocks[index] = block;
        } else if self.draft.blocks.len() < MAX_BLOCKS {
            self.table
                .remap_history(|old| Some(old + usize::from(old >= index)));
            self.draft.blocks.insert(index, block);
        } else {
            return;
        }
        self.text = None;
        self.selected = None;
        self.select(index);
        if matches!(self.draft.blocks[index].content, Content::Text(..)) {
            self.place_text(index, Caret::default(), false);
        } else if let Content::Table(table, _) = &self.draft.blocks[index].content {
            self.inspector = self.inspector.filter(|panel| *panel != Inspector::Block);
            self.table.start(index, table);
        } else {
            self.inspector = Some(Inspector::Block);
        }
        self.refresh();
    }

    fn place_at_end(&mut self) {
        let last = self.draft.blocks.len() - 1;
        if let Content::Text(text, _) = &self.draft.blocks[last].content {
            self.place_text(
                last,
                Caret {
                    byte: text.len(),
                    upstream: true,
                },
                false,
            );
        } else {
            self.insert_block(last + 1, Block::text(String::new()));
        }
    }

    fn texture(&mut self, ctx: &egui::Context, block: usize) -> Option<egui::TextureId> {
        let Content::Image(image, _) = &self.draft.blocks.get(block)?.content else {
            return None;
        };
        let key = image.rgba.as_ptr() as usize;
        let slot = self.images.entry(key).or_insert_with(|| {
            let color =
                egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.rgba);
            (
                image.rgba.clone(),
                ctx.load_texture("project image", color, egui::TextureOptions::LINEAR),
            )
        });
        Some(slot.1.id())
    }

    fn width(&self, column: f64, pts: f64, zoom: f32) -> u8 {
        let snapped = if self.snap {
            [column / 2.0, column]
                .into_iter()
                .find(|guide| ((pts - guide) * f64::from(zoom)).abs() <= 8.0)
                .unwrap_or(pts)
        } else {
            pts
        };
        ((snapped / column * 100.0).round().clamp(20.0, 100.0)) as u8
    }

    fn alignment(&self, width: f64, left: f64, column: f64, desired: f64) -> Alignment {
        let slack = (column - width).max(0.0);
        if slack < 0.1 {
            return Alignment::Left;
        }
        let fraction = (desired - left) / slack;
        if fraction < 0.25 {
            Alignment::Left
        } else if fraction > 0.75 {
            Alignment::Right
        } else {
            Alignment::Center
        }
    }

    fn drag_to(&mut self, pointer: Pos2, zoom: f32, page_origin: Pos2, page_step: f32) {
        let Some(drag) = self.drag.as_ref() else {
            return;
        };
        let (paper_width, paper_height) = self.draft.size();
        let Some((column, _)) = self.draft.guides.available(paper_width, paper_height) else {
            return;
        };
        let base = &drag.blocks[drag.block];
        let delta = (pointer - drag.start) / zoom;
        let mut width = base.width;
        let mut align = base.alignment;
        let mut insertion = drag.block;
        if drag.resize != 0 {
            let direction = f64::from(drag.resize);
            let scale = if base.alignment == Alignment::Center {
                direction * 2.0
            } else {
                direction
            };
            width = self.width(column, drag.piece.width + f64::from(delta.x) * scale, zoom);
        } else {
            let columns = self.draft.guides.columns;
            let page = (((pointer.y - page_origin.y) / page_step).floor().max(0.0) as usize)
                .min(drag.pieces.len().saturating_sub(1));
            let page_y = paper_height
                - f64::from((pointer.y - page_origin.y - page as f32 * page_step) / zoom);
            let x = f64::from((pointer.x - page_origin.x) / zoom);
            let column_stride = column + self.draft.guides.gutter;
            let dest_column = (((x - self.draft.guides.margins[3]) / column_stride)
                .floor()
                .max(0.0) as usize)
                .min(columns - 1);
            let vertical = delta.y.abs() > 4.0;
            if vertical {
                let before = drag
                    .pieces
                    .iter()
                    .enumerate()
                    .flat_map(|(n, p)| p.iter().map(move |piece| (n, piece)))
                    .find(|(n, p)| {
                        p.block != drag.block
                            && (*n > page
                                || (*n == page
                                    && (p.column > dest_column
                                        || (p.column == dest_column
                                            && page_y > (p.top + p.bottom) / 2.0))))
                    });
                let gap = before.map_or(drag.blocks.len(), |(_, p)| p.block);
                insertion = gap - usize::from(gap > drag.block);
            }
            if delta.x.abs() > 3.0 {
                let left = self.draft.guides.margins[3] + drag.piece.column as f64 * column_stride;
                let wants = drag.piece.x + f64::from(delta.x);
                align = self.alignment(drag.piece.width, left, column, wants);
            }
        }
        let target = (insertion, width, align);
        if drag.latest == Some(target) {
            return;
        }
        let drag = self.drag.as_mut().unwrap();
        drag.latest = Some(target);
        self.draft.blocks.clone_from(&drag.blocks);
        let mut block = self.draft.blocks.remove(drag.block);
        block.width = width;
        block.alignment = align;
        self.draft.blocks.insert(insertion, block);
        self.selected = Some(insertion);
        self.refresh();
    }

    fn end_drag(&mut self, canceled: bool) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if canceled || self.error.is_some() {
            self.draft.blocks = drag.blocks;
            self.selected = Some(drag.block);
            self.refresh();
        } else if let Some((to, _, _)) = drag.latest {
            let from = drag.block;
            self.table.remap_history(|block| {
                Some(if block == from {
                    to
                } else if from <= block && block <= to {
                    block - 1
                } else if to <= block && block <= from {
                    block + 1
                } else {
                    block
                })
            });
        }
    }

    fn page_rect(piece: &Piece, to_screen: impl Fn(f64, f64) -> Pos2) -> Rect {
        Rect::from_two_pos(
            to_screen(piece.x, piece.top),
            to_screen(piece.x + piece.width, piece.bottom),
        )
    }

    fn side_handles(rect: Rect) -> [Pos2; 2] {
        [
            rect.left_center() - egui::vec2(HANDLE_OFFSET, 0.0),
            rect.right_center() + egui::vec2(HANDLE_OFFSET, 0.0),
        ]
    }

    fn block_controls(&self, piece: &Piece, rect: Rect) -> [(i8, Pos2); 3] {
        if matches!(self.draft.blocks[piece.block].content, Content::Table(..)) {
            return [
                (-1, rect.left_bottom() + egui::vec2(0.0, 8.0)),
                (1, rect.right_center() + egui::vec2(HANDLE_OFFSET, 0.0)),
                (MOVE_GRIP, rect.right_bottom() + egui::vec2(8.0, 5.0)),
            ];
        }
        let [left, right] = Self::side_handles(rect);
        [
            (-1, left),
            (1, right),
            (MOVE_GRIP, rect.left_top() + egui::vec2(-9.0, -5.0)),
        ]
    }

    fn show_handles(&self) -> bool {
        self.selected.is_some_and(|block| {
            !matches!(&self.draft.blocks[block].content, Content::Text(text, _) if text.is_empty())
                || self.inspector == Some(Inspector::Block)
        })
    }

    fn paint_page(
        &mut self,
        ui: &egui::Ui,
        page: usize,
        rect: Rect,
        zoom: f32,
        caret: Option<usize>,
        focused: bool,
    ) {
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let to_screen =
            |x: f64, y: f64| rect.left_bottom() + Vec2::new(x as f32 * zoom, -y as f32 * zoom);
        painter.rect_filled(rect, 0.0, Color32::WHITE);
        let crop = atelier_syntax::Rect {
            x0: 0.0,
            y0: 0.0,
            x1: self.preview_size.0,
            y1: self.preview_size.1,
        };
        if self.show_guides {
            self.preview_guides
                .paint(&painter, crop, |p: Point| to_screen(p.x, p.y));
        }
        if (self.show_guides || self.drag.is_some())
            && self.snap
            && let Some((width, _)) = self.preview_guides.available(crop.width(), crop.height())
        {
            let [top, _, bottom, left] = self.preview_guides.margins;
            for column in 0..self.preview_guides.columns {
                let x = left + column as f64 * (width + self.preview_guides.gutter) + width / 2.0;
                painter.line_segment(
                    [to_screen(x, bottom), to_screen(x, crop.y1 - top)],
                    Stroke::new(0.6, Color32::from_rgba_unmultiplied(44, 117, 214, 105)),
                );
            }
        }
        if focused && let Some(text) = &self.text {
            for (row, line) in self.pages[page]
                .text
                .iter()
                .enumerate()
                .filter(|(_, line)| Some(line.block) == self.selected)
            {
                text.paint_line(&painter, line, caret == Some(row), to_screen);
            }
        }
        // Clone only the visible page's small paint list to allow lazy image upload.
        let ops = self.pages[page].paint.clone();
        for op in ops {
            match op {
                Paint::Text {
                    text,
                    x,
                    y,
                    size,
                    color,
                    body_line,
                } => {
                    let family = if self.draft.font == super::Typeface::Courier {
                        egui::FontFamily::Monospace
                    } else {
                        egui::FontFamily::Proportional
                    };
                    let font = egui::FontId::new((size as f32 * zoom).max(1.0), family);
                    let color = Color32::from_rgb(color[0], color[1], color[2]);
                    if let Some(line) = body_line {
                        let line = &self.pages[page].text[line];
                        let galley = ui.fonts_mut(|fonts| {
                            let mut job = egui::text::LayoutJob::default();
                            let format = egui::TextFormat::simple(font.clone(), color);
                            let mut end = 0.0;
                            let mut position = |ch, offset| {
                                let mut buffer = [0; 4];
                                let part = if ch == '\t' {
                                    "    "
                                } else {
                                    char::encode_utf8(ch, &mut buffer)
                                };
                                job.append(part, offset - end, format.clone());
                                end = offset
                                    + if ch == '\t' {
                                        fonts.glyph_width(&font, ' ') * 4.0
                                    } else {
                                        fonts.glyph_width(&font, ch)
                                    };
                            };
                            for (ch, &(_, stop)) in text.chars().zip(&line.stops) {
                                position(ch, (stop - x) as f32 * zoom);
                            }
                            fonts.layout_job(job)
                        });
                        if let Some(row) = galley.rows.first()
                            && let Some(glyph) = row.glyphs.first()
                        {
                            painter.galley(
                                to_screen(x, y) - egui::vec2(0.0, row.pos.y + glyph.pos.y),
                                galley,
                                color,
                            );
                        }
                    } else {
                        painter.text(to_screen(x, y), Align2::LEFT_BOTTOM, text, font, color);
                    }
                }
                Paint::Rect {
                    x,
                    y,
                    w,
                    h,
                    color,
                    fill,
                } => {
                    let r = Rect::from_two_pos(to_screen(x, y), to_screen(x + w, y + h));
                    let color = Color32::from_rgb(color[0], color[1], color[2]);
                    if fill {
                        painter.rect_filled(r, 0.0, color);
                    } else {
                        painter.rect_stroke(
                            r,
                            0.0,
                            Stroke::new(0.7, color),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
                Paint::Line { from, to, color } => {
                    painter.line_segment(
                        [to_screen(from.0, from.1), to_screen(to.0, to.1)],
                        Stroke::new(0.8, Color32::from_rgb(color[0], color[1], color[2])),
                    );
                }
                Paint::Image { block, x, y, w, h } => {
                    if let Some(id) = self.texture(ui.ctx(), block) {
                        painter.image(
                            id,
                            Rect::from_two_pos(to_screen(x, y), to_screen(x + w, y + h)),
                            Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                }
            }
        }
        for piece in self.pages[page]
            .pieces
            .iter()
            .filter(|p| Some(p.block) == self.selected && self.show_handles())
        {
            let r = Self::page_rect(piece, to_screen);
            let accent = Color32::from_rgb(35, 104, 210);
            // A text insertion caret replaces the block outline while typing.
            if self.text.is_none() || self.drag.is_some() {
                painter.rect_stroke(r, 0.0, Stroke::new(1.25, accent), egui::StrokeKind::Inside);
            }
            for (kind, p) in self.block_controls(piece, r) {
                let grip = kind == MOVE_GRIP;
                let size = if grip { 10.0 } else { 7.0 };
                painter.rect(
                    Rect::from_center_size(p, Vec2::splat(size)),
                    2.0,
                    Color32::WHITE,
                    Stroke::new(1.1, accent),
                    egui::StrokeKind::Inside,
                );
                if grip {
                    for offset in [-2.0, 0.0, 2.0] {
                        painter.circle_filled(p + egui::vec2(0.0, offset), 0.65, accent);
                    }
                }
            }
        }
    }

    fn pages_ui(&mut self, ui: &mut egui::Ui) {
        let (width, height) = self.preview_size;
        let fit_width = (ui.available_width() - 24.0) / width as f32;
        let zoom = match self.zoom_mode {
            ZoomMode::FitWidth => fit_width,
            ZoomMode::FitPage => fit_width.min((ui.available_height() - 24.0) / height as f32),
            ZoomMode::Custom => self.zoom,
        }
        .clamp(0.05, 8.0);
        self.zoom = zoom;
        let size = Vec2::new(width as f32, height as f32) * zoom;
        let page_step = size.y + 14.0;
        egui::ScrollArea::both()
            .id_salt("project-page-scroll")
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                let (area, response) = ui.allocate_exact_size(
                    Vec2::new(
                        ui.available_width().max(size.x + 24.0),
                        page_step * self.pages.len() as f32 + 14.0,
                    ),
                    Sense::click_and_drag(),
                );
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Document editor")
                });
                let first = egui::pos2(area.center().x - size.x / 2.0, area.top() + 8.0);
                let screen_rect = |page| {
                    Rect::from_min_size(first + Vec2::new(0.0, page_step * page as f32), size)
                };
                let page_at = |pos: Pos2| ((pos.y - first.y) / page_step).floor().max(0.0) as usize;
                let hit = |pos: Pos2, canvas: &Self, selected| {
                    let page = page_at(pos);
                    let rect = screen_rect(page);
                    let project = |x: f64, y: f64| {
                        rect.left_bottom() + Vec2::new(x as f32 * zoom, -y as f32 * zoom)
                    };
                    let pieces = &canvas.pages.get(page)?.pieces;
                    for piece in pieces.iter().filter(|p| Some(p.block) == selected) {
                        let r = Self::page_rect(piece, project);
                        for (side, center) in canvas.block_controls(piece, r) {
                            let tolerance = if side == MOVE_GRIP { 6.0 } else { 6.5 };
                            if center.distance(pos) <= tolerance {
                                return Some((page, piece.clone(), side));
                            }
                        }
                    }
                    pieces
                        .iter()
                        .rev()
                        .find(|p| Self::page_rect(p, project).contains(pos))
                        .cloned()
                        .map(|p| (page, p, 0))
                };
                let handles = |canvas: &Self| canvas.selected.filter(|_| canvas.show_handles());
                let user_pos = |page, pos: Pos2| {
                    let p = (pos - screen_rect(page).left_bottom()) / zoom;
                    (f64::from(p.x), f64::from(-p.y))
                };
                let at_text = |pos, piece: &Piece, page, pages: &[PreviewPage]| {
                    let (x, y) = user_pos(page, pos);
                    pages[page]
                        .text
                        .iter()
                        .filter(|line| line.block == piece.block && line.column == piece.column)
                        .min_by(|a, b| {
                            let distance = |line: &flow::TextLine| {
                                (line.top - y).abs() + (line.bottom - y).abs()
                            };
                            distance(a).total_cmp(&distance(b))
                        })
                        .map(|line| SurfaceText::at(line, x))
                };
                if response.drag_started_by(egui::PointerButton::Primary)
                    && let Some(start) = ui.input(|i| i.pointer.press_origin())
                    && let Some((page, piece, resize)) = hit(start, self, handles(self))
                {
                    if resize == 0
                        && let Some(caret) = at_text(start, &piece, page, &self.pages)
                    {
                        self.place_text(piece.block, caret, ui.input(|i| i.modifiers.shift));
                        self.text_drag = true;
                    } else if resize != 0
                        || !matches!(self.draft.blocks[piece.block].content, Content::Table(..))
                    {
                        self.select(piece.block);
                        self.table.clear(&self.draft.blocks);
                        self.text = None;
                        self.drag = Some(Drag {
                            block: piece.block,
                            piece,
                            start,
                            resize: if resize == MOVE_GRIP { 0 } else { resize },
                            latest: None,
                            pieces: self.pages.iter().map(|page| page.pieces.clone()).collect(),
                            blocks: self.draft.blocks.clone(),
                        });
                    }
                }
                if self.text_drag {
                    if let (Some(block), Some(pos)) =
                        (self.selected, ui.input(|i| i.pointer.interact_pos()))
                    {
                        let page = page_at(pos).min(self.pages.len() - 1);
                        let nearest = self.pages[page]
                            .pieces
                            .iter()
                            .filter(|p| p.block == block)
                            .min_by(|a, b| {
                                let distance = |p| {
                                    Self::page_rect(p, |x, y| {
                                        screen_rect(page).left_bottom()
                                            + egui::vec2(x as f32 * zoom, -y as f32 * zoom)
                                    })
                                    .distance_to_pos(pos)
                                };
                                distance(a).total_cmp(&distance(b))
                            });
                        if let Some(caret) =
                            nearest.and_then(|piece| at_text(pos, piece, page, &self.pages))
                        {
                            self.text.as_mut().unwrap().place(caret, true);
                        }
                    }
                    self.text_drag = ui.input(|i| i.pointer.primary_down());
                } else if self.drag.is_some() {
                    let canceled = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if !canceled && let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        self.drag_to(pos, zoom, first, page_step);
                    }
                    if canceled
                        || response.drag_stopped_by(egui::PointerButton::Primary)
                        || !ui.input(|i| i.pointer.primary_down())
                    {
                        self.end_drag(canceled);
                    }
                } else if response.clicked_by(egui::PointerButton::Primary)
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    if let Some((page, piece, side)) = hit(pos, self, handles(self)) {
                        self.select(piece.block);
                        if side == 0
                            && let Some(caret) = at_text(pos, &piece, page, &self.pages)
                        {
                            self.place_text(piece.block, caret, ui.input(|i| i.modifiers.shift));
                            if response.double_clicked()
                                && let Content::Text(text, _) =
                                    &self.draft.blocks[piece.block].content
                            {
                                self.text.as_mut().unwrap().select_word(text);
                            }
                        } else if response.double_clicked()
                            && !matches!(self.draft.blocks[piece.block].content, Content::Table(..))
                        {
                            self.inspector = Some(Inspector::Block);
                        }
                    } else if self.pages.get(page_at(pos)).is_some()
                        && screen_rect(page_at(pos)).contains(pos)
                    {
                        self.place_at_end();
                    } else {
                        self.selected = None;
                        self.text = None;
                        self.table.clear(&self.draft.blocks);
                    }
                }
                if let Some(pos) = response.hover_pos()
                    && let Some((_, piece, side)) = hit(pos, self, handles(self))
                {
                    let cursor = match side {
                        -1 | 1 => egui::CursorIcon::ResizeHorizontal,
                        0 if matches!(
                            self.draft.blocks[piece.block].content,
                            Content::Text(..)
                        ) =>
                        {
                            egui::CursorIcon::Text
                        }
                        _ => egui::CursorIcon::Grab,
                    };
                    ui.ctx().set_cursor_icon(cursor);
                    if cursor == egui::CursorIcon::Text {
                        ui.output_mut(|o| o.mutable_text_under_cursor = true);
                    }
                }

                if std::mem::take(&mut self.focus_text) {
                    response.request_focus();
                }
                let focused = response.has_focus();
                let mut reveal = false;
                if focused
                    && let (Some(editor), Some(block)) = (&mut self.text, self.selected)
                    && let Content::Text(text, _) = &mut self.draft.blocks[block].content
                {
                    let (changed, moved) = editor.input(ui, response.id, text, &self.pages, block);
                    reveal = moved;
                    if changed {
                        self.refresh();
                        ui.expand_to_include_rect(Rect::from_min_size(
                            area.min,
                            egui::vec2(area.width(), page_step * self.pages.len() as f32 + 14.0),
                        ));
                    }
                }

                let clip = viewport
                    .translate(area.min.to_vec2())
                    .intersect(ui.clip_rect());
                let caret = focused
                    .then(|| self.text.as_ref()?.caret_line(&self.pages, self.selected?))
                    .flatten();
                for page in 0..self.pages.len() {
                    let rect = screen_rect(page);
                    let row = caret
                        .filter(|cursor| cursor.0 == page)
                        .map(|cursor| cursor.1);
                    if rect.intersects(clip) {
                        self.paint_page(ui, page, rect, zoom, row, focused);
                    }
                    if let Some(row) = row {
                        let line = &self.pages[page].text[row];
                        let x = line.x_at(self.text.as_ref().unwrap().caret.byte);
                        let top = rect.left_bottom()
                            + egui::vec2(x as f32 * zoom, -line.top as f32 * zoom);
                        let cursor_rect = Rect::from_min_size(
                            top,
                            egui::vec2(2.0, (line.top - line.bottom) as f32 * zoom),
                        );
                        if reveal && !clip.contains_rect(cursor_rect) {
                            ui.scroll_to_rect(cursor_rect.expand(12.0), None);
                        }
                        if clip.intersects(cursor_rect) {
                            ui.output_mut(|o| {
                                o.ime = Some(egui::output::IMEOutput {
                                    purpose: egui::IMEPurpose::Normal,
                                    rect: rect.intersect(clip),
                                    cursor_rect,
                                    should_interrupt_composition: false,
                                })
                            });
                        }
                    }
                }

                if !self.pages.iter().all(|page| page.tables.is_empty()) {
                    let (table, changed) = self.table.show(
                        ui,
                        &mut self.draft.blocks,
                        self.selected,
                        PageViewport {
                            pages: &self.pages,
                            clip,
                            zoom,
                            screen_rect: &screen_rect,
                        },
                    );
                    if let Some(block) = table {
                        if self.selected != Some(block) {
                            self.inspector =
                                self.inspector.filter(|panel| *panel != Inspector::Block);
                        }
                        self.selected = Some(block);
                        self.text = None;
                        self.focus_text = false;
                        ui.ctx().request_repaint();
                    }
                    if changed {
                        self.refresh();
                        ui.ctx().request_repaint();
                    }
                }

                if response.secondary_clicked() {
                    self.insert_at = response
                        .interact_pointer_pos()
                        .and_then(|pos| hit(pos, self, handles(self)))
                        .map(|(_, piece, _)| piece.block + 1);
                }
                response.context_menu(|ui| {
                    let at = self.insert_at.unwrap_or_else(|| {
                        self.selected.map_or(self.draft.blocks.len(), |i| i + 1)
                    });
                    ui.add_enabled_ui(self.draft.blocks.len() < MAX_BLOCKS, |ui| {
                        if let Some(choice) = Creator::insert_menu(ui) {
                            self.finish_insert(at, choice);
                        }
                    });
                });
            });
    }

    fn finish_insert(&mut self, at: usize, choice: Result<Option<Block>, String>) {
        match choice {
            Ok(Some(block)) => self.insert_block(at, block),
            Ok(None) => (),
            Err(error) => self.error = Some(error),
        }
    }
}

impl Viewer {
    pub(in crate::app) fn project_canvas_active(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.canvas.is_some())
    }

    pub(in crate::app) fn new_pdf_editor(&mut self) {
        let project = Creator::default();
        match project.build() {
            Ok(bytes) => {
                self.open_created_pdf(bytes);
                self.zoom_mode = ZoomMode::FitWidth;
                self.start_pdf_canvas();
                if let Some(open) = &mut self.open
                    && let Some(canvas) = &mut open.canvas
                {
                    open.show_guides = false;
                    canvas.place_text(0, Caret::default(), false);
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(in crate::app) fn show_pdf_layout(&mut self) {
        self.start_pdf_canvas();
        if let Some(canvas) = self.open.as_mut().and_then(|open| open.canvas.as_mut()) {
            canvas.inspector = Some(Inspector::Layout);
        }
    }

    pub(in crate::app) fn start_pdf_canvas(&mut self) {
        if self.project_canvas_active() || !self.can_edit_project() {
            return;
        }
        if self.has_redaction_marks() {
            self.error =
                Some("Export or discard pending redactions before editing the document.".into());
            return;
        }
        self.finish_editing(true);
        self.commit_ink();
        let open = self.open.as_ref().unwrap();
        if let Err(error) = open.doc.signature_write_policy().check(true) {
            self.error = Some(error.to_string());
            return;
        }
        let result = Creator::read(open.doc.clone())
            .ok_or_else(|| {
                "This PDF does not contain a readable Atelier layout project.".to_owned()
            })
            .and_then(Canvas::new);
        match result {
            Ok(mut canvas) => {
                canvas.show_guides = open.show_guides;
                canvas.zoom = open.layout.zoom() as f32;
                self.organize = Default::default();
                self.annotate.reset();
                self.geometry = Default::default();
                self.scan_cleanup = None;
                self.close_detect();
                self.discard_redaction();
                self.selection = None;
                let open = self.open.as_mut().unwrap();
                open.orienting = None;
                open.automatic_read_at = None;
                open.canvas = Some(canvas);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn apply_canvas(&mut self, canvas: &Canvas) -> Result<(), String> {
        if !canvas.dirty() {
            return Ok(());
        }
        let source = canvas.draft.edit_source.as_ref().unwrap();
        self.apply_project_reflow(source, canvas.draft.build()?)
    }

    pub(in crate::app) fn apply_canvas_before_save(&mut self) -> bool {
        let Some(mut canvas) = self.open.as_mut().and_then(|open| open.canvas.take()) else {
            return true;
        };
        canvas.table.commit_edit(&canvas.draft.blocks);
        let changed = canvas.dirty();
        let result = self.apply_canvas(&canvas);
        let open = self.open.as_mut().unwrap();
        let applied = match result {
            Ok(()) => {
                if changed {
                    canvas.draft.edit_source = Some(open.doc.clone());
                    canvas.draft.legacy = false;
                    canvas.original = canvas.draft.clone();
                }
                true
            }
            Err(error) => {
                canvas.error = Some(error);
                self.confirm = None;
                false
            }
        };
        open.canvas = Some(canvas);
        applied
    }

    pub(in crate::app) fn project_canvas(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(open) = &mut self.open else {
            return false;
        };
        let Some(mut canvas) = open.canvas.take() else {
            return false;
        };
        canvas.show_guides = open.show_guides;
        canvas.zoom_mode = self.zoom_mode;
        let done = ui.push_id(canvas.id, |ui| canvas.workspace(ui)).inner;
        self.open.as_mut().unwrap().show_guides = canvas.show_guides;
        if done {
            match self.apply_canvas(&canvas) {
                Ok(()) => return true,
                Err(error) => canvas.error = Some(error),
            }
        }
        self.open.as_mut().unwrap().canvas = Some(canvas);
        true
    }
}

impl Canvas {
    fn workspace(&mut self, ui: &mut egui::Ui) -> bool {
        let mut done = false;
        egui::Panel::top(self.id.with("editor-tools"))
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                super::super::controls::wrapped_tool_row(ui, |ui| {
                    ui.add_enabled_ui(self.draft.blocks.len() < MAX_BLOCKS, |ui| {
                        ui.menu_button("Insert", |ui| {
                            if let Some(choice) = Creator::insert_menu(ui) {
                                let at = self.selected.map_or(self.draft.blocks.len(), |i| i + 1);
                                self.finish_insert(at, choice);
                            }
                        });
                    });
                    for (panel, label) in
                        [(Inspector::Layout, "Layout"), (Inspector::Block, "Block")]
                    {
                        let enabled = panel == Inspector::Layout || self.selected.is_some();
                        let selected = self.inspector == Some(panel);
                        if ui
                            .add_enabled(enabled, egui::Button::selectable(selected, label))
                            .clicked()
                        {
                            self.inspector = (!selected).then_some(panel);
                        }
                    }
                    ui.toggle_value(&mut self.show_guides, "Guides");
                    done = ui
                        .button("Done")
                        .on_hover_text("Apply document edits and return to PDF viewing")
                        .clicked();
                });
            });
        if let Some(error) = self.error.as_deref().or_else(|| self.table.error()) {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(panel) = self.inspector
            && (panel == Inspector::Layout || self.selected.is_some())
        {
            let wide = ui.available_width() >= 700.0;
            let height = ui.available_height();
            let id = self.id.with("editor-inspector");
            if wide {
                egui::Panel::right(id)
                    .default_size(254.0)
                    .size_range(206.0..=390.0)
                    .resizable(true)
                    .show(ui, |ui| self.inspector_ui(ui, panel));
            } else {
                egui::Panel::bottom(id.with("bottom"))
                    .default_size((height * 0.42).clamp(110.0, 245.0))
                    .size_range(90.0..=(height * 0.65).max(90.0))
                    .resizable(true)
                    .show(ui, |ui| self.inspector_ui(ui, panel));
            }
        }
        self.pages_ui(ui);
        done
    }

    fn inspector_ui(&mut self, ui: &mut egui::Ui, panel: Inspector) {
        egui::ScrollArea::vertical()
            .id_salt("properties")
            .auto_shrink(false)
            .show(ui, |ui| match panel {
                Inspector::Layout => {
                    let before = (
                        self.draft.paper,
                        self.draft.landscape,
                        self.draft.font,
                        self.draft.guides.clone(),
                    );
                    self.draft.layout_controls(ui);
                    if before
                        != (
                            self.draft.paper,
                            self.draft.landscape,
                            self.draft.font,
                            self.draft.guides.clone(),
                        )
                    {
                        self.refresh();
                    }
                }
                Inspector::Block => {
                    let index = self.selected.unwrap();
                    let before = self.draft.blocks[index].clone();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(before.content.label());
                        ui.checkbox(&mut self.snap, "Snap width");
                        if ui.button("Remove block").clicked() {
                            self.table.clear(&self.draft.blocks);
                            self.table.remap_history(|old| {
                                (old != index).then(|| old - usize::from(old > index))
                            });
                            self.draft.blocks.remove(index);
                            self.text = None;
                            self.selected = None;
                            if self.draft.blocks.is_empty() {
                                self.insert_block(0, Block::text(String::new()));
                            } else {
                                self.select(index.min(self.draft.blocks.len() - 1));
                                self.refresh();
                            }
                        }
                    });
                    if self.selected == Some(index) && self.draft.blocks[index] == before {
                        self.draft.block_controls(ui, index);
                        if self.draft.blocks[index] != before {
                            self.refresh();
                        }
                    }
                    if let Some(error) = self.draft.error.take() {
                        self.error = Some(error);
                    }
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::super::blocks::{Raster, TextStyle};
    use super::*;

    fn fixture() -> (Viewer, Canvas) {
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
        let draft = Creator { blocks: vec![
            Block::new(Content::Text("A long paragraph that takes more lines when its width is reduced, moving each later block lower in the document. ".repeat(3), TextStyle::Body)),
            Block::new(Content::Image(Raster {width: 8, height: 1, rgba: Arc::from([210;32])}, true)),
            Block::new(Content::Table("Item\tValue\nTotal\t=1+2".into(), true)),
            Block::new(Content::Chart("A,2\nB,3".into(), true)),
        ], ..Default::default() };
        viewer.open_bytes(draft.build().unwrap(), "Canvas.pdf".into(), None);
        viewer.start_pdf_canvas();
        let canvas = viewer.open.as_mut().unwrap().canvas.take().unwrap();
        (viewer, canvas)
    }

    fn workspace_frame(viewer: &mut Viewer, events: Vec<egui::Event>) -> HashMap<String, Rect> {
        let ctx = viewer.ctx.clone();
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(280.0, 630.0))),
                events,
                ..Default::default()
            },
            |ui| viewer.window_ui(ui, None),
        );
        output.textures_delta.clear();
        assert!(ctx.memory(|memory| memory.top_modal_layer().is_none()));
        crate::app::quality_tests::toolbar_control_bounds(&output)
    }

    fn table_canvas() -> (egui::Context, Canvas) {
        let (viewer, mut canvas) = fixture();
        canvas.draft.blocks = vec![Block::new(Content::Table("2\t3\n5\t7".into(), false))];
        canvas.refresh();
        viewer.ctx.enable_accesskit();
        (viewer.ctx.clone(), canvas)
    }

    fn table_frame(
        ctx: &egui::Context,
        canvas: &mut Canvas,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> HashMap<String, Rect> {
        crate::app::quality_tests::toolbar_control_bounds(&table_output(
            ctx, canvas, events, modifiers,
        ))
    }

    fn table_output(
        ctx: &egui::Context,
        canvas: &mut Canvas,
        mut events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(280.0, 580.0))),
                events,
                ..Default::default()
            },
            |ui| canvas.pages_ui(ui),
        );
        output.textures_delta.clear();
        output
    }

    fn table_data(canvas: &Canvas) -> &super::super::table::Table {
        match &canvas.draft.blocks[0].content {
            Content::Table(table, _) => table,
            _ => panic!("expected table"),
        }
    }

    #[test]
    fn page_table_click_type_formula_tab_and_escape() {
        use crate::app::quality_tests::toolbar_click;
        use egui::{Event, Key, Modifiers};
        let (ctx, mut canvas) = table_canvas();
        let frame =
            |canvas: &mut Canvas, events| table_frame(&ctx, canvas, events, Modifiers::NONE);
        let key = |key| Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let bounds = frame(&mut canvas, vec![]);
        let a1 = bounds["Cell A1"];
        frame(&mut canvas, toolbar_click(a1.center()));
        let bounds = frame(&mut canvas, vec![]);
        assert!(a1.contains(bounds["Table cell editor"].center()));
        assert!(canvas.inspector.is_none());
        frame(&mut canvas, vec![Event::Text("12".into())]);
        assert_eq!(table_data(&canvas).cells[0][0], "12");
        frame(&mut canvas, vec![key(Key::Tab)]);
        frame(&mut canvas, vec![]);
        frame(&mut canvas, vec![Event::Text("=A1*2".into())]);
        assert_eq!(table_data(&canvas).cells[0][1], "=A1*2");
        assert_eq!(table_data(&canvas).displayed((0, 1)), "24");
        frame(&mut canvas, vec![key(Key::Enter)]);
        frame(&mut canvas, vec![]);
        frame(&mut canvas, vec![Event::Text("temporary".into())]);
        assert_eq!(table_data(&canvas).cells[1][1], "temporary");
        frame(&mut canvas, vec![key(Key::Escape)]);
        assert_eq!(table_data(&canvas).cells[1][1], "7");

        let bytes = canvas.draft.build().unwrap();
        let doc = Arc::new(atelier_syntax::Document::open(bytes).unwrap());
        let text = atelier_render::extract_text(&doc, &doc.pages().unwrap()[0]).unwrap();
        assert!(text.plain_text().contains("24"));
        let reopened = Creator::read(doc).unwrap();
        assert!(
            matches!(&reopened.blocks[0].content, Content::Table(data, _) if data == table_data(&canvas))
        );
    }

    #[test]
    fn page_table_pastes_a_spreadsheet_range_and_expands_for_it() {
        use crate::app::quality_tests::toolbar_click;
        let (ctx, mut canvas) = table_canvas();
        let frame =
            |canvas: &mut Canvas, events| table_frame(&ctx, canvas, events, egui::Modifiers::NONE);
        let bounds = frame(&mut canvas, vec![]);
        frame(&mut canvas, toolbar_click(bounds["Cell B2"].center()));
        frame(&mut canvas, vec![]);
        frame(
            &mut canvas,
            vec![egui::Event::Paste("3\t=B2*2\r\n5\t=B3*2".into())],
        );
        let table = table_data(&canvas);
        assert_eq!((table.rows(), table.columns()), (3, 3));
        assert_eq!(table.displayed((1, 2)), "6");
        assert_eq!(table.displayed((2, 2)), "10");
        assert_eq!(table.cells[0][0], "2");
    }

    #[test]
    fn page_table_drag_copy_paste_and_keyboard_selection_share_the_range() {
        use crate::app::quality_tests::toolbar_click;
        use egui::{Event, Key, Modifiers, PointerButton};
        let (ctx, mut canvas) = table_canvas();
        let frame =
            |canvas: &mut Canvas, events| table_frame(&ctx, canvas, events, Modifiers::NONE);
        let bounds = frame(&mut canvas, vec![]);
        let (start, end) = (bounds["Cell A1"].center(), bounds["Cell B2"].center());
        frame(&mut canvas, toolbar_click(start));
        frame(&mut canvas, vec![]);
        let press = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut canvas,
            vec![Event::PointerMoved(start), press(start, true)],
        );
        frame(&mut canvas, vec![Event::PointerMoved(end)]);
        frame(&mut canvas, vec![press(end, false)]);
        let copy = |canvas: &mut Canvas| {
            let out = table_output(&ctx, canvas, vec![Event::Copy], Modifiers::NONE);
            out.platform_output
                .commands
                .into_iter()
                .find_map(|command| {
                    if let egui::OutputCommand::CopyText(text) = command {
                        Some(text)
                    } else {
                        None
                    }
                })
                .expect("range copied")
        };
        assert_eq!(copy(&mut canvas), "2\t3\n5\t7");
        frame(&mut canvas, vec![Event::Paste("8\t=A1*2\n10\t11".into())]);
        assert_eq!(table_data(&canvas).displayed((0, 1)), "16");
        assert_eq!(copy(&mut canvas), "8\t=A1*2\n10\t11");
        let undo = crate::app::commands::key_press(Key::Z, false);
        frame(&mut canvas, vec![undo]);
        assert_eq!(copy(&mut canvas), "2\t3\n5\t7");
        let key = |key, modifiers| Event::Key {
            key,
            pressed: true,
            physical_key: Some(key),
            repeat: false,
            modifiers,
        };
        frame(&mut canvas, vec![key(Key::ArrowUp, Modifiers::NONE)]);
        frame(&mut canvas, vec![key(Key::ArrowLeft, Modifiers::SHIFT)]);
        assert_eq!(copy(&mut canvas), "2\t3");
    }

    #[test]
    fn page_table_gutters_and_cell_menu_work_at_narrow_width() {
        use crate::app::quality_tests::toolbar_click;
        use egui::{Event, Modifiers, PointerButton};
        let (ctx, mut canvas) = table_canvas();
        let mut states = vec![table_data(&canvas).clone()];
        let frame =
            |canvas: &mut Canvas, events| table_frame(&ctx, canvas, events, Modifiers::NONE);
        let press = |pos, button, pressed, modifiers| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        let bounds = frame(&mut canvas, vec![]);
        frame(&mut canvas, toolbar_click(bounds["Cell A1"].center()));
        let bounds = frame(&mut canvas, vec![]);
        let gutters = bounds
            .iter()
            .filter(|(label, _)| label.starts_with("Insert ") || label.starts_with("Drag "))
            .collect::<Vec<_>>();
        assert_eq!(gutters.len(), 10);
        for (i, (label, rect)) in gutters.iter().enumerate() {
            assert!(
                rect.left() >= 0.0 && rect.right() <= 280.0,
                "{label}: {rect:?}"
            );
            for (other, b) in gutters.iter().skip(i + 1) {
                assert!(!rect.intersects(**b), "{label} overlaps {other}");
            }
        }
        let drag = |canvas: &mut Canvas, from, to| {
            frame(
                canvas,
                vec![
                    Event::PointerMoved(from),
                    press(from, PointerButton::Primary, true, Modifiers::NONE),
                ],
            );
            frame(canvas, vec![Event::PointerMoved(to)]);
            frame(
                canvas,
                vec![press(to, PointerButton::Primary, false, Modifiers::NONE)],
            );
        };
        drag(
            &mut canvas,
            bounds["Drag row 2"].center(),
            bounds["Insert row at position 1"].center(),
        );
        assert_eq!(table_data(&canvas).cells[0][0], "5");
        states.push(table_data(&canvas).clone());
        let bounds = frame(&mut canvas, vec![]);
        drag(
            &mut canvas,
            bounds["Drag column B"].center(),
            bounds["Insert column at position 1"].center(),
        );
        assert_eq!(table_data(&canvas).cells[0][0], "7");
        states.push(table_data(&canvas).clone());
        let bounds = frame(&mut canvas, vec![]);
        frame(
            &mut canvas,
            toolbar_click(bounds["Insert row at position 2"].center()),
        );
        let bounds = frame(&mut canvas, vec![]);
        assert_eq!(table_data(&canvas).rows(), 3);
        states.push(table_data(&canvas).clone());
        frame(
            &mut canvas,
            toolbar_click(bounds["Insert column at position 3"].center()),
        );
        let bounds = frame(&mut canvas, vec![]);
        assert_eq!(table_data(&canvas).columns(), 3);
        states.push(table_data(&canvas).clone());

        frame(&mut canvas, toolbar_click(bounds["Cell A1"].center()));
        let bounds = frame(&mut canvas, vec![]);
        let b1 = bounds["Cell B1"].center();
        let click = |pos, button, modifiers| {
            vec![
                Event::PointerMoved(pos),
                press(pos, button, true, modifiers),
                press(pos, button, false, modifiers),
            ]
        };
        table_frame(
            &ctx,
            &mut canvas,
            click(b1, PointerButton::Primary, Modifiers::SHIFT),
            Modifiers::SHIFT,
        );
        let bounds = frame(&mut canvas, vec![]);
        frame(
            &mut canvas,
            click(
                bounds["Cell A1"].center(),
                PointerButton::Secondary,
                Modifiers::NONE,
            ),
        );
        let bounds = frame(&mut canvas, vec![]);
        frame(&mut canvas, toolbar_click(bounds["Merge cells"].center()));
        let bounds = frame(&mut canvas, vec![]);
        assert_eq!(table_data(&canvas).span((0, 1)).first, (0, 0));
        states.push(table_data(&canvas).clone());
        frame(&mut canvas, toolbar_click(bounds["Table actions"].center()));
        let bounds = frame(&mut canvas, vec![]);
        frame(&mut canvas, toolbar_click(bounds["Split cell"].center()));
        assert_eq!(table_data(&canvas).span((0, 1)).first, (0, 1));
        assert_eq!(table_data(&canvas).cells[0][1], "5");
        states.push(table_data(&canvas).clone());
        for state in states[..states.len() - 1].iter().rev() {
            frame(
                &mut canvas,
                vec![crate::app::commands::key_press(egui::Key::Z, false)],
            );
            assert_eq!(table_data(&canvas), state);
        }
        for state in &states[1..] {
            frame(
                &mut canvas,
                vec![crate::app::commands::key_press(egui::Key::Z, true)],
            );
            assert_eq!(table_data(&canvas), state);
        }
    }

    #[test]
    fn new_pdf_is_immediately_editable_and_typing_continues_after_save() {
        use crate::app::quality_tests::toolbar_click;
        let (mut viewer, _) = fixture();
        viewer.run_command(crate::commands::Command::NewPdf);
        let bounds = workspace_frame(&mut viewer, vec![]);
        assert!(bounds["Document editor"].height() > 300.0);
        assert!(bounds["Insert"].right() <= 280.0);
        let text = "First line of the project.\n".repeat(65) + "Last line";
        workspace_frame(&mut viewer, vec![egui::Event::Text(text.clone())]);

        let open = viewer.open.as_ref().unwrap();
        let canvas = open.canvas.as_ref().unwrap();
        assert!(canvas.pages.len() > 1);
        assert!(
            canvas
                .text
                .as_ref()
                .unwrap()
                .caret_line(&canvas.pages, 0)
                .unwrap()
                .0
                > 0
        );
        let bounds = workspace_frame(&mut viewer, vec![]);
        assert!(bounds["Layout"].right() <= 280.0);
        workspace_frame(&mut viewer, toolbar_click(bounds["Layout"].center()));
        let bounds = workspace_frame(&mut viewer, vec![]);
        assert!(bounds["Landscape"].right() <= 280.0);
        workspace_frame(&mut viewer, toolbar_click(bounds["Landscape"].center()));
        assert!(viewer.is_dirty());
        assert!(viewer.apply_canvas_before_save());
        let open = viewer.open.as_ref().unwrap();
        let project = Creator::read(open.doc.clone()).unwrap();
        assert!(project.landscape);
        assert!(matches!(&project.blocks[0].content, Content::Text(value, _) if value == &text));
        assert!(open.canvas.is_some());

        let canvas = viewer.open.as_mut().unwrap().canvas.as_mut().unwrap();
        canvas.place_at_end();
        workspace_frame(&mut viewer, vec![]);
        workspace_frame(&mut viewer, vec![egui::Event::Text(" continued".into())]);
        assert!(viewer.apply_canvas_before_save());
        let open = viewer.open.as_ref().unwrap();
        let project = Creator::read(open.doc.clone()).unwrap();
        assert!(
            matches!(&project.blocks[0].content, Content::Text(value, _) if value.ends_with("Last line continued"))
        );
    }

    #[test]
    fn new_pdf_shortcut_then_page_typing_supports_selection_and_undo() {
        use crate::app::commands::key_press;
        let (mut viewer, _) = fixture();
        workspace_frame(&mut viewer, vec![key_press(egui::Key::N, false)]);
        workspace_frame(&mut viewer, vec![egui::Event::Text("Draft one".into())]);
        workspace_frame(
            &mut viewer,
            vec![
                key_press(egui::Key::A, false),
                egui::Event::Paste("Replacement".into()),
            ],
        );
        let contents = |viewer: &Viewer| {
            let canvas = viewer.open.as_ref().unwrap().canvas.as_ref().unwrap();
            let Content::Text(text, _) = &canvas.draft.blocks[0].content else {
                panic!()
            };
            text.clone()
        };
        assert_eq!(contents(&viewer), "Replacement");
        workspace_frame(&mut viewer, vec![key_press(egui::Key::Z, false)]);
        assert!(!contents(&viewer).contains("Replacement"));
        workspace_frame(&mut viewer, vec![key_press(egui::Key::Z, true)]);
        assert_eq!(contents(&viewer), "Replacement");
    }

    #[test]
    fn live_handle_reflow_snaps_each_block_and_reorders_before_apply() {
        let (mut viewer, mut canvas) = fixture();
        let initial_image_top = canvas.pages[0].pieces[1].top;
        let (w, h) = canvas.draft.size();
        let column = canvas.draft.guides.available(w, h).unwrap().0;
        let zoom = 0.4;
        let origin = Pos2::new(12.0, 8.0);
        let step = h as f32 * zoom + 14.0;
        for block in 0..4 {
            let piece = canvas
                .pages
                .iter()
                .flat_map(|p| &p.pieces)
                .find(|p| p.block == block)
                .unwrap()
                .clone();
            canvas.select(block);
            canvas.drag = Some(Drag {
                block,
                piece,
                start: Pos2::new(240.0, 50.0),
                resize: 1,
                latest: None,
                pieces: canvas.pages.iter().map(|p| p.pieces.clone()).collect(),
                blocks: canvas.draft.blocks.clone(),
            });
            canvas.drag_to(
                Pos2::new(240.0 - (column as f32 * 0.5) * zoom + 3.0, 50.0),
                zoom,
                origin,
                step,
            );
            assert_eq!(canvas.draft.blocks[block].width, 50);
            assert!(canvas.error.is_none(), "{:?}", canvas.error);
            assert!(
                (canvas
                    .pages
                    .iter()
                    .flat_map(|page| &page.pieces)
                    .find(|p| p.block == block)
                    .unwrap()
                    .width
                    - column / 2.0)
                    .abs()
                    < 0.01
            );
            canvas.end_drag(false);
            if block == 0 {
                assert!(canvas.pages[0].pieces[1].top < initial_image_top);
            }
        }
        let piece = canvas.pages[0].pieces[0].clone();
        canvas.drag = Some(Drag {
            block: 0,
            piece,
            start: Pos2::new(60.0, 40.0),
            resize: 0,
            latest: None,
            pieces: canvas.pages.iter().map(|p| p.pieces.clone()).collect(),
            blocks: canvas.draft.blocks.clone(),
        });
        canvas.drag_to(Pos2::new(65.0, step - 5.0), zoom, origin, step);
        assert!(matches!(
            canvas.draft.blocks.last().unwrap().content,
            Content::Text(..)
        ));
        canvas.end_drag(false);
        assert!(canvas.dirty());
        viewer.apply_canvas(&canvas).unwrap();
        let reopened = Creator::read(viewer.open.as_ref().unwrap().doc.clone()).unwrap();
        assert!(matches!(
            reopened.blocks.last().unwrap().content,
            Content::Text(..)
        ));
        assert!(reopened.blocks.iter().all(|block| block.width == 50));
    }

    #[test]
    fn narrow_canvas_pointer_drag_resizes_a_block_and_reflows_the_next() {
        use crate::app::quality_tests::toolbar_click;

        let (viewer, mut canvas) = fixture();
        let ctx = viewer.ctx.clone();
        let initial_top = canvas.pages[0].pieces[1].top;
        let paper = canvas.draft.size();
        let piece = canvas.pages[0].pieces[0].clone();
        let draw = |canvas: &mut Canvas, events| {
            let mut handle = Pos2::ZERO;
            let mut half_column = 0.0;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(280.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let zoom = (ui.available_width() - 24.0) / paper.0 as f32;
                    handle = ui.next_widget_position()
                        + egui::vec2(
                            12.0 + (piece.x + piece.width) as f32 * zoom + HANDLE_OFFSET,
                            8.0 + (paper.1 - (piece.top + piece.bottom) * 0.5) as f32 * zoom,
                        );
                    half_column = (piece.width * 0.5) as f32 * zoom;
                    canvas.pages_ui(ui);
                },
            );
            output.textures_delta.clear();
            (handle, half_column)
        };
        let (handle, half_column) = draw(&mut canvas, vec![]);
        draw(
            &mut canvas,
            toolbar_click(handle - egui::vec2(half_column, 0.0)),
        );
        assert_eq!(canvas.selected, Some(0));
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            &mut canvas,
            vec![egui::Event::PointerMoved(handle), press(handle, true)],
        );
        let end = handle - egui::vec2(half_column - 3.0, 0.0);
        draw(&mut canvas, vec![egui::Event::PointerMoved(end)]);
        assert_eq!(canvas.draft.blocks[0].width, 50);
        assert!(canvas.pages[0].pieces[1].top < initial_top);
        draw(&mut canvas, vec![press(end, false)]);
        assert!(canvas.dirty());
        assert!(canvas.drag.is_none());
    }

    #[test]
    fn inline_text_entry_reflows_and_survives_switching_tabs() {
        let (mut viewer, mut canvas) = fixture();
        let ctx = viewer.ctx.clone();
        canvas.place_text(0, Caret::default(), false);
        let draw = |canvas: &mut Canvas, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(280.0, 480.0))),
                    events,
                    ..Default::default()
                },
                |ui| canvas.pages_ui(ui),
            );
            output.textures_delta.clear();
        };
        draw(&mut canvas, vec![]);
        draw(&mut canvas, vec![egui::Event::Text("Inline update".into())]);
        assert!(canvas.dirty());
        assert!(
            matches!(&canvas.draft.blocks[0].content, Content::Text(text, _) if text.contains("Inline update"))
        );
        viewer.open.as_mut().unwrap().canvas = Some(canvas);
        viewer.open_bytes(
            super::super::project_fixture("Another tab"),
            "Other.pdf".into(),
            None,
        );
        assert!(viewer.update_has_unsaved_work());
        viewer.switch_to(0);
        assert!(
            viewer
                .open
                .as_ref()
                .unwrap()
                .canvas
                .as_ref()
                .unwrap()
                .dirty()
        );
    }

    #[test]
    fn invalid_resize_or_escape_preserves_the_previous_layout() {
        let (_, mut canvas) = fixture();
        let piece = canvas.pages[0].pieces[0].clone();
        let original = canvas.draft.blocks.clone();
        canvas.drag = Some(Drag {
            block: 0,
            piece,
            start: Pos2::new(250.0, 40.0),
            resize: 1,
            latest: None,
            pieces: canvas.pages.iter().map(|p| p.pieces.clone()).collect(),
            blocks: original.clone(),
        });
        canvas.drag_to(Pos2::new(140.0, 40.0), 0.4, Pos2::new(12.0, 8.0), 330.0);
        assert!(canvas.dirty());
        canvas.end_drag(true);
        assert!(!canvas.dirty());
        assert_eq!(canvas.pages[0].pieces[0].width, 504.0);
    }
}
