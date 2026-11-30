//! Editable table data, formulas, and structural edits.

use std::collections::{HashMap, HashSet};

use atelier_syntax::{Dict, Object, PdfString};

pub(super) const MAX_ROWS: usize = 500;
pub(super) const MAX_COLUMNS: usize = 12;
pub(super) const MAX_CELL: usize = 2_000;

pub(super) type Cell = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub first: Cell,
    pub last: Cell,
}

impl Span {
    pub(super) fn between(a: Cell, b: Cell) -> Self {
        Self {
            first: (a.0.min(b.0), a.1.min(b.1)),
            last: (a.0.max(b.0), a.1.max(b.1)),
        }
    }

    fn contains(self, at: Cell) -> bool {
        (self.first.0..=self.last.0).contains(&at.0) && (self.first.1..=self.last.1).contains(&at.1)
    }

    pub(super) fn intersects(self, other: Self) -> bool {
        self.first.0 <= other.last.0
            && other.first.0 <= self.last.0
            && self.first.1 <= other.last.1
            && other.first.1 <= self.last.1
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Table {
    pub cells: Vec<Vec<String>>,
    pub spans: Vec<Span>,
}

impl From<&str> for Table {
    fn from(text: &str) -> Self {
        let mut cells: Vec<Vec<String>> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .take(MAX_ROWS)
            .map(|line| {
                line.split(if line.contains('\t') { '\t' } else { ',' })
                    .take(MAX_COLUMNS)
                    .map(|cell| cell.trim().chars().take(MAX_CELL).collect())
                    .collect()
            })
            .collect();
        if cells.is_empty() {
            cells.push(vec![String::new()]);
        }
        let columns = cells.iter().map(Vec::len).max().unwrap_or(1);
        for row in &mut cells {
            row.resize(columns, String::new());
        }
        Self {
            cells,
            spans: Vec::new(),
        }
    }
}

impl From<String> for Table {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
    Row,
    Column,
}

impl Axis {
    fn index(self, cell: Cell) -> usize {
        match self {
            Self::Row => cell.0,
            Self::Column => cell.1,
        }
    }
    pub(super) fn with(self, cell: Cell, value: usize) -> Cell {
        match self {
            Self::Row => (value, cell.1),
            Self::Column => (cell.0, value),
        }
    }
}

impl Table {
    pub fn rows(&self) -> usize {
        self.cells.len()
    }
    pub fn columns(&self) -> usize {
        self.cells[0].len()
    }

    pub(super) fn paste_grid(&mut self, at: Cell, text: &str) -> Result<Span, &'static str> {
        let grid = read_grid(text, MAX_ROWS - at.0, MAX_COLUMNS - at.1)?;
        let columns = grid.iter().map(Vec::len).max().unwrap();
        let range = Span {
            first: at,
            last: (at.0 + grid.len() - 1, at.1 + columns - 1),
        };
        if self.spans.iter().any(|span| span.intersects(range)) {
            return Err("Split the merged cells before pasting into this range.");
        }
        let width = self.columns().max(range.last.1 + 1);
        self.cells
            .resize_with(self.rows().max(range.last.0 + 1), Vec::new);
        for row in &mut self.cells {
            row.resize_with(width, String::new);
        }
        for (row, cells) in grid.into_iter().enumerate() {
            for (column, text) in cells.into_iter().enumerate() {
                self.cells[at.0 + row][at.1 + column] = text;
            }
        }
        Ok(range)
    }

    /// A selection that touches a merge includes its entire footprint.
    pub(super) fn range(&self, a: Cell, b: Cell) -> Span {
        let mut range = Span::between(a, b);
        loop {
            let before = range;
            for span in &self.spans {
                if span.intersects(range) {
                    range.first = (
                        range.first.0.min(span.first.0),
                        range.first.1.min(span.first.1),
                    );
                    range.last = (range.last.0.max(span.last.0), range.last.1.max(span.last.1));
                }
            }
            if before == range {
                return range;
            }
        }
    }

    pub(super) fn copy_grid(&self, range: Span) -> String {
        let mut text = String::new();
        for row in range.first.0..=range.last.0 {
            if row != range.first.0 {
                text.push('\n');
            }
            for col in range.first.1..=range.last.1 {
                if col != range.first.1 {
                    text.push('\t');
                }
                let value = if self.span((row, col)).first == (row, col) {
                    self.cells[row][col].as_str()
                } else {
                    ""
                };
                if value.is_empty() || value.contains(['\r', '\n', '\t', '"']) {
                    text.push('"');
                    for ch in value.chars() {
                        if ch == '"' {
                            text.push('"');
                        }
                        text.push(ch);
                    }
                    text.push('"');
                } else {
                    text.push_str(value);
                }
            }
        }
        text
    }

    pub fn span(&self, cell: Cell) -> Span {
        self.spans
            .iter()
            .copied()
            .find(|s| s.contains(cell))
            .unwrap_or(Span {
                first: cell,
                last: cell,
            })
    }

    pub fn object(&self) -> Object {
        let mut dict = Dict::new();
        dict.insert(
            "Cells",
            Object::Array(
                self.cells
                    .iter()
                    .map(|row| {
                        Object::Array(
                            row.iter()
                                .map(|value| Object::String(PdfString::from_text(value)))
                                .collect(),
                        )
                    })
                    .collect(),
            ),
        );
        dict.insert(
            "Spans",
            Object::Array(
                self.spans
                    .iter()
                    .map(|span| {
                        Object::Array(
                            [span.first.0, span.first.1, span.last.0, span.last.1]
                                .into_iter()
                                .map(|v| Object::Integer(v as i64))
                                .collect(),
                        )
                    })
                    .collect(),
            ),
        );
        Object::Dict(dict)
    }

    pub fn read(dict: &Dict) -> Option<Self> {
        let raw = dict.get(b"Cells")?.as_array()?;
        if !(1..=MAX_ROWS).contains(&raw.len()) {
            return None;
        }
        let columns = raw.first()?.as_array()?.len();
        if !(1..=MAX_COLUMNS).contains(&columns) {
            return None;
        }
        let cells = raw
            .iter()
            .map(|row| {
                let row = row.as_array()?;
                if row.len() != columns {
                    return None;
                }
                row.iter()
                    .map(|value| {
                        let value = value.as_string()?.to_text();
                        (value.chars().count() <= MAX_CELL).then_some(value)
                    })
                    .collect::<Option<_>>()
            })
            .collect::<Option<_>>()?;
        let mut table = Self {
            cells,
            spans: Vec::new(),
        };
        let spans = dict.get(b"Spans")?.as_array()?;
        if spans.len() > raw.len() * columns / 2 {
            return None;
        }
        for value in spans {
            let [a, b, c, d] = value.as_array()? else {
                return None;
            };
            let index = |o: &Object| usize::try_from(o.as_i64()?).ok();
            let first = (index(a)?, index(b)?);
            let last = (index(c)?, index(d)?);
            if first.0 > last.0
                || first.1 > last.1
                || last.0 >= raw.len()
                || last.1 >= columns
                || !table.merge(Span { first, last })
            {
                return None;
            }
        }
        Some(table)
    }

    pub(super) fn merge(&mut self, selected: Span) -> bool {
        if selected.first == selected.last
            || self.spans.iter().any(|span| span.intersects(selected))
        {
            return false;
        }
        self.spans.push(selected);
        true
    }

    pub(super) fn split(&mut self, at: Cell) -> bool {
        let original = self.spans.len();
        self.spans.retain(|span| !span.contains(at));
        self.spans.len() != original
    }

    /// Splits one cell and leaves the other cells on that track intact.
    pub(super) fn split_single(&mut self, axis: Axis, at: Cell) -> bool {
        let target = self.span(at);
        if target.first != target.last {
            return false;
        }
        let track = axis.index(at);
        let across = match axis {
            Axis::Row => self.columns(),
            Axis::Column => self.rows(),
        };
        let neighbors: Vec<_> = (0..across)
            .map(|i| {
                let cell = match axis {
                    Axis::Row => (track, i),
                    Axis::Column => (i, track),
                };
                self.span(cell)
            })
            .filter(|span| !span.contains(at) && axis.index(span.last) == track)
            .collect();
        if !self.insert(axis, track + 1) {
            return false;
        }
        for old in neighbors {
            let end = axis.with(old.last, track + 1);
            if let Some(span) = self.spans.iter_mut().find(|span| span.first == old.first) {
                span.last = end;
            } else {
                self.spans.push(Span {
                    first: old.first,
                    last: end,
                });
            }
        }
        true
    }

    fn rewrite_references(&mut self, axis: Axis, map: impl Fn(usize) -> usize) {
        for value in self
            .cells
            .iter_mut()
            .flatten()
            .filter(|v| v.starts_with('='))
        {
            let mut output = String::new();
            let mut remaining = value.as_str();
            while !remaining.is_empty() {
                let n = remaining
                    .bytes()
                    .take_while(u8::is_ascii_alphanumeric)
                    .count();
                if n > 0 {
                    let token = &remaining[..n];
                    if let Some(cell) = reference(token) {
                        output.push_str(&label(axis.with(cell, map(axis.index(cell)))));
                    } else {
                        output.push_str(token);
                    }
                    remaining = &remaining[n..];
                } else {
                    let c = remaining.chars().next().unwrap();
                    output.push(c);
                    remaining = &remaining[c.len_utf8()..];
                }
            }
            *value = output;
        }
    }

    pub(super) fn insert(&mut self, axis: Axis, gap: usize) -> bool {
        let (len, limit) = match axis {
            Axis::Row => (self.rows(), MAX_ROWS),
            Axis::Column => (self.columns(), MAX_COLUMNS),
        };
        if len >= limit || gap > len {
            return false;
        }
        let map = |index| index + usize::from(index >= gap);
        self.rewrite_references(axis, map);
        for span in &mut self.spans {
            span.first = axis.with(span.first, map(axis.index(span.first)));
            span.last = axis.with(span.last, map(axis.index(span.last)));
        }
        match axis {
            Axis::Row => self.cells.insert(gap, vec![String::new(); self.columns()]),
            Axis::Column => self
                .cells
                .iter_mut()
                .for_each(|row| row.insert(gap, String::new())),
        }
        true
    }

    pub(super) fn reorder(
        &mut self,
        axis: Axis,
        from: usize,
        gap: usize,
    ) -> Result<bool, &'static str> {
        let len = match axis {
            Axis::Row => self.rows(),
            Axis::Column => self.columns(),
        };
        if from >= len || gap > len || gap == from || gap == from + 1 {
            return Ok(false);
        }
        let to = gap - usize::from(gap > from);
        let map = |index| {
            if index == from {
                to
            } else if from < index && index <= to {
                index - 1
            } else if to <= index && index < from {
                index + 1
            } else {
                index
            }
        };
        let mut spans = self.spans.clone();
        for span in &mut spans {
            let (old_start, old_end) = (axis.index(span.first), axis.index(span.last));
            let first = (old_start..=old_end).map(map).min().unwrap();
            let last = (old_start..=old_end).map(map).max().unwrap();
            if last - first != old_end - old_start || map(old_start) != first {
                return Err("Split the merged cells before moving this row or column.");
            }
            span.first = axis.with(span.first, first);
            span.last = axis.with(span.last, last);
        }
        self.rewrite_references(axis, map);
        self.spans = spans;
        match axis {
            Axis::Row => {
                let row = self.cells.remove(from);
                self.cells.insert(to, row);
            }
            Axis::Column => {
                for row in &mut self.cells {
                    let value = row.remove(from);
                    row.insert(to, value);
                }
            }
        }
        Ok(true)
    }

    pub(super) fn displayed(&self, at: Cell) -> String {
        let value = &self.cells[at.0][at.1];
        if !value.starts_with('=') {
            return value.clone();
        }
        match self.number(at, &mut Calculation::default()) {
            Ok(number) => {
                let mut out = format!("{number:.8}");
                while out.ends_with('0') {
                    out.pop();
                }
                if out.ends_with('.') {
                    out.pop();
                }
                out
            }
            Err(error) => error.into(),
        }
    }

    fn number(&self, at: Cell, state: &mut Calculation) -> Result<f64, &'static str> {
        let at = self.span(at).first;
        let value = self
            .cells
            .get(at.0)
            .and_then(|row| row.get(at.1))
            .ok_or("#REF!")?
            .trim();
        if let Some(value) = state.memo.get(&at) {
            return *value;
        }
        if state.stack.len() >= 64 || !state.stack.insert(at) {
            return Err("#CYCLE!");
        }
        let result = if let Some(formula) = value.strip_prefix('=') {
            let mut parser = Formula {
                remaining: formula,
                table: self,
                state,
            };
            let result = parser.expr(0);
            if result.is_ok() && !parser.remaining.trim().is_empty() {
                Err("#FORMULA!")
            } else {
                result
            }
        } else if value.is_empty() {
            Ok(0.0)
        } else {
            value.parse().map_err(|_| "#VALUE!")
        };
        state.stack.remove(&at);
        let result = result.and_then(|v: f64| v.is_finite().then_some(v).ok_or("#NUM!"));
        state.memo.insert(at, result);
        result
    }
}

/// Spreadsheet clipboard text, including quoted cells with embedded delimiters.
fn read_grid(text: &str, rows: usize, columns: usize) -> Result<Vec<Vec<String>>, &'static str> {
    if text.is_empty() {
        return Err("There are no cells to paste.");
    }
    let mut input = text.chars().peekable();
    let mut grid = Vec::new();
    let mut row = Vec::new();
    loop {
        if grid.len() >= rows {
            return Err("The pasted range exceeds the table's row limit.");
        }
        if row.len() >= columns {
            return Err("The pasted range exceeds the table's column limit.");
        }
        let mut cell = String::new();
        let mut length = 0;
        if input.next_if_eq(&'"').is_some() {
            loop {
                let ch = input
                    .next()
                    .ok_or("A quoted clipboard cell is incomplete.")?;
                if ch == '"' && input.next_if_eq(&'"').is_none() {
                    break;
                }
                length += 1;
                if length > MAX_CELL {
                    return Err("A pasted cell exceeds the cell length limit.");
                }
                cell.push(ch);
            }
            if input
                .peek()
                .is_some_and(|ch| !matches!(ch, '\t' | '\r' | '\n'))
            {
                return Err("A quoted clipboard cell must end at a cell boundary.");
            }
        } else {
            while let Some(ch) = input.next_if(|ch| !matches!(ch, '\t' | '\r' | '\n')) {
                length += 1;
                if length > MAX_CELL {
                    return Err("A pasted cell exceeds the cell length limit.");
                }
                cell.push(ch);
            }
        }
        row.push(cell);
        match input.next() {
            Some('\t') => continue,
            Some('\r') => {
                input.next_if_eq(&'\n');
            }
            _ => (),
        }
        grid.push(std::mem::take(&mut row));
        if input.peek().is_none() {
            return Ok(grid);
        }
    }
}

fn reference(value: &str) -> Option<Cell> {
    // This table supports columns A–L. Accept more letters to report #REF.
    let split = value.bytes().take_while(u8::is_ascii_alphabetic).count();
    if split == 0 || split > 3 {
        return None;
    }
    let (letters, digits) = value.split_at(split);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let column = letters.bytes().fold(0, |n, b| {
        n * 26 + usize::from(b.to_ascii_uppercase() - b'A' + 1)
    });
    Some((digits.parse::<usize>().ok()?.checked_sub(1)?, column - 1))
}

pub(super) fn label((row, column): Cell) -> String {
    let mut n = column + 1;
    let mut letters = Vec::new();
    while n > 0 {
        n -= 1;
        letters.push(char::from(b'A' + (n % 26) as u8));
        n /= 26;
    }
    let letters: String = letters.into_iter().rev().collect();
    format!("{letters}{}", row.saturating_add(1))
}

#[derive(Default)]
struct Calculation {
    stack: HashSet<Cell>,
    memo: HashMap<Cell, Result<f64, &'static str>>,
}

struct Formula<'a, 'b> {
    remaining: &'a str,
    table: &'b Table,
    state: &'b mut Calculation,
}

impl<'a> Formula<'a, '_> {
    fn eat(&mut self, key: char) -> bool {
        self.remaining = self.remaining.trim_start();
        if let Some(rest) = self.remaining.strip_prefix(key) {
            self.remaining = rest;
            true
        } else {
            false
        }
    }

    fn token(&mut self) -> &'a str {
        self.remaining = self.remaining.trim_start();
        let n = self
            .remaining
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'.')
            .count();
        let (token, rest) = self.remaining.split_at(n);
        self.remaining = rest;
        token
    }

    fn expr(&mut self, depth: usize) -> Result<f64, &'static str> {
        if depth > 48 {
            return Err("#FORMULA!");
        }
        let mut value = self.term(depth)?;
        loop {
            if self.eat('+') {
                value += self.term(depth)?;
            } else if self.eat('-') {
                value -= self.term(depth)?;
            } else {
                return Ok(value);
            }
        }
    }

    fn term(&mut self, depth: usize) -> Result<f64, &'static str> {
        let mut value = self.factor(depth)?;
        loop {
            if self.eat('*') {
                value *= self.factor(depth)?;
            } else if self.eat('/') {
                let divisor = self.factor(depth)?;
                if divisor == 0.0 {
                    return Err("#DIV/0!");
                }
                value /= divisor;
            } else {
                return Ok(value);
            }
        }
    }

    fn factor(&mut self, depth: usize) -> Result<f64, &'static str> {
        if depth > 48 {
            return Err("#FORMULA!");
        }
        if self.eat('-') {
            return Ok(-self.factor(depth + 1)?);
        }
        if self.eat('+') {
            return self.factor(depth + 1);
        }
        if self.eat('(') {
            let value = self.expr(depth + 1)?;
            return if self.eat(')') {
                Ok(value)
            } else {
                Err("#FORMULA!")
            };
        }
        let token = self.token();
        if token.eq_ignore_ascii_case("SUM") && self.eat('(') {
            let a = reference(self.token()).ok_or("#REF!")?;
            let b = if self.eat(':') {
                reference(self.token()).ok_or("#REF!")?
            } else {
                a
            };
            if !self.eat(')') {
                return Err("#FORMULA!");
            }
            let span = Span::between(a, b);
            if span.last.0 >= self.table.rows() || span.last.1 >= self.table.columns() {
                return Err("#REF!");
            }
            let mut visited = HashSet::new();
            let mut sum = 0.0;
            for row in span.first.0..=span.last.0 {
                for col in span.first.1..=span.last.1 {
                    let cell = self.table.span((row, col)).first;
                    if visited.insert(cell) {
                        sum += self.table.number(cell, self.state)?;
                    }
                }
            }
            return Ok(sum);
        }
        if let Some(at) = reference(token) {
            self.table.number(at, self.state)
        } else {
            token.parse().map_err(|_| "#FORMULA!")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_round_trip_preserves_formulas_quoted_values_and_empty_edges() {
        let source = Table {
            cells: vec![
                vec!["A\tB\n\"quoted\"".into(), "=SUM(A2:B2)".into()],
                vec!["2".into(), "3".into()],
                vec![String::new(), String::new()],
            ],
            spans: vec![],
        };
        let copied = source.copy_grid(source.range((0, 0), (2, 1)));
        let mut target = Table::from("Placeholder");
        target.paste_grid((0, 0), &copied).unwrap();
        assert_eq!(target, source);
        assert_eq!(target.displayed((0, 1)), "5");
        assert!(target.paste_grid((0, 0), "\"unfinished").is_err());
        assert_eq!(target, source);
    }

    #[test]
    fn selected_range_contains_entire_merges_and_copies_only_visible_values() {
        let mut table = Table::from("A\tB\tC\nD\tE\tF\nG\tH\tI");
        assert!(table.merge(Span::between((0, 1), (0, 2))));
        assert!(table.merge(Span::between((1, 2), (2, 2))));
        let range = table.range((1, 0), (0, 1));
        assert_eq!(range.last, (2, 2));
        assert_eq!(table.copy_grid(range), "A\tB\t\"\"\nD\tE\tF\nG\tH\t\"\"");
    }

    #[test]
    fn structured_paste_preserves_data_when_the_range_is_invalid() {
        let mut table = Table::from("A\tB\nC\tD");
        assert!(table.merge(Span::between((0, 0), (0, 1))));
        let before = table.clone();
        assert!(table.paste_grid((0, 0), "1\t2").is_err());
        assert!(
            table
                .paste_grid((1, 0), &"1\t".repeat(MAX_COLUMNS))
                .is_err()
        );
        assert_eq!(table, before);
    }

    #[test]
    fn formulas_recalculate_after_inserting_and_dragging_rows_and_columns() {
        let mut table = Table::from("2\t3\t=A1*B1\n4\t5\t=SUM(A1:B2)\n=C3\t=1/0\t=A3");
        assert_eq!(table.displayed((0, 2)), "6");
        assert_eq!(table.displayed((1, 2)), "14");
        assert!(table.insert(Axis::Row, 0));
        assert!(table.insert(Axis::Column, 1));
        assert_eq!(table.cells[1][3], "=A2*C2");
        table.cells[1][0] = "7".into();
        assert_eq!(table.displayed((1, 3)), "21");
        assert!(table.reorder(Axis::Row, 1, 0).unwrap());
        assert!(table.reorder(Axis::Column, 2, 0).unwrap());
        assert_eq!(table.displayed((0, 3)), "21");
        assert_eq!(table.displayed((2, 3)), "19");
        assert_eq!(table.displayed((3, 1)), "#CYCLE!");
        assert_eq!(table.displayed((3, 0)), "#DIV/0!");
    }

    #[test]
    fn merge_split_and_reopen_keep_covered_cell_contents() {
        let mut table = Table::from("A\tB\tC\nD\tE\tF");
        assert!(table.merge(Span::between((0, 0), (1, 1))));
        assert_eq!(table.span((1, 1)).first, (0, 0));
        assert!(table.reorder(Axis::Column, 0, 3).is_err());
        assert!(table.insert(Axis::Column, 1));
        assert_eq!(table.span((1, 2)).first, (0, 0));
        let object = table.object();
        let mut reopened = Table::read(object.as_dict().unwrap()).unwrap();
        assert_eq!(reopened, table);
        assert!(reopened.split((1, 2)));
        assert_eq!(reopened.displayed((1, 2)), "E");
    }

    #[test]
    fn splitting_a_regular_cell_keeps_neighboring_cells_whole() {
        let mut table = Table::from("A\tB\nC\tD");
        assert!(table.split_single(Axis::Column, (1, 0)));
        assert_eq!(table.columns(), 3);
        assert_eq!(table.span((0, 1)).first, (0, 0));
        assert_eq!(table.span((1, 1)).first, (1, 1));
        assert_eq!(table.cells[1][0], "C");
        assert_eq!(table.cells[1][2], "D");
        assert!(table.split_single(Axis::Row, (1, 2)));
        assert_eq!(table.rows(), 3);
        assert_eq!(table.span((2, 0)).first, (1, 0));
        let reopened = Table::read(table.object().as_dict().unwrap()).unwrap();
        assert_eq!(reopened, table);
    }

    #[test]
    fn merged_formula_cells_render_results_and_round_trip_in_the_pdf() {
        use super::super::{
            Creator,
            blocks::{Block, Content},
            flow,
        };
        let mut table = Table::from("First\tSecond\tTotal\n2\t3\t=A2+B2\n1\t4\t=SUM(A3:B3)");
        assert!(table.merge(Span::between((0, 0), (0, 1))));
        let creator = Creator {
            blocks: vec![Block::new(Content::Table(table.clone(), true))],
            ..Default::default()
        };
        let bytes = creator.build().unwrap();
        let source = std::sync::Arc::new(atelier_syntax::Document::open(bytes).unwrap());
        let reopened = Creator::read(source.clone()).unwrap();
        assert!(
            matches!(&reopened.blocks[0].content, Content::Table(data, true) if data == &table)
        );
        let pages = flow::preview(&reopened, &source).unwrap();
        let merged = pages[0]
            .cells
            .iter()
            .find(|cell| cell.cell == (0, 0))
            .unwrap();
        let normal = pages[0]
            .cells
            .iter()
            .find(|cell| cell.cell == (1, 0))
            .unwrap();
        assert_eq!(merged.w, normal.w * 2.0);
        assert!(!pages[0].cells.iter().any(|cell| cell.cell == (0, 1)));
        let text = atelier_render::extract_text(&source, &source.pages().unwrap()[0])
            .unwrap()
            .plain_text();
        assert!(text.contains("5") && !text.contains("=SUM"));
    }

    #[test]
    fn continuation_fragments_mark_repeated_headers_without_duplicating_row_addresses() {
        use super::super::{
            Creator,
            blocks::{Block, Content},
            flow,
        };
        let data = std::iter::once("Name\tTotal".to_owned())
            .chain((1..14).map(|row| format!("Row {row}\t{row}")))
            .collect::<Vec<_>>()
            .join("\n");
        let mut draft = Creator::default();
        draft.guides.margins[2] = 600.0;
        draft.blocks = vec![Block::new(Content::Table(data.into(), true))];
        let source = atelier_syntax::Document::open(draft.build().unwrap()).unwrap();
        let pages = flow::preview(&draft, &source).unwrap();
        assert!(pages.len() > 1);
        let mut rows = Vec::new();
        for (index, page) in pages.iter().enumerate() {
            let fragment = &page.tables[0];
            assert_eq!(fragment.rows[0].index, 0);
            assert_eq!(fragment.rows[0].repeated, index > 0);
            assert!(
                page.cells
                    .iter()
                    .any(|cell| cell.cell == (0, 0) && cell.fragment == 0)
            );
            rows.extend(
                fragment
                    .rows
                    .iter()
                    .filter(|row| !row.repeated)
                    .map(|row| row.index),
            );
        }
        assert_eq!(rows, (0..14).collect::<Vec<_>>());
    }
}
