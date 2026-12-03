use std::collections::HashSet;
use std::fmt::Write as _;

use atelier_render::TextFont;
use atelier_syntax::{Dict, Document, Object, PdfString, Stream};

use super::blocks::{Block, Content};
use super::{Creator, name, numbers};

const FONT: &str = "AtelierFlowFont";
const BODY: &[u8] = b"AtelierFlowBody";
const HASH: &[u8] = b"AtelierFlowHash";
const MAX_PAGES: usize = 2_000;

fn digest(bytes: &[u8]) -> String {
    atelier_crypto::sha256(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn owns_pages(doc: &Document, legacy: bool) -> bool {
    let Ok(pages) = doc.pages() else { return false };
    if !legacy {
        let recorded = doc
            .catalog()
            .ok()
            .and_then(|cat| doc.get_key(&cat, b"AtelierProject").ok())
            .and_then(|project| doc.resolve_dict(&project).ok())
            .and_then(|project| doc.get_key(&project, b"Pages").ok());
        let Some(list) = recorded.as_ref().and_then(Object::as_array) else {
            return false;
        };
        if list.len() != pages.len()
            || !list
                .iter()
                .zip(pages)
                .all(|(r, page)| r.as_reference() == page.obj_ref)
        {
            return false;
        }
    }
    pages.iter().all(|page| {
        let Some(contents) = page.dict.get(b"Contents").and_then(Object::as_reference) else {
            return false;
        };
        let Ok(Object::Stream(stream)) = doc.get(contents) else {
            return false;
        };
        let Ok(decoded) = doc.decode_stream(&stream) else {
            return false;
        };
        if legacy {
            let Ok(text) = std::str::from_utf8(&decoded.data) else {
                return false;
            };
            let mut lines = text.lines();
            let Some(start) = lines.next() else {
                return false;
            };
            if !start
                .strip_prefix("BT /Body ")
                .and_then(|s| s.strip_suffix(" Tf"))
                .is_some_and(|n| n.parse::<f64>().is_ok_and(f64::is_finite))
            {
                return false;
            }
            let Some("ET") = lines.next_back() else {
                return false;
            };
            lines.all(|line| {
                let Some((xy, hex)) = line
                    .strip_prefix("1 0 0 1 ")
                    .and_then(|s| s.split_once(" Tm <"))
                else {
                    return false;
                };
                let [x, y] = xy.split_whitespace().collect::<Vec<_>>()[..] else {
                    return false;
                };
                [x, y]
                    .iter()
                    .all(|n| n.parse::<f64>().is_ok_and(f64::is_finite))
                    && hex
                        .strip_suffix("> Tj")
                        .is_some_and(|hex| hex.as_bytes().iter().all(u8::is_ascii_hexdigit))
            })
        } else {
            page.dict.get(BODY).and_then(Object::as_reference) == Some(contents)
                && page
                    .dict
                    .get(HASH)
                    .and_then(Object::as_string)
                    .is_some_and(|value| value.to_text() == digest(&decoded.data))
        }
    })
}

#[derive(Clone)]
pub(super) enum Paint {
    Text {
        text: String,
        x: f64,
        y: f64,
        size: f64,
        color: [u8; 3],
        body_line: Option<usize>,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: [u8; 3],
        fill: bool,
    },
    Line {
        from: (f64, f64),
        to: (f64, f64),
        color: [u8; 3],
    },
    Image {
        block: usize,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
}

#[derive(Clone)]
pub(super) struct Piece {
    pub block: usize,
    pub column: usize,
    pub x: f64,
    pub top: f64,
    pub width: f64,
    pub bottom: f64,
}

#[derive(Clone)]
pub(super) struct TableCell {
    pub block: usize,
    pub fragment: usize,
    pub cell: super::table::Cell,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone)]
pub(super) struct TableRow {
    pub index: usize,
    pub top: f64,
    pub bottom: f64,
    pub repeated: bool,
}

#[derive(Clone)]
pub(super) struct TableFragment {
    pub block: usize,
    pub column: usize,
    pub x: f64,
    pub width: f64,
    pub rows: Vec<TableRow>,
}

#[derive(Clone)]
pub(super) struct TextLine {
    pub block: usize,
    pub column: usize,
    pub top: f64,
    pub bottom: f64,
    pub stops: Vec<(usize, f64)>,
}

impl TextLine {
    pub fn nearest(&self, x: f64) -> usize {
        let index = self.stops.partition_point(|&(_, stop)| stop < x);
        match self.stops.get(index) {
            Some(&(byte, stop)) if index == 0 || stop - x <= x - self.stops[index - 1].1 => byte,
            _ => self.stops[index - 1].0,
        }
    }

    pub fn x_at(&self, byte: usize) -> f64 {
        self.stops[self
            .stops
            .partition_point(|&(offset, _)| offset < byte)
            .min(self.stops.len() - 1)]
        .1
    }
}

#[derive(Default, Clone)]
pub(super) struct PreviewPage {
    pub pieces: Vec<Piece>,
    pub paint: Vec<Paint>,
    pub cells: Vec<TableCell>,
    pub tables: Vec<TableFragment>,
    pub text: Vec<TextLine>,
}

#[derive(Default)]
struct PagePaint {
    ops: String,
    preview: Option<PreviewPage>,
}

impl PagePaint {
    fn add(&mut self, paint: Paint) {
        if let Some(preview) = &mut self.preview {
            preview.paint.push(paint);
        }
    }

    fn shape(&mut self, x: f64, y: f64, width: f64, height: f64, color: [u8; 3], fill: bool) {
        let [r, g, b] = color.map(|v| f64::from(v) / 255.0);
        let (mode, operator) = if fill { ("rg", "f") } else { ("RG", "S") };
        let _ = writeln!(
            self.ops,
            "q {r:.3} {g:.3} {b:.3} {mode} .65 w {x:.3} {y:.3} {width:.3} {height:.3} re {operator} Q"
        );
        self.add(Paint::Rect {
            x,
            y,
            w: width,
            h: height,
            color,
            fill,
        });
    }

    fn line(&mut self, from: (f64, f64), to: (f64, f64), color: [u8; 3]) {
        let [r, g, b] = color.map(|v| f64::from(v) / 255.0);
        let _ = writeln!(
            self.ops,
            "q {r:.3} {g:.3} {b:.3} RG .85 w {:.3} {:.3} m {:.3} {:.3} l S Q",
            from.0, from.1, to.0, to.1
        );
        self.add(Paint::Line { from, to, color });
    }
}

struct Flow<'a> {
    draft: &'a Creator,
    font: TextFont,
    column_width: f64,
    rows: usize,
    top: f64,
    page: usize,
    column: usize,
    row: usize,
    streams: Vec<PagePaint>,
    preview: bool,
    current_block: usize,
}

struct Slot {
    x: f64,
    top: f64,
    width: f64,
    height: f64,
    column_start: bool,
}

impl<'a> Flow<'a> {
    fn new(draft: &'a Creator, font: TextFont, preview: bool) -> Result<Self, String> {
        let (w, h) = draft.size();
        let (column_width, rows) = draft
            .guides
            .available(w, h)
            .ok_or("The margins, column widths, and line spacing leave too little room.")?;
        Ok(Self {
            draft,
            font,
            column_width,
            rows,
            top: h - draft.guides.margins[0],
            page: 0,
            column: 0,
            row: 0,
            streams: vec![PagePaint {
                ops: String::new(),
                preview: preview.then(PreviewPage::default),
            }],
            preview,
            current_block: 0,
        })
    }

    fn leading(&self) -> f64 {
        self.draft.guides.baseline
    }
    fn font_size(&self) -> f64 {
        self.draft.guides.font_size
    }
    fn slot_rows(&self, height: f64) -> usize {
        (height / self.leading()).ceil().max(1.0) as usize
    }

    fn reserve(&mut self, rows: usize, block: &Block) -> Result<Slot, String> {
        if rows > self.rows {
            return Err(
                "A block or table row is taller than a column. Adjust the layout or shorten it."
                    .into(),
            );
        }
        if self.row + rows > self.rows {
            self.row = 0;
            self.column += 1;
            if self.column >= self.draft.guides.columns {
                self.column = 0;
                self.page += 1;
                if self.page >= MAX_PAGES {
                    return Err("This layout produces too many pages. Widen the columns or shorten the content.".into());
                }
                self.streams.push(PagePaint {
                    ops: String::new(),
                    preview: self.preview.then(PreviewPage::default),
                });
            }
        }
        let width = self.column_width * f64::from(block.width) / 100.0;
        let x = self.draft.guides.margins[3]
            + self.column as f64 * (self.column_width + self.draft.guides.gutter)
            + block.alignment.offset(self.column_width, width);
        let slot = Slot {
            x,
            top: self.top - self.row as f64 * self.leading(),
            width,
            height: rows as f64 * self.leading(),
            column_start: self.row == 0,
        };
        let bottom = slot.top - slot.height;
        if let Some(preview) = &mut self.streams[self.page].preview {
            if let Some(last) = preview
                .pieces
                .last_mut()
                .filter(|piece| piece.block == self.current_block && piece.column == self.column)
            {
                last.bottom = bottom;
            } else {
                preview.pieces.push(Piece {
                    block: self.current_block,
                    column: self.column,
                    x,
                    top: slot.top,
                    width,
                    bottom,
                });
            }
        }
        self.row += rows;
        Ok(slot)
    }

    fn wrap(&self, text: &str, width: f64, size: f64) -> Result<Vec<(Vec<u8>, f64)>, String> {
        if width <= 0.0 {
            return Err("A block is too narrow for its text.".into());
        }
        let text = text.replace('\t', "    ");
        atelier_render::wrap_measured(&text, width, |line| {
            self.font.encode(line).map_or(0.0, |bytes| self.font.width(&bytes) * size)
        }).iter().map(|line| {
            let bytes = self.font.encode(line).ok_or("The selected typeface cannot display all of the text.")?;
            let width_used = self.font.width(&bytes) * size;
            if width_used > width + 0.01 { return Err("A character is wider than its block. Increase the width or reduce the type size.".into()); }
            Ok((bytes, width_used))
        }).collect()
    }

    fn encode_text(&self, line: &str) -> Option<Vec<u8>> {
        let expanded = line.replace('\t', "    ");
        self.font.encode(&expanded).or_else(|| {
            self.preview.then(|| {
                expanded
                    .chars()
                    .flat_map(|ch| {
                        self.font
                            .encode(ch.encode_utf8(&mut [0; 4]))
                            .unwrap_or_else(|| vec![b'?'])
                    })
                    .collect()
            })
        })
    }

    fn text_block(
        &mut self,
        block: &Block,
        text: &str,
        size: f64,
        width: f64,
    ) -> Result<(), String> {
        let ranges = atelier_render::wrap_measured_ranges(text, width, |line| {
            self.encode_text(line)
                .map_or(0.0, |bytes| self.font.width(&bytes) * size)
        });
        for range in ranges {
            let line = &text[range.clone()];
            let displayed = line.trim_end();
            let bytes = self
                .encode_text(displayed)
                .ok_or("The selected typeface cannot display all of the text.")?;
            let used = self.font.width(&bytes) * size;
            if used > width + 0.01 && !self.preview {
                return Err("A character is wider than its block. Increase the width or reduce the type size.".into());
            }
            let rows = if text.is_empty() {
                1
            } else {
                self.slot_rows(size * 1.2)
            };
            let slot = self.reserve(rows, block)?;
            let x = slot.x + block.alignment.offset(slot.width, used);
            let page = &mut self.streams[self.page];
            Self::paint_text(page, &bytes, x, slot.top - size, size, block.color);
            if let Some(preview) = &mut page.preview {
                if let Some(Paint::Text {
                    text, body_line, ..
                }) = preview.paint.last_mut()
                    && !bytes.is_empty()
                {
                    *text = displayed.to_owned();
                    *body_line = Some(preview.text.len());
                }
                let mut stops = vec![(range.start, x)];
                let mut advance = x;
                for (offset, ch) in line.char_indices() {
                    let mut utf8 = [0; 4];
                    let glyph = if ch == '\t' {
                        "    "
                    } else {
                        ch.encode_utf8(&mut utf8)
                    };
                    let bytes = self.font.encode(glyph).unwrap_or_else(|| vec![b'?']);
                    advance += self.font.width(&bytes) * size;
                    stops.push((
                        range.start + offset + ch.len_utf8(),
                        advance.min(slot.x + slot.width),
                    ));
                }
                preview.text.push(TextLine {
                    block: self.current_block,
                    column: self.column,
                    top: slot.top,
                    bottom: slot.top - slot.height,
                    stops,
                });
            }
        }
        Ok(())
    }

    fn paint_text(page: &mut PagePaint, bytes: &[u8], x: f64, y: f64, size: f64, color: [u8; 3]) {
        if bytes.is_empty() {
            return;
        }
        if page.preview.is_some() {
            let text = bytes
                .iter()
                .map(|&b| match b {
                    0x80 => '€',
                    0x82 => '‚',
                    0x83 => 'ƒ',
                    0x84 => '„',
                    0x85 => '…',
                    0x86 => '†',
                    0x87 => '‡',
                    0x88 => 'ˆ',
                    0x89 => '‰',
                    0x8a => 'Š',
                    0x8b => '‹',
                    0x8c => 'Œ',
                    0x8e => 'Ž',
                    0x91 => '‘',
                    0x92 => '’',
                    0x93 => '“',
                    0x94 => '”',
                    0x95 => '•',
                    0x96 => '–',
                    0x97 => '—',
                    0x98 => '˜',
                    0x99 => '™',
                    0x9a => 'š',
                    0x9b => '›',
                    0x9c => 'œ',
                    0x9e => 'ž',
                    0x9f => 'Ÿ',
                    other => char::from(other),
                })
                .collect();
            page.add(Paint::Text {
                text,
                x,
                y,
                size,
                color,
                body_line: None,
            });
        }
        let ops = &mut page.ops;
        let [r, g, b] = color.map(|v| f64::from(v) / 255.0);
        let _ = write!(
            ops,
            "BT /{FONT} {size:.3} Tf {r:.3} {g:.3} {b:.3} rg 1 0 0 1 {x:.3} {y:.3} Tm <"
        );
        for byte in bytes {
            let _ = write!(ops, "{byte:02X}");
        }
        ops.push_str("> Tj ET\n");
    }

    fn block(&mut self, block: &Block, index: usize) -> Result<(), String> {
        self.current_block = index;
        let width = self.column_width * f64::from(block.width) / 100.0;
        match &block.content {
            Content::Text(text, style) => {
                self.text_block(block, text, self.font_size() * style.scale(), width)?;
            }
            Content::Image(image, frame) => {
                let height = (width * image.height as f64 / image.width as f64)
                    .min(self.rows as f64 * self.leading());
                let slot = self.reserve(self.slot_rows(height), block)?;
                let image_width = height * image.width as f64 / image.height as f64;
                let x = slot.x + block.alignment.offset(slot.width, image_width);
                let y = slot.top - height;
                let page = &mut self.streams[self.page];
                let _ = writeln!(
                    page.ops,
                    "q {image_width:.3} 0 0 {height:.3} {x:.3} {y:.3} cm /AtelierImage{index} Do Q"
                );
                page.add(Paint::Image {
                    block: index,
                    x,
                    y,
                    w: image_width,
                    h: height,
                });
                if *frame {
                    page.shape(x, y, image_width, height, block.color, false);
                }
            }
            Content::Table(data, header) => self.table(block, width, data, *header)?,
            Content::Chart(data, line) => self.chart(block, data, *line)?,
        }
        if self.row < self.rows {
            self.row += 1;
        }
        Ok(())
    }

    fn table(
        &mut self,
        block: &Block,
        width: f64,
        table: &super::table::Table,
        header: bool,
    ) -> Result<(), String> {
        let cell_width = width / table.columns() as f64;
        let size = self.font_size().min(self.leading() * 0.82);
        let leading = self.leading();
        let mut heights = vec![2; table.rows()];
        let mut cells = vec![Vec::new(); table.rows()];
        for (row, row_cells) in cells.iter_mut().enumerate() {
            for column in 0..table.columns() {
                let span = table.span((row, column));
                if span.first != (row, column) {
                    continue;
                }
                let w = cell_width * (span.last.1 - column + 1) as f64;
                let lines = self.wrap(&table.displayed((row, column)), w - 8.0, size)?;
                if span.last.0 == row {
                    heights[row] = heights[row].max(lines.len() + 1);
                }
                row_cells.push((span, lines, w));
            }
        }
        for (span, lines, _) in cells.iter().flatten() {
            let allocated = heights[span.first.0..=span.last.0].iter().sum::<usize>();
            if allocated < lines.len() + 1 {
                heights[span.last.0] += lines.len() + 1 - allocated;
            }
        }
        let repeat = header && !table.spans.iter().any(|s| s.first.0 == 0 && s.last.0 > 0);
        let block_index = self.current_block;
        let paint = |page: &mut PagePaint,
                     first: usize,
                     last: usize,
                     slot: &Slot,
                     column: usize,
                     repeated| {
            let fragment = page.preview.as_mut().map(|preview| {
                if !preview
                    .tables
                    .last()
                    .is_some_and(|part| part.block == block_index && part.column == column)
                {
                    preview.tables.push(TableFragment {
                        block: block_index,
                        column,
                        x: slot.x,
                        width,
                        rows: Vec::new(),
                    });
                }
                let index = preview.tables.len() - 1;
                let mut top = slot.top;
                for (row, height) in heights.iter().enumerate().take(last + 1).skip(first) {
                    let bottom = top - *height as f64 * leading;
                    preview.tables[index].rows.push(TableRow {
                        index: row,
                        top,
                        bottom,
                        repeated,
                    });
                    top = bottom;
                }
                index
            });
            for (span, lines, w) in cells[first..=last].iter().flatten() {
                let (row, column) = span.first;
                let above = heights[first..row].iter().sum::<usize>() as f64 * leading;
                let top = slot.top - above;
                let h = heights[row..=span.last.0].iter().sum::<usize>() as f64 * leading;
                let x = slot.x + column as f64 * cell_width;
                if header && row == 0 {
                    page.shape(
                        x,
                        top - h,
                        *w,
                        h,
                        block.color.map(|v| (214.0 + 0.16 * f64::from(v)) as u8),
                        true,
                    );
                }
                page.shape(x, top - h, *w, h, block.color, false);
                if let Some(preview) = &mut page.preview {
                    preview.cells.push(TableCell {
                        block: block_index,
                        fragment: fragment.unwrap(),
                        cell: (row, column),
                        x,
                        y: top - h,
                        w: *w,
                        h,
                    });
                }
                for (n, (bytes, _)) in lines.iter().enumerate() {
                    Self::paint_text(
                        page,
                        bytes,
                        x + 4.0,
                        top - size - 4.0 - n as f64 * leading,
                        size,
                        [20, 20, 20],
                    );
                }
            }
        };
        let mut first = 0;
        while first < table.rows() {
            // A vertically merged group must remain in one column.
            let mut last = first;
            let mut row = first;
            while row <= last {
                for span in table.spans.iter().filter(|span| span.first.0 == row) {
                    last = last.max(span.last.0);
                }
                row += 1;
            }
            let rows = heights[first..=last].iter().sum::<usize>();
            let repeated = repeat && first > 0 && self.row + rows > self.rows;
            let mut slot = self.reserve(rows + if repeated { heights[0] } else { 0 }, block)?;
            if repeated {
                debug_assert!(slot.column_start);
                paint(&mut self.streams[self.page], 0, 0, &slot, self.column, true);
                slot.top -= heights[0] as f64 * leading;
            }
            paint(
                &mut self.streams[self.page],
                first,
                last,
                &slot,
                self.column,
                false,
            );
            first = last + 1;
        }
        Ok(())
    }

    fn chart(&mut self, block: &Block, data: &str, line: bool) -> Result<(), String> {
        let entries = data
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let (label, value) = line
                    .rsplit_once(',')
                    .ok_or("Each chart row needs a label and a value separated by a comma.")?;
                let value: f64 = value
                    .trim()
                    .parse()
                    .map_err(|_| "Chart values must be numbers.")?;
                if !value.is_finite() || value.abs() > 1e12 {
                    return Err("Use finite chart values between −1 trillion and 1 trillion.");
                }
                let label = self
                    .font
                    .encode(label.trim())
                    .ok_or("The selected typeface cannot display a chart label.")?;
                Ok((label, value))
            })
            .collect::<Result<Vec<_>, &str>>()?;
        if entries.is_empty() || entries.len() > 24 {
            return Err("Use 1–24 values in a chart.".into());
        }
        let size = self.font_size().clamp(6.0, 12.0);
        let rows = self.rows.min(10);
        if rows < 4 {
            return Err("The column needs at least four baseline rows for a chart.".into());
        }
        let slot = self.reserve(rows, block)?;
        let top = slot.top - size * 0.7;
        let bottom = slot.top - rows as f64 * self.leading() + size * 2.0;
        let (mut low, mut high) = entries
            .iter()
            .fold((0.0_f64, 0.0_f64), |(a, b), (_, v)| (a.min(*v), b.max(*v)));
        if low == high {
            low = -1.0;
            high = 1.0;
        }
        let step = slot.width / entries.len() as f64;
        let y = |value: f64| bottom + (value - low) / (high - low) * (top - bottom);
        let zero = y(0.0);
        let page = &mut self.streams[self.page];
        page.line((slot.x, zero), (slot.x + slot.width, zero), [122, 122, 122]);
        let mut previous = None;
        for (i, (label, value)) in entries.iter().enumerate() {
            let x = slot.x + (i as f64 + 0.5) * step;
            let py = y(*value);
            if line {
                if let Some(p) = previous {
                    page.line(p, (x, py), block.color);
                }
                page.shape(x - 1.5, py - 1.5, 3.0, 3.0, block.color, true);
                previous = Some((x, py));
            } else {
                page.shape(
                    x - step * 0.28,
                    py.min(zero),
                    step * 0.56,
                    (py - zero).abs().max(0.5),
                    block.color,
                    true,
                );
            }
            let used = self.font.width(label) * size;
            if used <= step - 2.0 {
                Self::paint_text(
                    page,
                    label,
                    x - used / 2.0,
                    bottom - size * 1.2,
                    size,
                    [20, 20, 20],
                );
            }
        }
        Ok(())
    }
}

pub(super) fn preview(draft: &Creator, source: &Document) -> Result<Vec<PreviewPage>, String> {
    let mut font = Dict::new();
    font.insert("Type", name("Font"));
    font.insert("Subtype", name("Type1"));
    font.insert("BaseFont", name(draft.font.name()));
    font.insert("Encoding", name("WinAnsiEncoding"));
    let mut flow = Flow::new(draft, TextFont::load(source, &font), true)?;
    for (i, block) in draft.blocks.iter().enumerate() {
        flow.block(block, i)
            .map_err(|error| format!("Block {}: {error}", i + 1))?;
    }
    Ok(flow
        .streams
        .into_iter()
        .map(|page| page.preview.unwrap_or_default())
        .collect())
}

pub(super) fn build(draft: &Creator, doc: &Document, editing: bool) -> Result<Vec<u8>, String> {
    if editing && !owns_pages(doc, draft.legacy) {
        return Err("This PDF’s pages or page content changed outside the layout editor. Reflow would replace those changes.".into());
    }
    let image_pixels: usize = draft
        .blocks
        .iter()
        .map(|block| match &block.content {
            Content::Image(image, _) => image.width * image.height,
            _ => 0,
        })
        .sum();
    if image_pixels > super::blocks::MAX_PROJECT_IMAGE_PIXELS {
        return Err("The project’s images exceed 64 million pixels in total.".into());
    }
    let mut update = doc.update();
    let mut font = Dict::new();
    font.insert("Type", name("Font"));
    font.insert("Subtype", name("Type1"));
    font.insert("BaseFont", name(draft.font.name()));
    font.insert("Encoding", name("WinAnsiEncoding"));
    let mut flow = Flow::new(draft, TextFont::load(doc, &font), false)?;
    for (i, block) in draft.blocks.iter().enumerate() {
        flow.block(block, i)
            .map_err(|error| format!("Block {}: {error}", i + 1))?;
    }
    let prior = if editing {
        doc.pages().map_err(|e| e.to_string())?
    } else {
        &[]
    };
    let mut excluded = HashSet::new();
    for page in prior.iter().skip(flow.streams.len()) {
        if !matches!(doc.get_key(&page.dict, b"Annots"), Ok(Object::Null))
            && page.dict.get(b"Annots").is_some()
            && !doc
                .get_key(&page.dict, b"Annots")
                .ok()
                .and_then(|value| value.as_array().map(<[_]>::is_empty))
                .unwrap_or(false)
        {
            return Err("This reflow would remove a page with annotations. Move or remove them before shortening the document.".into());
        }
        if let Some(reference) = page.obj_ref {
            excluded.insert(reference);
        }
    }

    let mut catalog = doc.catalog().map_err(|e| e.to_string())?;
    let root = doc
        .trailer()
        .get(b"Root")
        .and_then(Object::as_reference)
        .ok_or("The PDF catalog is unavailable.")?;
    let pages_ref = catalog
        .get(b"Pages")
        .and_then(Object::as_reference)
        .ok_or("The PDF page tree is unavailable.")?;
    let font_ref = update.add(Object::Dict(font));
    let mut image_resources = Dict::new();
    let mut model = Vec::new();
    for (i, block) in draft.blocks.iter().enumerate() {
        let reference = if let Content::Image(image, _) = &block.content {
            let reference = image.write(&mut update);
            image_resources.insert(
                format!("AtelierImage{i}").as_str(),
                Object::Reference(reference),
            );
            Some(reference)
        } else {
            None
        };
        model.push(block.object(reference));
    }
    let (w, h) = draft.size();
    let mut kids = Vec::new();
    for (i, stream) in flow.streams.into_iter().enumerate() {
        let ops = stream.ops;
        let previous = prior.get(i);
        let mut page = previous.map_or_else(Dict::new, |page| page.dict.clone());
        let mut resources = previous.map_or_else(Dict::new, |page| page.resources.clone());
        let mut fonts = doc
            .get_key(&resources, b"Font")
            .ok()
            .and_then(|obj| obj.as_dict().cloned())
            .unwrap_or_default();
        if draft.legacy {
            fonts.remove(b"Body");
        }
        fonts.insert(FONT, Object::Reference(font_ref));
        resources.insert("Font", Object::Dict(fonts));
        let old_images = doc
            .get_key(&resources, b"XObject")
            .ok()
            .and_then(|obj| obj.as_dict().cloned())
            .unwrap_or_default();
        let mut images = image_resources.clone();
        for (key, value) in old_images.iter() {
            if !key.as_bytes().starts_with(b"AtelierImage") {
                images.insert(key.clone(), value.clone());
            }
        }
        resources.insert("XObject", Object::Dict(images));

        page.insert(
            "AtelierFlowHash",
            Object::String(PdfString::from_text(&digest(ops.as_bytes()))),
        );
        let data = Object::Reference(update.add(Object::Stream(Stream {
            dict: Dict::new(),
            data: ops.into_bytes().into(),
        })));
        page.insert("Type", name("Page"));
        page.insert("Parent", Object::Reference(pages_ref));
        page.insert("MediaBox", numbers(&[0.0, 0.0, w, h]));
        page.remove(b"CropBox");
        page.remove(b"Rotate");
        page.insert("Resources", Object::Dict(resources));
        page.insert("Contents", data.clone());
        page.insert("AtelierFlowBody", data);
        let reference = if let Some(reference) = previous.and_then(|page| page.obj_ref) {
            update.set(reference, Object::Dict(page));
            reference
        } else {
            update.add(Object::Dict(page))
        };
        kids.push(Object::Reference(reference));
    }
    let mut pages = Dict::new();
    pages.insert("Type", name("Pages"));
    pages.insert("Count", Object::Integer(kids.len() as i64));
    pages.insert("Kids", Object::Array(kids.clone()));
    update.set(pages_ref, Object::Dict(pages));

    let mut project = Dict::new();
    project.insert("Version", Object::Integer(1));
    project.insert("Typeface", name(draft.font.name()));
    project.insert("Blocks", Object::Array(model));
    project.insert("Pages", Object::Array(kids));
    catalog.insert("AtelierProject", Object::Dict(project));
    catalog.insert("AtelierLayout", draft.guides.object());
    update.set(root, Object::Dict(catalog));
    update
        .to_compact_bytes(&excluded)
        .map_err(|e| e.to_string())
}
