//! Selection and editing for text laid out on the PDF surface.

use std::ops::Range;

use eframe::egui::{self, Event, Key, Modifiers, Pos2, Rect};

use super::flow::{PreviewPage, TextLine};

use super::blocks::MAX_TEXT;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Caret {
    pub byte: usize,
    // A soft wrap has two positions for the same byte boundary.
    pub upstream: bool,
}

#[derive(Default)]
pub(super) struct SurfaceText {
    pub caret: Caret,
    anchor: Caret,
    preferred_x: Option<f64>,
    preedit: String,
    undo: egui::util::undoer::Undoer<(Caret, String)>,
}

impl SurfaceText {
    pub fn place(&mut self, caret: Caret, extend: bool) {
        self.preferred_x = None;
        self.preedit.clear();
        self.caret = caret;
        if !extend {
            self.anchor = caret;
        }
    }

    fn selection(&self) -> Range<usize> {
        self.caret.byte.min(self.anchor.byte)..self.caret.byte.max(self.anchor.byte)
    }

    pub fn select_word(&mut self, text: &str) {
        let index = self.caret.byte;
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let kind = text[index..]
            .chars()
            .next()
            .map(is_word)
            .or_else(|| text[..index].chars().next_back().map(is_word));
        if let Some(kind) = kind {
            let start = text[..index]
                .char_indices()
                .rev()
                .take_while(|&(_, ch)| is_word(ch) == kind)
                .last()
                .map_or(index, |(i, _)| i);
            let end = text[index..]
                .char_indices()
                .find(|&(_, ch)| is_word(ch) != kind)
                .map_or(text.len(), |(i, _)| index + i);
            self.place(
                Caret {
                    byte: start,
                    upstream: false,
                },
                false,
            );
            self.place(
                Caret {
                    byte: end,
                    upstream: true,
                },
                true,
            );
        }
    }

    pub fn at(line: &TextLine, x: f64) -> Caret {
        let byte = line.nearest(x);
        Caret {
            byte,
            upstream: byte != line.stops[0].0 && byte == line.stops.last().unwrap().0,
        }
    }

    fn current_line(&self, lines: &[&TextLine]) -> usize {
        let byte = self.caret.byte;
        if self.caret.upstream
            && let Some(index) = lines
                .iter()
                .position(|line| line.stops.last().unwrap().0 == byte)
        {
            return index;
        }
        lines
            .partition_point(|line| line.stops[0].0 <= byte)
            .saturating_sub(1)
    }

    pub fn caret_line(&self, pages: &[PreviewPage], block: usize) -> Option<(usize, usize)> {
        let mut last = None;
        for (page, layout) in pages.iter().enumerate() {
            for (row, line) in layout
                .text
                .iter()
                .enumerate()
                .filter(|(_, line)| line.block == block)
            {
                if line.stops[0].0 > self.caret.byte {
                    return last;
                }
                last = Some((page, row));
                if self.caret.upstream && line.stops.last().unwrap().0 == self.caret.byte {
                    return last;
                }
            }
        }
        last
    }

    fn move_key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        text: &str,
        pages: &[PreviewPage],
        block: usize,
    ) {
        let jump_word = modifiers.alt || (modifiers.ctrl && !modifiers.mac_cmd);
        let range = self.selection();
        let cursor = self.caret.byte;
        let lines: Vec<_> = pages
            .iter()
            .flat_map(|p| &p.text)
            .filter(|line| line.block == block)
            .collect();
        let current = self.current_line(&lines);
        let line = lines.get(current).copied();
        let to = match key {
            Key::ArrowLeft if modifiers.mac_cmd => line.map_or(0, |l| l.stops[0].0),
            Key::ArrowRight if modifiers.mac_cmd => {
                line.map_or(text.len(), |l| l.stops.last().unwrap().0)
            }
            Key::ArrowLeft if !modifiers.shift && !range.is_empty() => range.start,
            Key::ArrowRight if !modifiers.shift && !range.is_empty() => range.end,
            Key::ArrowLeft => left(text, cursor, jump_word),
            Key::ArrowRight => right(text, cursor, jump_word),
            Key::Home if modifiers.command => 0,
            Key::End if modifiers.command => text.len(),
            Key::Home => line.map_or(0, |l| l.stops[0].0),
            Key::End => line.map_or(text.len(), |l| l.stops.last().unwrap().0),
            Key::ArrowUp if modifiers.mac_cmd => 0,
            Key::ArrowDown if modifiers.mac_cmd => text.len(),
            Key::ArrowUp | Key::ArrowDown => {
                let Some(line) = line else { return };
                let index = if key == Key::ArrowUp {
                    current.checked_sub(1)
                } else {
                    Some(current + 1)
                };
                let Some(next) = index.and_then(|i| lines.get(i)) else {
                    return;
                };
                let x = self
                    .preferred_x
                    .unwrap_or(line.x_at(cursor) - line.stops[0].1);
                let to = Self::at(next, next.stops[0].1 + x);
                self.place(to, modifiers.shift);
                self.preferred_x = Some(x);
                return;
            }
            _ => return,
        };
        let upstream = matches!(key, Key::End | Key::ArrowRight)
            && line.is_some_and(|l| l.stops.last().unwrap().0 == to);
        self.place(Caret { byte: to, upstream }, modifiers.shift);
    }

    fn replace(&mut self, text: &mut String, span: Range<usize>, replacement: &str) -> bool {
        let allowed = MAX_TEXT
            .saturating_sub(text[..span.start].chars().count() + text[span.end..].chars().count());
        let end = replacement
            .char_indices()
            .nth(allowed)
            .map_or(replacement.len(), |(i, _)| i);
        let replacement = &replacement[..end];
        if &text[span.clone()] == replacement {
            return false;
        }
        let cursor = span.start + replacement.len();
        text.replace_range(span, replacement);
        self.place(
            Caret {
                byte: cursor,
                upstream: false,
            },
            false,
        );
        true
    }

    pub fn input(
        &mut self,
        ui: &egui::Ui,
        id: egui::Id,
        text: &mut String,
        pages: &[PreviewPage],
        block: usize,
    ) -> (bool, bool) {
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        let (time, events) = ui.input(|i| (i.time, i.filtered_events(&filter)));
        let state = (self.caret, text.clone());
        self.undo.feed_state(time, &state);
        let mut changed = false;
        for event in events {
            let selection = self.selection();
            changed |= match event {
                Event::Copy | Event::Cut if !selection.is_empty() => {
                    ui.ctx().copy_text(text[selection.clone()].to_owned());
                    event == Event::Cut && self.replace(text, selection, "")
                }
                Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                    self.preedit = text;
                    false
                }
                Event::Text(value)
                | Event::Paste(value)
                | Event::Ime(egui::ImeEvent::Commit(value)) => {
                    self.preedit.clear();
                    // Eliminate control bytes that cannot be printed. Tabs and line breaks are layout.
                    let value: String = value
                        .chars()
                        .filter(|&ch| !ch.is_control() || matches!(ch, '\t' | '\r' | '\n'))
                        .collect();
                    self.replace(text, selection, &value)
                }
                Event::Ime(egui::ImeEvent::DeleteSurrounding {
                    before_chars,
                    after_chars,
                }) => {
                    let first = text[..selection.start]
                        .char_indices()
                        .rev()
                        .nth(before_chars.saturating_sub(1))
                        .map_or(0, |(i, _)| i);
                    let last = text[selection.end..]
                        .char_indices()
                        .nth(after_chars)
                        .map_or(text.len(), |(i, _)| selection.end + i);
                    self.replace(
                        text,
                        if before_chars == 0 {
                            selection.start
                        } else {
                            first
                        }..last,
                        "",
                    )
                }
                Event::Key {
                    key: Key::A,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.command => {
                    self.place(Caret::default(), false);
                    self.place(
                        Caret {
                            byte: text.len(),
                            upstream: false,
                        },
                        true,
                    );
                    false
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.command && matches!(key, Key::Z | Key::Y) => {
                    let current = (self.caret, text.clone());
                    let restored = if modifiers.shift || key == Key::Y {
                        self.undo.redo(&current)
                    } else {
                        self.undo.undo(&current)
                    };
                    if let Some((caret, previous)) = restored.cloned() {
                        *text = previous;
                        self.place(caret, false);
                        true
                    } else {
                        false
                    }
                }
                Event::Key {
                    key: Key::Enter,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.command => self.replace(text, selection, "\n"),
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if matches!(key, Key::Backspace | Key::Delete) => {
                    let jump_word = modifiers.alt || (modifiers.ctrl && !modifiers.mac_cmd);
                    let span = if !selection.is_empty() {
                        selection
                    } else if key == Key::Backspace {
                        left(text, selection.start, jump_word)..selection.start
                    } else {
                        selection.end..right(text, selection.end, jump_word)
                    };
                    self.replace(text, span, "")
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !changed => {
                    self.move_key(key, modifiers, text, pages, block);
                    false
                }
                _ => false,
            };
        }
        (changed, changed || self.caret != state.0)
    }

    pub fn paint_line(
        &self,
        painter: &egui::Painter,
        line: &TextLine,
        caret: bool,
        project: impl Fn(f64, f64) -> Pos2,
    ) {
        let selection = self.selection();
        let first = line.stops[0].0;
        let last = line.stops.last().unwrap().0;
        if !selection.is_empty() && selection.start <= last && selection.end > first {
            let left = project(line.x_at(selection.start.max(first)), line.top);
            let end = project(line.x_at(selection.end.min(last)), line.bottom);
            let end = Pos2::new(end.x.max(left.x + 1.5), end.y);
            painter.rect_filled(
                Rect::from_two_pos(left, end).shrink2(egui::vec2(0.0, 1.0)),
                0.0,
                egui::Color32::from_rgb(193, 221, 252),
            );
        }
        if caret {
            let x = line.x_at(self.caret.byte);
            let top = project(x, line.top);
            let bottom = project(x, line.bottom);
            let color = egui::Color32::from_rgb(20, 75, 165);
            painter.line_segment([top, bottom], egui::Stroke::new(1.4, color));
            if !self.preedit.is_empty() {
                painter.text(
                    bottom,
                    egui::Align2::LEFT_BOTTOM,
                    &self.preedit,
                    egui::FontId::proportional((bottom.y - top.y).max(11.0)),
                    color,
                );
            }
        }
    }
}

fn left(text: &str, pos: usize, word: bool) -> usize {
    let prefix = &text[..pos];
    if word {
        let prefix = prefix.trim_end_matches(|ch: char| !ch.is_alphanumeric() && ch != '_');
        prefix
            .trim_end_matches(|ch: char| ch.is_alphanumeric() || ch == '_')
            .len()
    } else if prefix.ends_with("\r\n") {
        pos - 2
    } else {
        prefix.char_indices().next_back().map_or(0, |(i, _)| i)
    }
}

fn right(text: &str, pos: usize, word: bool) -> usize {
    let suffix = &text[pos..];
    if word {
        let suffix = suffix
            .trim_start_matches(|ch: char| !ch.is_alphanumeric() && ch != '_')
            .trim_start_matches(|ch: char| ch.is_alphanumeric() || ch == '_');
        text.len() - suffix.len()
    } else if suffix.starts_with("\r\n") {
        pos + 2
    } else {
        suffix
            .char_indices()
            .nth(1)
            .map_or(text.len(), |(i, _)| pos + i)
    }
}
