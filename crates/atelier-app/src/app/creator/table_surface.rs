//! Spreadsheet controls drawn over the paginated table geometry.

use std::collections::VecDeque;

use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, Stroke};

use super::blocks::{Block, Content};
use super::flow::{PreviewPage, TableCell, TableFragment};
use super::table::{Axis, Cell, MAX_CELL, MAX_COLUMNS, MAX_ROWS, Span, Table, label};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Location {
    page: usize,
    fragment: usize,
    block: usize,
    cell: Cell,
}

struct Edit {
    original: String,
    focus: bool,
}

struct TrackDrag {
    block: usize,
    axis: Axis,
    index: usize,
    start: Pos2,
}

struct Snapshot {
    table: Table,
    active: Location,
    anchor: Cell,
    bytes: usize,
}

impl Snapshot {
    fn new(table: &Table, active: Location, anchor: Cell) -> Self {
        Self {
            table: table.clone(),
            active,
            anchor,
            bytes: 0,
        }
    }

    fn size(&self) -> usize {
        self.table
            .cells
            .iter()
            .flatten()
            .map(|text| text.len() + size_of::<String>())
            .sum::<usize>()
            + self.table.spans.len() * size_of::<Span>()
            + self.table.rows() * size_of::<Vec<String>>()
    }
}

#[derive(Default)]
struct History {
    undo: VecDeque<Snapshot>,
    redo: VecDeque<Snapshot>,
}

impl History {
    const MAX_BYTES: usize = 24 * 1024 * 1024;
    const MAX_STEPS: usize = 48;

    fn push(stack: &mut VecDeque<Snapshot>, mut state: Snapshot) {
        state.bytes = state.size();
        stack.push_back(state);
        let mut bytes: usize = stack.iter().map(|state| state.bytes).sum();
        while stack.len() > 1 && (stack.len() > Self::MAX_STEPS || bytes > Self::MAX_BYTES) {
            bytes -= stack.pop_front().unwrap().bytes;
        }
    }

    fn record(&mut self, state: Snapshot) {
        self.redo
            .retain(|edit| edit.active.block != state.active.block);
        Self::push(&mut self.undo, state);
    }

    fn stack(&self, redo: bool) -> &VecDeque<Snapshot> {
        if redo { &self.redo } else { &self.undo }
    }

    fn restore(&mut self, current: Snapshot, redo: bool) -> Option<Snapshot> {
        let (source, target) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let index = source
            .iter()
            .rposition(|state| state.active.block == current.active.block)?;
        let previous = source.remove(index)?;
        Self::push(target, current);
        Some(previous)
    }
}

#[derive(Clone, Copy)]
struct RangeDrag {
    origin: Location,
    point: Pos2,
    extending: bool,
}

#[derive(Default)]
pub(super) struct TableSurface {
    active: Option<Location>,
    anchor: Cell,
    edit: Option<Edit>,
    drag: Option<TrackDrag>,
    range_drag: Option<RangeDrag>,
    history: History,
    serial: usize,
    reveal: bool,
    error: Option<String>,
}

#[derive(Clone, Copy)]
enum Action {
    Edit(Location, bool),
    Select(Location, bool),
    Insert(usize, Axis, usize),
    Reorder(usize, Axis, usize, usize),
    Merge(usize),
    Split(Location, Option<Axis>),
    Copy(Location),
    Paste(Location),
    Restore(Location, bool),
}

pub(super) struct PageViewport<'a> {
    pub pages: &'a [PreviewPage],
    pub clip: Rect,
    pub zoom: f32,
    pub screen_rect: &'a dyn Fn(usize) -> Rect,
}

impl TableSurface {
    pub fn clear(&mut self, blocks: &[Block]) {
        self.commit_edit(blocks);
        *self = Self {
            serial: self.serial,
            history: std::mem::take(&mut self.history),
            ..Self::default()
        };
    }

    pub fn remap_history(&mut self, index: impl Fn(usize) -> Option<usize>) {
        for stack in [&mut self.history.undo, &mut self.history.redo] {
            stack.retain_mut(|state| {
                if let Some(block) = index(state.active.block) {
                    state.active.block = block;
                    true
                } else {
                    false
                }
            });
        }
    }

    pub fn commit_edit(&mut self, blocks: &[Block]) {
        let Some(edit) = self.edit.take() else { return };
        let Some(at) = self.active else { return };
        let Some(Block {
            content: Content::Table(table, _),
            ..
        }) = blocks.get(at.block)
        else {
            return;
        };
        if table.cells[at.cell.0][at.cell.1] != edit.original {
            let mut before = Snapshot::new(table, at, self.anchor);
            before.table.cells[at.cell.0][at.cell.1] = edit.original;
            self.history.record(before);
        }
    }

    pub fn start(&mut self, block: usize, table: &Table) {
        self.activate(
            Location {
                page: 0,
                fragment: 0,
                block,
                cell: (0, 0),
            },
            table,
            false,
        );
        self.reveal = true;
    }

    fn activate(&mut self, at: Location, table: &Table, extend: bool) {
        let extend = extend && self.active.is_some_and(|old| old.block == at.block);
        if !extend {
            self.anchor = at.cell;
        }
        self.active = Some(at);
        self.serial = self.serial.wrapping_add(1);
        self.edit = (!extend).then(|| Edit {
            original: table.cells[at.cell.0][at.cell.1].clone(),
            focus: true,
        });
        self.error = None;
    }

    fn selection(&self, table: &Table, block: usize) -> Option<Span> {
        let active = self.active.filter(|at| at.block == block)?;
        Some(table.range(self.anchor, active.cell))
    }

    fn visible_instance(&self, pages: &[PreviewPage]) -> Option<Location> {
        let active = self.active?;
        if pages.get(active.page).is_some_and(|page| {
            page.cells.iter().any(|cell| {
                cell.block == active.block
                    && cell.fragment == active.fragment
                    && cell.cell == active.cell
            })
        }) {
            return Some(active);
        }
        pages
            .iter()
            .enumerate()
            .flat_map(|(page, layout)| layout.cells.iter().map(move |cell| (page, cell)))
            .filter(|(_, cell)| cell.block == active.block && cell.cell == active.cell)
            .min_by_key(|(page, cell)| {
                (
                    page.abs_diff(active.page),
                    cell.fragment.abs_diff(active.fragment),
                )
            })
            .map(|(page, cell)| Location {
                page,
                fragment: cell.fragment,
                ..active
            })
    }

    /// Returns the selected table, if a cell was picked, and whether its PDF flow changed.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        blocks: &mut [Block],
        selected: Option<usize>,
        viewport: PageViewport<'_>,
    ) -> (Option<usize>, bool) {
        let PageViewport {
            pages,
            clip,
            zoom,
            screen_rect,
        } = viewport;
        let grid_id = ui.make_persistent_id("table-grid-focus");
        ui.interact(
            Rect::from_min_size(clip.min, egui::Vec2::ZERO),
            grid_id,
            Sense::focusable_noninteractive(),
        );
        let mut action = None;
        let mut changed = false;
        let mut navigation = None;
        let mut paste = None;
        let mut blurred = false;
        let editor_id = ui.make_persistent_id(("table-cell-editor", self.serial));
        let instance = self.visible_instance(pages);
        if let Some(at) = instance {
            self.active = Some(at);
        }
        let pressed = ui.input(|i| {
            i.pointer
                .primary_pressed()
                .then(|| i.pointer.press_origin())
                .flatten()
        });
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let released = ui.input(|i| i.pointer.primary_released());
        let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let hit = |pos, block| cell_at(pages, clip, zoom, screen_rect, pos, block);
        if let Some(at) = pressed
            .filter(|&pos| ui.ctx().layer_id_at(pos) == Some(ui.layer_id()))
            .and_then(|pos| hit(pos, None))
            && (selected != Some(at.block) || !over_tracks(at, pressed.unwrap(), blocks, &viewport))
        {
            self.range_drag = Some(RangeDrag {
                origin: at,
                point: pressed.unwrap(),
                extending: ui.input(|i| i.modifiers.shift),
            });
        }
        let mut dragging_range = false;
        if let Some(drag) = self.range_drag {
            if !cancel
                && let Some(pos) = pointer
                && pos.distance(drag.point) >= 4.0
                && let Some(end) = hit(pos, Some(drag.origin.block))
                && (end != drag.origin || self.edit.is_none() || drag.extending)
            {
                self.commit_edit(blocks);
                if !drag.extending || self.active.is_none_or(|at| at.block != end.block) {
                    self.anchor = drag.origin.cell;
                }
                self.active = Some(end);
                self.error = None;
                ui.memory_mut(|mem| mem.request_focus(grid_id));
                action = Some(Action::Select(end, true));
                dragging_range = true;
            }
            if released || cancel || !ui.input(|i| i.pointer.primary_down()) {
                self.range_drag = None;
            }
        }
        if let Some(at) = self.active
            && ui.memory(|mem| mem.has_focus(grid_id) || mem.has_focus(editor_id))
        {
            if ui.memory(|mem| mem.has_focus(grid_id)) {
                ui.memory_mut(|mem| {
                    mem.set_focus_lock_filter(
                        grid_id,
                        egui::EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            escape: true,
                            tab: false,
                        },
                    )
                });
            }
            if let Content::Table(table, _) = &blocks[at.block].content {
                let editing = self.edit.is_some() && ui.memory(|mem| mem.has_focus(editor_id));
                let (key_action, data) = table_keys(ui, table, at, editing);
                action = key_action.or(action);
                paste = data.map(|text| (at, text));
            }
        }
        if let Some(Action::Restore(at, redo)) = action {
            let result = self.apply(blocks, Action::Restore(at, redo));
            ui.memory_mut(|mem| mem.request_focus(grid_id));
            return (Some(result.0), result.1);
        }
        let selection = self.active.and_then(|at| {
            let Content::Table(table, _) = &blocks[at.block].content else {
                return None;
            };
            self.selection(table, at.block)
        });
        let mut drop = None;
        for (page, layout) in pages.iter().enumerate() {
            let paper = screen_rect(page);
            if !paper.intersects(clip) {
                continue;
            }
            let project = |x: f64, y: f64| {
                paper.left_bottom() + egui::vec2(x as f32 * zoom, -y as f32 * zoom)
            };
            for cell in &layout.cells {
                let Some(Content::Table(table, _)) =
                    blocks.get_mut(cell.block).map(|block| &mut block.content)
                else {
                    continue;
                };
                if cell.cell.0 >= table.rows() || cell.cell.1 >= table.columns() {
                    continue;
                }
                let at = Location {
                    page,
                    fragment: cell.fragment,
                    block: cell.block,
                    cell: cell.cell,
                };
                let rect = cell_rect(cell, project);
                if instance == Some(at) && self.reveal {
                    if !clip.contains_rect(rect) {
                        ui.scroll_to_rect(rect.expand(24.0), None);
                    }
                    self.reveal = false;
                }
                if !rect.intersects(clip) {
                    continue;
                }
                let selection =
                    selection.filter(|_| self.active.is_some_and(|at| at.block == cell.block));
                if selection.is_some_and(|span| span.intersects(table.span(cell.cell))) {
                    let accent = Color32::from_rgb(39, 104, 205);
                    let painter = ui.painter().with_clip_rect(clip);
                    painter.rect_filled(
                        rect.shrink(0.7),
                        0.0,
                        Color32::from_rgba_unmultiplied(48, 123, 223, 40),
                    );
                    if instance == Some(at) {
                        painter.rect_stroke(
                            rect,
                            0.0,
                            Stroke::new(1.5, accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
                let id = ui.make_persistent_id((
                    "table-cell",
                    page,
                    cell.fragment,
                    cell.block,
                    cell.cell,
                ));
                let response = if instance == Some(at)
                    && let Some(edit) = &mut self.edit
                {
                    let editing = edit_cell(
                        ui,
                        clip,
                        rect,
                        zoom,
                        editor_id,
                        edit,
                        &mut table.cells[cell.cell.0][cell.cell.1],
                    );
                    changed |= editing.changed;
                    navigation = editing.navigation.map(|nav| (at, nav));
                    paste = editing.paste.map(|text| (at, text)).or(paste);
                    blurred = editing.response.lost_focus();
                    editing.response
                } else {
                    let response = ui
                        .interact(rect.intersect(clip), id, Sense::click())
                        .on_hover_cursor(egui::CursorIcon::Text);
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            instance == Some(at),
                            format!("Cell {}", label(at.cell)),
                        )
                    });
                    if response.clicked() && !dragging_range {
                        action = Some(Action::Edit(at, ui.input(|i| i.modifiers.shift)));
                    }
                    response
                };
                response.context_menu(|ui| {
                    let range = selection.filter(|span| span.intersects(table.span(at.cell)));
                    if let Some(picked) = self.cell_menu(ui, table, at, range) {
                        action = Some(picked);
                    }
                });
            }

            for (fragment, part) in layout.tables.iter().enumerate() {
                if selected != Some(part.block) {
                    continue;
                }
                let Some(Content::Table(table, _)) =
                    blocks.get(part.block).map(|block| &block.content)
                else {
                    continue;
                };
                let tracks = Tracks::new(part, table, clip, project);
                if !tracks.bounds.expand(27.0).intersects(clip) {
                    continue;
                }
                ui.push_id((page, fragment, part.block, "table-tracks"), |ui| {
                    for track in &tracks.items {
                        if !track.rect.intersects(clip) {
                            continue;
                        }
                        let response = track.show(ui, clip);
                        if track.gap && response.clicked() {
                            action = Some(Action::Insert(part.block, track.axis, track.index));
                        }
                        // Capture the press in the gutter before the page scroll area starts a drag.
                        if !track.gap
                            && pressed.is_some_and(|pos| {
                                track.rect.intersect(clip).contains(pos)
                                    && ui
                                        .ctx()
                                        .layer_id_at(pos)
                                        .is_none_or(|layer| layer == ui.layer_id())
                                    && ui.is_enabled()
                            })
                        {
                            self.drag = Some(TrackDrag {
                                block: part.block,
                                axis: track.axis,
                                index: track.index,
                                start: pressed.unwrap(),
                            });
                        }
                    }
                    let current = self.active.filter(|at| at.block == part.block);
                    if let Some(at) = current {
                        let more = ui.interact(
                            tracks.menu.intersect(clip),
                            ui.make_persistent_id("table-actions"),
                            Sense::click(),
                        );
                        more.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, "Table actions")
                        });
                        control(ui, tracks.menu, "⋯", more.hovered(), false);
                        egui::Popup::menu(&more).show(|ui| {
                            if let Some(error) = &self.error {
                                ui.colored_label(ui.visuals().error_fg_color, error);
                            }
                            if let Some(picked) = self.cell_menu(ui, table, at, selection) {
                                action = Some(picked);
                            }
                        });
                    }
                });
                if let (Some(drag), Some(pos)) = (&self.drag, pointer)
                    && drag.block == part.block
                    && pos.distance(drag.start) >= 4.0
                    && tracks.bounds.expand(25.0).intersect(clip).contains(pos)
                    && let Some(gap) = tracks.nearest_gap(drag.axis, pos)
                {
                    let painter = ui.painter().with_clip_rect(clip);
                    let stroke = Stroke::new(2.0, Color32::from_rgb(38, 113, 221));
                    match drag.axis {
                        Axis::Row => {
                            painter.hline(tracks.bounds.x_range(), gap.rect.center().y, stroke)
                        }
                        Axis::Column => {
                            painter.vline(gap.rect.center().x, tracks.bounds.y_range(), stroke)
                        }
                    };
                    if released && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        let candidate = (
                            tracks.bounds.distance_to_pos(pos),
                            Action::Reorder(part.block, drag.axis, drag.index, gap.index),
                        );
                        if drop.is_none_or(|(distance, _)| candidate.0 < distance) {
                            drop = Some(candidate);
                        }
                    }
                }
            }
        }
        if self.reveal
            && let Some(at) = instance
            && let Some(cell) = pages[at.page].cells.iter().find(|cell| {
                cell.block == at.block && cell.fragment == at.fragment && cell.cell == at.cell
            })
        {
            let paper = screen_rect(at.page);
            let rect = cell_rect(cell, |x, y| {
                paper.left_bottom() + egui::vec2(x as f32 * zoom, -y as f32 * zoom)
            });
            ui.scroll_to_rect(rect.expand(24.0), None);
            ui.ctx().request_repaint();
        }
        if released
            || !ui.input(|i| i.pointer.primary_down())
            || ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.drag = None;
        }
        if let Some(pos) = pointer.filter(|pos| clip.contains(*pos))
            && self
                .drag
                .as_ref()
                .map(|drag| drag.start)
                .or(self.range_drag.map(|drag| drag.point))
                .is_some_and(|start| start.distance(pos) >= 4.0)
        {
            let top = (clip.top() + 28.0 - pos.y).clamp(0.0, 28.0);
            let bottom = (pos.y - (clip.bottom() - 28.0)).clamp(0.0, 28.0);
            if top != bottom {
                ui.scroll_with_delta(egui::vec2(0.0, (top - bottom) * 0.45));
                ui.ctx().request_repaint();
            }
        }
        if let Some(Action::Paste(at)) = action.take_if(|action| matches!(action, Action::Paste(_)))
        {
            paste = super::super::menu::clipboard_text().map(|text| (at, text));
        }
        if let Some((at, text)) = paste {
            let edited = self.paste(blocks, at, &text);
            ui.memory_mut(|mem| mem.request_focus(grid_id));
            ui.ctx().request_repaint();
            return (Some(at.block), edited || changed);
        }
        if let Some((at, nav)) = navigation
            && let Content::Table(table, _) = &mut blocks[at.block].content
        {
            if nav == Navigation::Cancel {
                let original = self.edit.take().unwrap().original;
                let value = &mut table.cells[at.cell.0][at.cell.1];
                changed |= *value != original;
                *value = original;
            } else if let Some(cell) = next_cell(table, at.cell, nav) {
                action = Some(Action::Edit(Location { cell, ..at }, false));
                self.reveal = true;
            } else {
                self.commit_edit(blocks);
            }
            ui.memory_mut(|mem| mem.request_focus(grid_id));
        }
        if blurred && action.is_none() && navigation.is_none() {
            self.commit_edit(blocks);
            ui.ctx().request_repaint();
        }
        if let Some(action) = drop.map(|(_, action)| action).or(action) {
            if let Action::Copy(at) = action {
                self.commit_edit(blocks);
                self.copy(blocks, at, ui.ctx());
                ui.memory_mut(|mem| mem.request_focus(grid_id));
                ui.ctx().request_repaint();
                return (Some(at.block), changed);
            }
            let (block, edited) = self.apply(blocks, action);
            if self.edit.is_none() {
                ui.memory_mut(|mem| mem.request_focus(grid_id));
            }
            return (Some(block), changed || edited);
        }
        (None, changed)
    }

    fn apply(&mut self, blocks: &mut [Block], action: Action) -> (usize, bool) {
        self.commit_edit(blocks);
        let block = match action {
            Action::Edit(at, _)
            | Action::Select(at, _)
            | Action::Split(at, _)
            | Action::Copy(at)
            | Action::Paste(at)
            | Action::Restore(at, _) => at.block,
            Action::Insert(block, ..) | Action::Reorder(block, ..) | Action::Merge(block) => block,
        };
        let Content::Table(table, _) = &mut blocks[block].content else {
            return (block, false);
        };
        let old = self
            .active
            .filter(|at| at.block == block)
            .unwrap_or(Location {
                block,
                page: 0,
                fragment: 0,
                cell: (0, 0),
            });
        self.error = None;
        if let Action::Select(at, extend) = action {
            if extend && self.active.is_some_and(|old| old.block == at.block) {
                self.active = Some(at);
            } else {
                self.select_without_edit(at);
            }
            self.reveal = self.range_drag.is_none();
            return (block, false);
        }
        if let Action::Edit(at, extend) = action {
            self.activate(at, table, extend);
            return (block, false);
        }
        let before = Snapshot::new(
            table,
            old,
            self.active
                .filter(|at| at.block == block)
                .map_or(old.cell, |_| self.anchor),
        );
        if let Action::Restore(_, redo) = action {
            if let Some(previous) = self.history.restore(before, redo) {
                *table = previous.table;
                self.select_without_edit(previous.active);
                self.anchor = previous.anchor;
                self.reveal = true;
                return (block, true);
            }
            return (block, false);
        }
        let result = match action {
            Action::Insert(_, axis, gap) => table
                .insert(axis, gap)
                .then(|| table.span(axis.with(old.cell, gap)).first)
                .ok_or("This table has reached its row or column limit."),
            Action::Reorder(_, axis, from, gap) => match table.reorder(axis, from, gap) {
                Ok(true) => Ok(table
                    .span(axis.with(old.cell, gap - usize::from(gap > from)))
                    .first),
                Ok(false) => return (block, false),
                Err(error) => Err(error),
            },
            Action::Merge(_) => self
                .selection(table, block)
                .filter(|&span| table.merge(span))
                .map(|span| span.first)
                .ok_or("Split existing merges before merging this range."),
            Action::Split(at, axis) => {
                let split = match axis {
                    Some(axis) => table.split_single(axis, at.cell),
                    None => table.split(at.cell),
                };
                split
                    .then_some(at.cell)
                    .ok_or("This table has reached its row or column limit.")
            }
            _ => {
                unreachable!("clipboard and navigation actions are handled before applying changes")
            }
        };
        match result {
            Ok(cell) => {
                self.history.record(before);
                self.select_without_edit(Location { cell, ..old });
                if matches!(action, Action::Insert(..)) {
                    self.activate(Location { cell, ..old }, table, false);
                    self.reveal = true;
                }
                (block, true)
            }
            Err(error) => {
                self.error = Some(error.into());
                (block, false)
            }
        }
    }

    fn paste(&mut self, blocks: &mut [Block], at: Location, text: &str) -> bool {
        self.commit_edit(blocks);
        let Content::Table(table, _) = &mut blocks[at.block].content else {
            return false;
        };
        let current = self.active.filter(|active| active.block == at.block);
        let range = self
            .selection(table, at.block)
            .filter(|range| range.intersects(table.span(at.cell)));
        let target = range.map_or(at.cell, |range| range.first);
        let before = Snapshot::new(
            table,
            current.unwrap_or(at),
            range.map_or(at.cell, |_| self.anchor),
        );
        match table.paste_grid(target, text) {
            Ok(range) => {
                self.history.record(before);
                self.select_without_edit(Location {
                    cell: range.last,
                    ..at
                });
                self.anchor = range.first;
                self.reveal = true;
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error.to_owned());
                false
            }
        }
    }

    fn copy(&self, blocks: &[Block], at: Location, ctx: &egui::Context) {
        if let Content::Table(table, _) = &blocks[at.block].content {
            let cell = table.span(at.cell);
            let range = self
                .selection(table, at.block)
                .filter(|range| range.intersects(cell))
                .unwrap_or(cell);
            ctx.copy_text(table.copy_grid(range));
        }
    }

    fn can_restore(&self, table: &Table, at: Location, redo: bool) -> bool {
        let pending = self
            .active
            .filter(|active| active.block == at.block)
            .zip(self.edit.as_ref())
            .is_some_and(|(active, edit)| {
                table.cells[active.cell.0][active.cell.1] != edit.original
            });
        (!redo && pending)
            || (!pending
                && self
                    .history
                    .stack(redo)
                    .iter()
                    .any(|snap| snap.active.block == at.block))
    }

    fn select_without_edit(&mut self, at: Location) {
        self.active = Some(at);
        self.anchor = at.cell;
        self.edit = None;
    }

    fn cell_menu(
        &self,
        ui: &mut egui::Ui,
        table: &Table,
        at: Location,
        range: Option<Span>,
    ) -> Option<Action> {
        if let Some(range) = range {
            ui.label(if range.first == range.last {
                label(range.first)
            } else {
                format!("{}:{}", label(range.first), label(range.last))
            });
        }
        for (title, picked) in [
            ("Copy range", Action::Copy(at)),
            ("Paste range", Action::Paste(at)),
            ("Undo table change", Action::Restore(at, false)),
            ("Redo table change", Action::Restore(at, true)),
        ] {
            let enabled = match picked {
                Action::Restore(_, redo) => self.can_restore(table, at, redo),
                _ => true,
            };
            if ui.add_enabled(enabled, egui::Button::new(title)).clicked() {
                ui.close();
                return Some(picked);
            }
        }
        ui.separator();
        let mut action = None;
        let span = table.span(at.cell);
        if ui
            .add_enabled(
                range.is_some_and(|range| range.first != range.last && range != span),
                egui::Button::new("Merge cells"),
            )
            .on_disabled_hover_text("Drag or Shift-click to select a range")
            .clicked()
        {
            action = Some(Action::Merge(at.block));
            ui.close();
        }
        if span.first != span.last {
            if ui.button("Split cell").clicked() {
                action = Some(Action::Split(at, None));
                ui.close();
            }
        } else {
            ui.menu_button("Split cell", |ui| {
                for (name, axis) in [
                    ("Side by side", Axis::Column),
                    ("Top and bottom", Axis::Row),
                ] {
                    if ui.button(name).clicked() {
                        action = Some(Action::Split(at, Some(axis)));
                        ui.close();
                    }
                }
            });
        }
        action
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

fn cell_rect(cell: &TableCell, project: impl Fn(f64, f64) -> Pos2) -> Rect {
    Rect::from_two_pos(
        project(cell.x, cell.y),
        project(cell.x + cell.w, cell.y + cell.h),
    )
}

fn cell_at(
    pages: &[PreviewPage],
    clip: Rect,
    zoom: f32,
    screen_rect: impl Fn(usize) -> Rect,
    pos: Pos2,
    block: Option<usize>,
) -> Option<Location> {
    if !clip.contains(pos) {
        return None;
    }
    for (page, layout) in pages.iter().enumerate() {
        let paper = screen_rect(page);
        if !paper.contains(pos) {
            continue;
        }
        let project =
            |x: f64, y: f64| paper.left_bottom() + egui::vec2(x as f32 * zoom, -y as f32 * zoom);
        if let Some(cell) = layout.cells.iter().find(|cell| {
            block.is_none_or(|block| block == cell.block) && cell_rect(cell, project).contains(pos)
        }) {
            return Some(Location {
                page,
                fragment: cell.fragment,
                block: cell.block,
                cell: cell.cell,
            });
        }
    }
    None
}

fn over_tracks(at: Location, pos: Pos2, blocks: &[Block], viewport: &PageViewport<'_>) -> bool {
    let PageViewport {
        pages,
        clip,
        zoom,
        screen_rect,
    } = *viewport;
    let Content::Table(table, _) = &blocks[at.block].content else {
        return false;
    };
    let paper = screen_rect(at.page);
    let part = &pages[at.page].tables[at.fragment];
    let tracks = Tracks::new(part, table, clip, |x, y| {
        paper.left_bottom() + egui::vec2(x as f32 * zoom, -y as f32 * zoom)
    });
    tracks.menu.contains(pos) || tracks.items.iter().any(|track| track.rect.contains(pos))
}

fn table_keys(
    ui: &egui::Ui,
    table: &Table,
    at: Location,
    editing: bool,
) -> (Option<Action>, Option<String>) {
    use egui::{Event, Key, Modifiers};
    ui.input_mut(|input| {
        if input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || input.consume_key(Modifiers::COMMAND, Key::Y)
        {
            return (Some(Action::Restore(at, true)), None);
        }
        if input.consume_key(Modifiers::COMMAND, Key::Z) {
            return (Some(Action::Restore(at, false)), None);
        }
        if editing {
            return (None, None);
        }
        if let Some(index) = input
            .events
            .iter()
            .position(|event| matches!(event, Event::Copy | Event::Paste(_)))
        {
            return match input.events.remove(index) {
                Event::Copy => (Some(Action::Copy(at)), None),
                Event::Paste(text) => (None, Some(text)),
                _ => unreachable!(),
            };
        }
        for key in [
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
        ] {
            let extend = input.consume_key(Modifiers::SHIFT, key);
            if extend || input.consume_key(Modifiers::NONE, key) {
                return (
                    neighbor(table, at.cell, key)
                        .map(|cell| Action::Select(Location { cell, ..at }, extend)),
                    None,
                );
            }
        }
        if input.consume_key(Modifiers::NONE, Key::Enter)
            || input.consume_key(Modifiers::NONE, Key::F2)
        {
            return (Some(Action::Edit(at, false)), None);
        }
        if input.consume_key(Modifiers::NONE, Key::Escape) {
            return (Some(Action::Select(at, false)), None);
        }
        (None, None)
    })
}

fn neighbor(table: &Table, cell: Cell, key: egui::Key) -> Option<Cell> {
    use egui::Key;
    let span = table.span(cell);
    let target = match key {
        Key::ArrowLeft => (cell.0, cell.1.checked_sub(1)?),
        Key::ArrowRight => (
            cell.0,
            (span.last.1 + 1 < table.columns()).then_some(span.last.1 + 1)?,
        ),
        Key::ArrowUp => (cell.0.checked_sub(1)?, cell.1),
        Key::ArrowDown => (
            (span.last.0 + 1 < table.rows()).then_some(span.last.0 + 1)?,
            cell.1,
        ),
        _ => return None,
    };
    Some(table.span(target).first)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Navigation {
    Across(bool),
    Down(bool),
    Cancel,
}

fn next_cell(table: &Table, cell: Cell, nav: Navigation) -> Option<Cell> {
    let span = table.span(cell);
    let rows = table.rows();
    let columns = table.columns();
    let next = match nav {
        Navigation::Across(back) => {
            let offset = cell.0 * columns + cell.1;
            let coords = |index| (index / columns, index % columns);
            let visible = |at: &Cell| table.span(*at).first == *at;
            return if back {
                (0..offset).rev().map(coords).find(visible)
            } else {
                (offset + 1..rows * columns).map(coords).find(visible)
            };
        }
        Navigation::Down(false) => {
            let row =
                (span.last.0 + 1..rows).find(|&row| table.span((row, cell.1)).first.0 == row)?;
            (row, cell.1)
        }
        Navigation::Down(true) => (cell.0.checked_sub(1)?, cell.1),
        Navigation::Cancel => return None,
    };
    Some(table.span(next).first)
}

struct CellEdit {
    response: egui::Response,
    changed: bool,
    navigation: Option<Navigation>,
    paste: Option<String>,
}

fn edit_cell(
    ui: &mut egui::Ui,
    clip: Rect,
    rect: Rect,
    zoom: f32,
    id: Id,
    edit: &mut Edit,
    value: &mut String,
) -> CellEdit {
    let filter = egui::EventFilter {
        tab: true,
        escape: true,
        horizontal_arrows: true,
        vertical_arrows: true,
    };
    if std::mem::take(&mut edit.focus) {
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::select_all_str(value)));
        state.store(ui.ctx(), id);
        ui.memory_mut(|mem| {
            mem.request_focus(id);
            mem.set_focus_lock_filter(id, filter);
        });
    }
    let focused = ui.memory(|mem| mem.has_focus(id));
    let paste =
        if focused {
            ui.input_mut(|i| {
                let index = i.events.iter().position(|event| matches!(event,
                egui::Event::Paste(text) if text.contains('\t') || text.lines().nth(1).is_some()
                    || (text.len() >= 2 && text.starts_with('"') && text.ends_with('"'))
            ))?;
                match i.events.remove(index) {
                    egui::Event::Paste(text) => Some(text),
                    _ => unreachable!(),
                }
            })
        } else {
            None
        };
    let navigation = if focused {
        use egui::{Key, Modifiers};
        ui.input_mut(|i| {
            for (key, go) in [
                (Key::Tab, Navigation::Across as fn(bool) -> Navigation),
                (Key::Enter, Navigation::Down),
            ] {
                if i.consume_key(Modifiers::SHIFT, key) {
                    return Some(go(true));
                }
                if i.consume_key(Modifiers::NONE, key) {
                    return Some(go(false));
                }
            }
            i.consume_key(Modifiers::NONE, Key::Escape)
                .then_some(Navigation::Cancel)
        })
    } else {
        None
    };
    let font = egui::FontId::proportional(
        (12.0 * zoom)
            .clamp(10.0, (rect.height() - 2.0).max(10.0))
            .min(26.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.shrink_clip_rect(clip.intersect(rect));
    let response = child.put(
        rect,
        egui::TextEdit::singleline(value)
            .id(id)
            .desired_width((rect.width() - 2.0).max(1.0))
            .margin(egui::Margin::symmetric(2, 0))
            .min_size(rect.size())
            .background_color(Color32::WHITE)
            .text_color(Color32::from_rgb(23, 36, 59))
            .font(font)
            .event_filter(filter)
            .char_limit(MAX_CELL),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Table cell editor")
    });
    let changed = response.changed();
    CellEdit {
        response,
        changed,
        navigation,
        paste,
    }
}

struct Track {
    axis: Axis,
    index: usize,
    rect: Rect,
    gap: bool,
    enabled: bool,
}

impl Track {
    fn show(&self, ui: &mut egui::Ui, clip: Rect) -> egui::Response {
        let (name, handle) = match self.axis {
            Axis::Row => ("row", (self.index + 1).to_string()),
            Axis::Column => (
                "column",
                label((0, self.index)).trim_end_matches('1').to_owned(),
            ),
        };
        let text = if self.gap {
            format!("Insert {name} at position {}", self.index + 1)
        } else {
            format!("Drag {name} {handle}")
        };
        let sense = if self.gap {
            Sense::click()
        } else {
            Sense::drag()
        };
        let response = ui
            .add_enabled_ui(self.enabled, |ui| {
                ui.interact(
                    self.rect.intersect(clip),
                    ui.make_persistent_id((&text, self.index)),
                    sense,
                )
            })
            .inner;
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, self.enabled, &text));
        control(
            ui,
            self.rect,
            if self.gap { "+" } else { &handle },
            response.hovered(),
            self.gap,
        );
        response.on_hover_text(text).on_hover_cursor(if self.gap {
            egui::CursorIcon::PointingHand
        } else {
            egui::CursorIcon::Grab
        })
    }
}

fn control(ui: &egui::Ui, rect: Rect, text: &str, hovered: bool, bubble: bool) {
    let color = if hovered {
        Color32::from_rgb(38, 113, 221)
    } else {
        Color32::from_rgb(233, 241, 253)
    };
    let ink = if hovered {
        Color32::WHITE
    } else {
        Color32::from_rgb(32, 68, 126)
    };
    let painter = ui.painter_at(rect);
    if bubble {
        painter.circle_filled(
            rect.center(),
            (rect.width().min(rect.height()) / 2.0).max(0.5),
            color,
        );
    } else {
        painter.rect_filled(rect, 3.0, color);
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(10.0),
        ink,
    );
}

struct Tracks {
    bounds: Rect,
    items: Vec<Track>,
    menu: Rect,
}

impl Tracks {
    fn new(
        part: &TableFragment,
        table: &Table,
        clip: Rect,
        project: impl Fn(f64, f64) -> Pos2,
    ) -> Self {
        let columns = table.columns();
        let top = part.rows[0].top;
        let bottom = part.rows.last().unwrap().bottom;
        let bounds = Rect::from_two_pos(project(part.x, top), project(part.x + part.width, bottom));
        // In narrow margins keep the controls inside the viewport. The rails
        // are independent so a bubble and a handle never share a hit box.
        let row_axis = (bounds.left() - 21.0).max(clip.left() + 6.5);
        let col_axis = (bounds.top() - 21.0).max(clip.top() + 6.5);
        let menu_x = (bounds.right() + 12.0).clamp(
            clip.left() + 9.0,
            (clip.right() - 9.0).max(clip.left() + 9.0),
        );
        let menu =
            Rect::from_center_size(egui::pos2(menu_x, col_axis + 12.5), egui::vec2(18.0, 12.0));
        let column_width = bounds.width() / columns as f32;
        let mut items = Vec::new();
        for index in 0..=columns {
            let x = bounds.left() + column_width * index as f32;
            let gap = Rect::from_center_size(
                egui::pos2(x, col_axis),
                egui::vec2((column_width - 1.0).clamp(1.0, 12.0), 12.0),
            );
            items.push(Track {
                axis: Axis::Column,
                index,
                rect: gap,
                gap: true,
                enabled: columns < MAX_COLUMNS,
            });
            if index < columns {
                let handle = Rect::from_center_size(
                    egui::pos2(x + column_width / 2.0, col_axis + 12.5),
                    egui::vec2((column_width - 1.0).clamp(1.0, 22.0), 11.0),
                );
                items.push(Track {
                    axis: Axis::Column,
                    index,
                    rect: handle,
                    gap: false,
                    enabled: true,
                });
            }
        }
        let mut last = None;
        for row in part.rows.iter().filter(|row| !row.repeated) {
            let y = project(part.x, row.top).y;
            let bottom = project(part.x, row.bottom).y;
            let row_height = (bottom - y).max(1.0);
            let gap = Rect::from_center_size(
                egui::pos2(row_axis, y),
                egui::vec2(12.0, (row_height - 1.0).clamp(1.0, 12.0)),
            );
            let handle = Rect::from_center_size(
                egui::pos2(row_axis + 12.5, (y + bottom) / 2.0),
                egui::vec2(11.0, (row_height - 1.0).clamp(1.0, 15.0)),
            );
            items.push(Track {
                axis: Axis::Row,
                index: row.index,
                rect: gap,
                gap: true,
                enabled: table.rows() < MAX_ROWS,
            });
            items.push(Track {
                axis: Axis::Row,
                index: row.index,
                rect: handle,
                gap: false,
                enabled: true,
            });
            last = Some((row.index + 1, bottom, gap.height()));
        }
        if let Some((index, y, height)) = last {
            items.push(Track {
                axis: Axis::Row,
                index,
                rect: Rect::from_center_size(egui::pos2(row_axis, y), egui::vec2(12.0, height)),
                gap: true,
                enabled: table.rows() < MAX_ROWS,
            });
        }
        Self {
            bounds,
            items,
            menu,
        }
    }

    fn nearest_gap(&self, axis: Axis, pos: Pos2) -> Option<&Track> {
        let coordinate = |point: Pos2| match axis {
            Axis::Row => point.y,
            Axis::Column => point.x,
        };
        self.items
            .iter()
            .filter(|track| track.gap && track.axis == axis)
            .min_by(|a, b| {
                (coordinate(a.rect.center()) - coordinate(pos))
                    .abs()
                    .total_cmp(&(coordinate(b.rect.center()) - coordinate(pos)).abs())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_follows_moved_tables_and_commits_pending_cell_values() {
        let original = Table::from("2\t=A1*2");
        let mut blocks = vec![
            Block::new(Content::Table(original.clone(), false)),
            Block::text("Paragraph".into()),
        ];
        let mut surface = TableSurface::default();
        surface.start(0, &original);
        let Content::Table(table, _) = &mut blocks[0].content else {
            panic!()
        };
        table.cells[0][0] = "9".into();
        assert_eq!(
            surface.apply(&mut blocks, Action::Insert(0, Axis::Column, 0)),
            (0, true)
        );
        surface.clear(&blocks);
        blocks.swap(0, 1);
        surface.remap_history(|old| Some(1 - old));
        let at = Location {
            page: 0,
            fragment: 0,
            block: 1,
            cell: (0, 0),
        };
        assert_eq!(
            surface.apply(&mut blocks, Action::Restore(at, false)),
            (1, true)
        );
        let Content::Table(restored, _) = &blocks[1].content else {
            panic!()
        };
        assert_eq!(restored.displayed((0, 1)), "18");
        assert_eq!(
            surface.apply(&mut blocks, Action::Restore(at, false)),
            (1, true)
        );
        let Content::Table(restored, _) = &blocks[1].content else {
            panic!()
        };
        assert_eq!(restored, &original);
        assert_eq!(
            surface.apply(&mut blocks, Action::Restore(at, true)),
            (1, true)
        );
        assert_eq!(
            surface.apply(&mut blocks, Action::Restore(at, true)),
            (1, true)
        );
        let Content::Table(restored, _) = &blocks[1].content else {
            panic!()
        };
        assert_eq!(restored.cells[0][2], "=B1*2");
    }

    #[test]
    fn tab_and_enter_do_not_loop_back_into_a_vertically_merged_cell() {
        let mut table = Table::from("A\tB\nC\tD\nE\tF");
        assert!(table.merge(Span::between((0, 0), (1, 0))));
        assert_eq!(
            next_cell(&table, (0, 1), Navigation::Across(false)),
            Some((1, 1))
        );
        assert_eq!(
            next_cell(&table, (1, 1), Navigation::Across(true)),
            Some((0, 1))
        );
        assert_eq!(
            next_cell(&table, (0, 0), Navigation::Down(false)),
            Some((2, 0))
        );
    }
}
