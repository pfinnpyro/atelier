//! Lays a document out in pages.
//!
//! Everything becomes strips: a line of text, a table row. The paginator
//! stacks strips down columns and pages, keeping together what asks to be.

use std::collections::HashMap;
use std::rc::Rc;

use crate::fonts::Fonts;
use crate::image::{self, Picture};
use crate::metafile::{self, Seg, Shape};
use crate::model::*;

/// More pages than this is a damaged or hostile file.
const MAX_PAGES: usize = 20_000;
/// Tables inside tables deeper than this are refused.
const MAX_NESTING: usize = 12;
/// Decoded pictures held for the PDF, all together.
const MAX_PICTURE_BYTES: usize = 512 << 20;
type FittedLayout = (Vec<Vec<(usize, u32, f64)>>, f64, f64);

#[derive(Clone, Debug)]
pub enum Op {
    Text {
        x: f64,
        y: f64,
        face: usize,
        size: f64,
        color: Rgb,
        /// Each glyph and how far to move after it.
        glyphs: Vec<(u32, f64)>,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: Rgb,
    },
    /// A stroked straight line from (x, y) to (x2, y2).
    Line {
        x: f64,
        y: f64,
        x2: f64,
        y2: f64,
        width: f64,
        color: Rgb,
    },
    Image {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        id: usize,
        /// Measured from the page instead of from here.
        page: (bool, bool),
    },
    Field {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        name: Rc<str>,
        control: FormControl,
    },
    Link {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        url: Rc<str>,
    },
}

impl Op {
    fn shift(&mut self, dx: f64, dy: f64) {
        match self {
            Op::Text { x, y, .. }
            | Op::Rect { x, y, .. }
            | Op::Link { x, y, .. }
            | Op::Field { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Op::Line { x, y, x2, y2, .. } => {
                *x += dx;
                *y += dy;
                *x2 += dx;
                *y2 += dy;
            }
            Op::Image { x, y, page, .. } => {
                if !page.0 {
                    *x += dx;
                }
                if !page.1 {
                    *y += dy;
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Strip {
    /// Space above, dropped at the top of a page reached by overflow.
    before: f64,
    height: f64,
    ops: Vec<Op>,
    keep: bool,
    notes: Vec<usize>,
    /// Anchors placed with this strip.
    anchors: Vec<Rc<str>>,
    break_before: Option<Break>,
    row: Option<Box<RowStrip>>,
}

#[derive(Clone, Debug)]
struct CellStrip {
    x: f64,
    w: f64,
    strips: Vec<Strip>,
    pad: [f64; 4],
    borders: Borders,
    diagonals: [Option<Border>; 2],
    shade: Option<Rgb>,
    valign: VAlign,
    /// The height of the rows a merged cell covers, with this one.
    tall: f64,
    shade_full_span: bool,
    merge: Merge,
}

#[derive(Clone, Debug)]
struct RowStrip {
    cells: Vec<CellStrip>,
    header: bool,
    splits: bool,
    first: bool,
}

pub struct Page {
    pub section: usize,
    pub width: f64,
    pub height: f64,
    pub ops: Vec<Op>,
}

/// A picture for the PDF: a bitmap, or a drawing made from an EMF or WMF.
pub enum Graphic {
    Raster(Picture),
    Vector(Vector),
}

/// A drawing in its own points, from the top left, downwards.
pub struct Vector {
    pub width: f64,
    pub height: f64,
    pub ops: Vec<VectorOp>,
}

pub enum VectorOp {
    Path {
        segs: Vec<Seg>,
        fill: Option<Rgb>,
        even_odd: bool,
        stroke: Option<(Rgb, f64)>,
    },
    Text {
        x: f64,
        y: f64,
        /// Degrees, counterclockwise.
        angle: f64,
        face: usize,
        size: f64,
        color: Rgb,
        glyphs: Vec<(u32, f64)>,
    },
    Image {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        id: usize,
    },
    Save,
    Restore,
    Transform([f64; 6]),
    Clip {
        segs: Vec<Seg>,
        even_odd: bool,
    },
    Dash(Vec<f64>),
    Alpha(u16, u16),
}

pub struct Output {
    pub pages: Vec<Page>,
    pub fonts: Fonts,
    pub images: Vec<Graphic>,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
struct Glyph {
    gid: u32,
    face: usize,
    size: f64,
    adv: f64,
    c: char,
    style: Rc<Char>,
    note: Option<usize>,
}

#[derive(Clone)]
enum Item {
    Glyph(Glyph),
    Tab(Rc<Char>),
    Break(Break),
    Image(usize, f64, f64),
}

struct Layout<'a> {
    doc: &'a Doc,
    fonts: Fonts,
    images: Vec<Graphic>,
    seen: HashMap<*const u8, Option<usize>>,
    /// The bytes the decoded pictures take so far.
    picture_bytes: usize,
    /// The last picture was left out for being past that limit.
    too_big: bool,
    warnings: Vec<String>,
    page: usize,
    total: usize,
    used_total: bool,
    /// Anchor pages from the previous pass, and those found in this one.
    known: HashMap<Rc<str>, usize>,
    found: HashMap<Rc<str>, usize>,
    used_refs: bool,
    /// A referenced anchor the previous pass did not place.
    unresolved: Option<Rc<str>>,
}

fn height(strips: &[Strip]) -> f64 {
    strips
        .iter()
        .enumerate()
        .map(|(i, s)| s.height + if i > 0 { s.before } else { 0.0 })
        .sum()
}

/// The space before the first strip counts, as in a table cell.
fn full(strips: &[Strip]) -> f64 {
    height(strips) + strips.first().map_or(0.0, |s| s.before)
}

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xff60 | 0x20000..=0x3ffff)
}

fn unshaped(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08ff | 0x0900..=0x0dff | 0x0e00..=0x0eff | 0x0f00..=0x109f | 0x1780..=0x17ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefe)
}

fn border_ops(b: &Borders, x: f64, y: f64, w: f64, h: f64, ops: &mut Vec<Op>) {
    // Solid edges are one rectangle; dashed and dotted edges are a row of them.
    let mut line = |b: Border, x: f64, y: f64, w: f64, h: f64| {
        let (dash, gap) = match b.style {
            BorderStyle::Solid => {
                ops.push(Op::Rect {
                    x,
                    y,
                    w,
                    h,
                    color: b.color,
                });
                return;
            }
            BorderStyle::Dashed => (3.0 * b.width.max(1.0), 2.0 * b.width.max(1.0)),
            BorderStyle::Dotted => (b.width, b.width.max(0.5)),
        };
        let horizontal = w >= h;
        let length = if horizontal { w } else { h };
        let mut at = 0.0;
        while at < length - 0.001 {
            let run = dash.min(length - at);
            let (rx, ry, rw, rh) = if horizontal {
                (x + at, y, run, h)
            } else {
                (x, y + at, w, run)
            };
            ops.push(Op::Rect {
                x: rx,
                y: ry,
                w: rw,
                h: rh,
                color: b.color,
            });
            at += dash + gap;
        }
    };
    if let Some(t) = b[0] {
        line(t, x, y - t.width / 2.0, w, t.width);
    }
    if let Some(l) = b[1] {
        line(l, x - l.width / 2.0, y, l.width, h);
    }
    if let Some(m) = b[2] {
        line(m, x, y + h - m.width / 2.0, w, m.width);
    }
    if let Some(r) = b[3] {
        line(r, x + w - r.width / 2.0, y, r.width, h);
    }
}

impl Layout<'_> {
    fn warn(&mut self, text: &str) {
        if !self.warnings.iter().any(|w| w == text) {
            self.warnings.push(text.to_owned());
        }
    }

    fn picture(&mut self, data: &Rc<[u8]>) -> Option<usize> {
        let key = data.as_ptr();
        if let Some(hit) = self.seen.get(&key) {
            return *hit;
        }
        let made = if metafile::is_metafile(data) {
            self.vector(data)
        } else {
            self.raster(data)
        };
        if made.is_none() && !self.too_big {
            let kind = match data.get(..4) {
                Some([1, 0, 0, 0]) => "EMF",
                Some([0xd7, 0xcd, 0xc6, 0x9a] | [1 | 2, 0, 9, 0]) => "WMF",
                Some(b"II*\0" | b"MM\0*") => "TIFF",
                _ => "unknown format",
            };
            self.warn(&format!(
                "A picture ({kind}) could not be drawn; its space is empty."
            ));
        }
        self.too_big = false;
        self.seen.insert(key, made);
        made
    }

    /// A bitmap decoded for the PDF, within what all of them may take.
    fn raster(&mut self, data: &[u8]) -> Option<usize> {
        if self.picture_bytes.saturating_add(image::read_size(data)) > MAX_PICTURE_BYTES {
            self.warn("Some pictures were left out: together they are too large.");
            self.too_big = true;
            return None;
        }
        let read = image::read(data)?;
        let size = read.data.len() + read.alpha.as_ref().map_or(0, Vec::len);
        if self.picture_bytes.saturating_add(size) > MAX_PICTURE_BYTES {
            self.warn("Some pictures were left out: together they are too large.");
            self.too_big = true;
            return None;
        }
        self.picture_bytes += size;
        self.images.push(Graphic::Raster(read));
        Some(self.images.len() - 1)
    }

    /// An EMF or WMF picture as a drawing, its text set in the fonts here.
    fn vector(&mut self, data: &[u8]) -> Option<usize> {
        let drawing = metafile::read(data)?;
        self.drawing(&drawing)
    }

    fn drawing(&mut self, drawing: &metafile::Drawing) -> Option<usize> {
        if drawing.incomplete {
            self.warn("Parts of an EMF or WMF picture could not be drawn and were left out.");
        }
        let mut ops = Vec::new();
        for shape in &drawing.shapes {
            match shape {
                Shape::Path {
                    segs,
                    fill,
                    even_odd,
                    stroke,
                } => ops.push(VectorOp::Path {
                    segs: segs.clone(),
                    fill: *fill,
                    even_odd: *even_odd,
                    stroke: *stroke,
                }),
                Shape::Bitmap { at, size, data } => {
                    if let Some(id) = self.raster(data) {
                        ops.push(VectorOp::Image {
                            x: at.0,
                            y: at.1,
                            w: size.0,
                            h: size.1,
                            id,
                        });
                    }
                    self.too_big = false;
                }
                Shape::Text(t) => {
                    // A font that cannot be had leaves the words out, not
                    // the picture.
                    let _ = self.vector_text(t, &mut ops);
                }
                Shape::Save => ops.push(VectorOp::Save),
                Shape::Restore => ops.push(VectorOp::Restore),
                Shape::Transform(m) => ops.push(VectorOp::Transform(*m)),
                Shape::Clip { segs, even_odd } => ops.push(VectorOp::Clip {
                    segs: segs.clone(),
                    even_odd: *even_odd,
                }),
                Shape::Dash(d) => ops.push(VectorOp::Dash(d.clone())),
                Shape::Alpha(f, s) => ops.push(VectorOp::Alpha(*f, *s)),
            }
        }
        self.images.push(Graphic::Vector(Vector {
            width: drawing.width,
            height: drawing.height,
            ops,
        }));
        Some(self.images.len() - 1)
    }

    fn vector_text(&mut self, t: &metafile::Text, ops: &mut Vec<VectorOp>) -> Result<(), String> {
        if let Some((width, height, fit)) = t.fit {
            return self.vector_fitted_text(t, width, height, fit, ops);
        }
        let first = self.fonts.face(&t.family, t.bold, t.italic)?;
        let (ascent, descent) = {
            let f = &self.fonts.faces[first];
            (f.ascent, f.descent)
        };
        let size = if t.cell && ascent + descent > 0.0 {
            t.size / (ascent + descent)
        } else {
            t.size
        };
        if !(size.is_finite() && size > 0.0) {
            return Ok(());
        }
        let mut glyphs = Vec::with_capacity(t.text.len());
        for (i, c) in t.text.iter().enumerate() {
            if *c < ' ' {
                continue;
            }
            let (face, gid) = self.fonts.glyph(&t.family, t.bold, t.italic, *c)?;
            let own = self.fonts.faces[face].advance(gid) * size;
            let adv = t
                .advances
                .as_ref()
                .and_then(|a| a.get(i).copied())
                .filter(|v| v.is_finite())
                .unwrap_or(own);
            glyphs.push((face, gid, adv));
        }
        let width: f64 = glyphs.iter().map(|g| g.2).sum();
        let (sin, cos) = t.angle.to_radians().sin_cos();
        // Along the line, and down from it, on a page that runs down.
        let along = (cos, -sin);
        let down = (sin, cos);
        let back = match t.across {
            1 => width / 2.0,
            2 => width,
            _ => 0.0,
        };
        let drop = match t.down {
            0 => ascent * size,
            2 => -descent * size,
            _ => 0.0,
        };
        let start = (
            t.at.0 - along.0 * back + down.0 * drop,
            t.at.1 - along.1 * back + down.1 * drop,
        );
        let (mut x, mut y) = start;
        let mut run: Vec<(u32, f64)> = Vec::new();
        let mut run_face = None;
        let mut run_at = start;
        let mut flush = |face: Option<usize>, at: (f64, f64), run: &mut Vec<(u32, f64)>| {
            if let Some(face) = face.filter(|_| !run.is_empty()) {
                ops.push(VectorOp::Text {
                    x: at.0,
                    y: at.1,
                    angle: t.angle,
                    face,
                    size,
                    color: t.color,
                    glyphs: std::mem::take(run),
                });
            }
        };
        for (face, gid, adv) in glyphs {
            if run_face != Some(face) {
                flush(run_face, run_at, &mut run);
                run_face = Some(face);
                run_at = (x, y);
            }
            run.push((gid, adv));
            x += along.0 * adv;
            y += along.1 * adv;
        }
        flush(run_face, run_at, &mut run);
        // Lines under and through, as thin filled bands along the text.
        let thick = (size / 18.0).max(0.25);
        let at = |a: f64, d: f64| {
            (
                start.0 + along.0 * a + down.0 * d,
                start.1 + along.1 * a + down.1 * d,
            )
        };
        for (on, offset) in [(t.underline, size * 0.12), (t.strike, -size * 0.3)] {
            if on {
                ops.push(VectorOp::Path {
                    segs: vec![
                        Seg::Move(at(0.0, offset)),
                        Seg::Line(at(width, offset)),
                        Seg::Line(at(width, offset + thick)),
                        Seg::Line(at(0.0, offset + thick)),
                        Seg::Close,
                    ],
                    fill: Some(t.color),
                    even_odd: false,
                    stroke: None,
                });
            }
        }
        Ok(())
    }

    fn vector_fitted_text(
        &mut self,
        t: &metafile::Text,
        box_width: f64,
        box_height: f64,
        fit: u8,
        ops: &mut Vec<VectorOp>,
    ) -> Result<(), String> {
        let first = self.fonts.face(&t.family, t.bold, t.italic)?;
        let (ascent, descent) = {
            let f = &self.fonts.faces[first];
            (f.ascent, f.descent)
        };
        let mut glyphs = Vec::with_capacity(t.text.len());
        for c in &t.text {
            if *c < ' ' {
                continue;
            }
            let (face, gid) = self.fonts.glyph(&t.family, t.bold, t.italic, *c)?;
            glyphs.push((face, gid, *c));
        }
        if glyphs.is_empty() {
            return Ok(());
        }
        let natural = t.size.clamp(1.0, 400.0);

        let fits = |self_: &mut Self, size: f64| -> Result<FittedLayout, String> {
            let mut line_glyphs = Vec::new();
            let mut all: Vec<(usize, u32, f64)> = Vec::with_capacity(glyphs.len());
            for (face, gid, _) in &glyphs {
                all.push((*face, *gid, self_.fonts.faces[*face].advance(*gid) * size));
            }
            if fit == 2 {
                let mut start = 0;
                while start < all.len() {
                    let mut end = start;
                    let mut width = 0.0;
                    while end < all.len() {
                        let next = width + all[end].2;
                        if next > box_width && end > start {
                            break;
                        }
                        width = next;
                        end += 1;
                    }
                    if end == start {
                        end += 1;
                    }
                    if end < all.len() {
                        let chars = &t.text[start..end];
                        if let Some(relative) = chars.iter().rposition(|c| c.is_whitespace()) {
                            let stop = start + relative + 1;
                            if stop > start {
                                end = stop;
                            }
                        }
                    }
                    let line_width: f64 = all[start..end].iter().map(|g| g.2).sum();
                    line_glyphs.push(all[start..end].to_vec());
                    let _ = line_width;
                    start = end;
                    while start < all.len() && t.text[start].is_whitespace() {
                        start += 1;
                    }
                }
            } else {
                line_glyphs.push(all);
            }
            let max_width = line_glyphs
                .iter()
                .map(|line| line.iter().map(|g| g.2).sum())
                .fold(0.0f64, f64::max);
            let line_height = ((ascent + descent).max(1.0) * size).max(size);
            let line_count = line_glyphs.len();
            Ok((line_glyphs, max_width, line_height * line_count as f64))
        };

        let mut lo = 1.0f64;
        let mut hi = natural;
        for _ in 0..16 {
            let mid = (lo + hi) / 2.0;
            let (_, width, height) = fits(&mut *self, mid)?;
            if width <= box_width && height <= box_height {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let size = lo;
        let (lines, _, block_height) = fits(&mut *self, size)?;
        let line_height = ((ascent + descent).max(1.0) * size).max(size);
        let top = match t.down {
            0 => t.at.1,
            1 => t.at.1 + (box_height - block_height) / 2.0,
            _ => t.at.1 + box_height - block_height,
        };
        for (line_index, line) in lines.into_iter().enumerate() {
            let width: f64 = line.iter().map(|g| g.2).sum();
            let x = match t.across {
                1 => t.at.0 + (box_width - width) / 2.0,
                2 => t.at.0 + box_width - width,
                _ => t.at.0,
            };
            let y = top + ascent * size + line_index as f64 * line_height;
            let mut run_face = None;
            let mut run_at = (x, y);
            let mut run = Vec::new();
            let mut advance_x = x;
            for (face, gid, advance) in line {
                if run_face != Some(face) {
                    if let Some(face) = run_face.filter(|_| !run.is_empty()) {
                        ops.push(VectorOp::Text {
                            x: run_at.0,
                            y: run_at.1,
                            angle: t.angle,
                            face,
                            size,
                            color: t.color,
                            glyphs: std::mem::take(&mut run),
                        });
                    }
                    run_face = Some(face);
                    run_at = (advance_x, y);
                }
                run.push((gid, advance));
                advance_x += advance;
            }
            if let Some(face) = run_face.filter(|_| !run.is_empty()) {
                ops.push(VectorOp::Text {
                    x: run_at.0,
                    y: run_at.1,
                    angle: t.angle,
                    face,
                    size,
                    color: t.color,
                    glyphs: run,
                });
            }
        }
        Ok(())
    }

    fn glyphs(
        &mut self,
        text: &str,
        style: &Rc<Char>,
        note: Option<usize>,
        out: &mut Vec<Item>,
    ) -> Result<(), String> {
        if style.hidden {
            return Ok(());
        }
        let base = match style.rise {
            0 => style.size,
            _ => style.size * 0.65,
        };
        for c in text.chars() {
            let (upper, small) = (
                style.caps || style.small_caps,
                style.small_caps && !style.caps,
            );
            let shrink = small && c.is_lowercase();
            let many: Vec<char> = if upper {
                c.to_uppercase().collect()
            } else {
                vec![c]
            };
            for c in many {
                match c {
                    '\t' => out.push(Item::Tab(style.clone())),
                    '\n' => out.push(Item::Break(Break::Line)),
                    '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{feff}' => {}
                    c if c < ' ' => {}
                    c => {
                        if unshaped(c) {
                            self.warn(
                                "Arabic, Hebrew, Indic or Southeast Asian text is not shaped or reordered.",
                            );
                        }
                        let (face, gid) =
                            self.fonts.glyph(&style.font, style.bold, style.italic, c)?;
                        let size = if shrink { base * 0.8 } else { base };
                        let adv = self.fonts.faces[face].advance(gid) * size + style.spacing;
                        out.push(Item::Glyph(Glyph {
                            gid,
                            face,
                            size,
                            adv,
                            c,
                            style: style.clone(),
                            note,
                        }));
                    }
                }
            }
        }
        Ok(())
    }

    /// Ascent, descent and line height of a style's own font.
    fn metrics(&mut self, style: &Char) -> Result<(f64, f64, f64), String> {
        let f = self.fonts.face(&style.font, style.bold, style.italic)?;
        let f = &self.fonts.faces[f];
        Ok((
            f.ascent * style.size,
            f.descent * style.size,
            f.line * style.size,
        ))
    }

    fn para(&mut self, p: &Para, width: f64) -> Result<Vec<Strip>, String> {
        let mut items = Vec::new();
        let mut floats = Vec::new();
        if let Some(l) = &p.label {
            self.glyphs(&l.text, &l.char, None, &mut items)?;
            if l.tab {
                items.push(Item::Tab(l.char.clone()));
            } else {
                self.glyphs(" ", &l.char, None, &mut items)?;
            }
        }
        let label = items.len();
        for run in &p.runs {
            match run {
                Inline::Text(t, s) => self.glyphs(t, s, None, &mut items)?,
                Inline::Tab(s) if !s.hidden => items.push(Item::Tab(s.clone())),
                Inline::Tab(_) => {}
                Inline::Break(b) => items.push(Item::Break(*b)),
                Inline::Field(f, s) => {
                    let n = match f {
                        Field::Page => self.page,
                        Field::Pages => {
                            self.used_total = true;
                            self.total
                        }
                    };
                    self.glyphs(&n.to_string(), s, None, &mut items)?;
                }
                Inline::PageRef(name, s) => {
                    self.used_refs = true;
                    let n = match self.known.get(name) {
                        Some(n) => n.to_string(),
                        None => {
                            self.unresolved.get_or_insert_with(|| name.clone());
                            "?".to_string()
                        }
                    };
                    self.glyphs(&n, s, None, &mut items)?;
                }
                Inline::Note(mark, i, s) => {
                    let mut s = (**s).clone();
                    s.rise = 1;
                    self.glyphs(mark, &Rc::new(s), Some(*i), &mut items)?;
                }
                Inline::Drawing(d) => {
                    let key = Rc::as_ptr(d) as *const u8;
                    let id = match self.seen.get(&key) {
                        Some(hit) => *hit,
                        None => {
                            let made = self.drawing(d);
                            self.seen.insert(key, made);
                            made
                        }
                    }
                    .unwrap_or(usize::MAX);
                    if id == usize::MAX && self.doc.strict_layout {
                        return Err("a canvas could not be drawn".into());
                    }
                    let room = (width - p.left - p.right).max(10.0);
                    let k = (room / d.width.max(0.1)).min(1.0);
                    items.push(Item::Image(id, d.width * k, d.height * k));
                }
                Inline::Image(im) => {
                    let id = self.picture(&im.data).unwrap_or(usize::MAX);
                    if id == usize::MAX && self.doc.strict_layout {
                        return Err(format!(
                            "{}: unreadable image or image budget exceeded",
                            p.origin.as_deref().unwrap_or("image")
                        ));
                    }
                    match im.place {
                        Some(at) => floats.push((id, im, at)),
                        None => {
                            let room = (width - p.left - p.right).max(10.0);
                            let k = (room / im.width.max(0.1)).min(1.0);
                            items.push(Item::Image(id, im.width * k, im.height * k));
                        }
                    }
                }
            }
        }
        let mut strips = self.lines(p, &items, label, width)?;
        for (id, im, at) in floats {
            if id != usize::MAX {
                strips[0].ops.push(Op::Image {
                    x: at.x,
                    y: at.y,
                    w: im.width,
                    h: im.height,
                    id,
                    page: (at.from_page_x, at.from_page_y),
                });
            }
        }
        if let Some(area) = &p.signature {
            let mut ops = Vec::new();
            let mut top = 0.0;
            for strip in &strips {
                top += strip.before;
                paint(strip, &mut ops, 0.0, top);
                top += strip.height;
            }
            if !p.runs.is_empty() {
                top += 4.0;
            } else {
                top = 0.0;
            }
            if let Some(im) = &area.image {
                let id = self.picture(&im.data).ok_or_else(|| {
                    format!(
                        "{}: unreadable signature image or image budget exceeded",
                        p.origin.as_deref().unwrap_or("signature")
                    )
                })?;
                ops.push(Op::Image {
                    x: 0.0,
                    y: top + area.height - im.height,
                    w: im.width,
                    h: im.height,
                    id,
                    page: (false, false),
                });
            }
            if let Some(name) = &area.name {
                ops.push(Op::Field {
                    x: 0.0,
                    y: top,
                    w: area.width,
                    h: area.height,
                    name: name.clone(),
                    control: FormControl::Signature,
                });
            }
            ops.push(Op::Rect {
                x: 0.0,
                y: top + area.height,
                w: area.width,
                h: 0.65,
                color: [0; 3],
            });
            strips = vec![Strip {
                height: top + area.height + 0.65,
                ops,
                ..Default::default()
            }];
        }
        if let Some(checkbox) = &p.checkbox {
            let first = &mut strips[0];
            let height = if p.runs.is_empty() {
                checkbox.size
            } else {
                first.height.max(checkbox.size)
            };
            for op in &mut first.ops {
                op.shift(0.0, (height - first.height) / 2.0);
            }
            first.height = height;
            first.ops.push(Op::Field {
                x: 0.0,
                y: (height - checkbox.size) / 2.0,
                w: checkbox.size,
                h: checkbox.size,
                name: checkbox.name.clone(),
                control: FormControl::Checkbox {
                    checked: checkbox.checked,
                    tooltip: checkbox.tooltip.clone(),
                },
            });
        }
        let n = strips.len();
        if let Some(anchor) = &p.anchor {
            strips[0].anchors.push(anchor.clone());
        }
        if p.page_break {
            strips[0].break_before = Some(Break::Page);
        }
        strips[0].before += p.before;
        for (i, s) in strips.iter_mut().enumerate() {
            let last = i + 1 == n;
            s.keep |= if last {
                p.keep_next
            } else {
                p.keep_lines || (p.widow && (i == 0 || i + 2 == n))
            };
            let mut b = p.borders;
            if i > 0 {
                b[0] = None;
            }
            if !last {
                b[2] = None;
            }
            let space = |b: Option<Border>| b.map_or(0.0, |b| b.space);
            let (l, r) = (space(p.borders[1]), space(p.borders[3]));
            let (t, m) = (space(b[0]), space(b[2]));
            if let Some(color) = p.shade {
                let rect = Op::Rect {
                    x: p.left - l,
                    y: -t,
                    w: width - p.left - p.right + l + r,
                    h: s.height + t + m,
                    color,
                };
                s.ops.insert(0, rect);
            }
            let mut ops = Vec::new();
            border_ops(
                &b,
                p.left - l,
                -t,
                width - p.left - p.right + l + r,
                s.height + t + m,
                &mut ops,
            );
            s.ops.extend(ops);
        }
        if let Some(b) = p.borders[0] {
            strips[0].before += b.space + b.width;
        }
        if let Some(b) = p.borders[2] {
            strips[n - 1].height += b.space + b.width;
        }
        Ok(strips)
    }

    fn lines(
        &mut self,
        p: &Para,
        items: &[Item],
        label: usize,
        width: f64,
    ) -> Result<Vec<Strip>, String> {
        let right = (width - p.right).max(p.left + 4.0);
        let step = if self.doc.default_tab > 1.0 {
            self.doc.default_tab
        } else {
            36.0
        };
        let mark = self.metrics(&p.mark)?;
        let mut strips = Vec::new();
        let mut i = 0;
        let mut pending = None;
        loop {
            let start = i;
            let mut x = if start == 0 { p.left + p.first } else { p.left };
            let x0 = x;
            let mut xs: Vec<f64> = Vec::new();
            let mut opportunity = None;
            let mut leaders = Vec::new();
            let mut end = None;
            let mut after_tab = start;
            while i < items.len() {
                xs.push(x);
                match &items[i] {
                    Item::Break(_) => {
                        end = Some(i + 1);
                        break;
                    }
                    Item::Tab(style) => {
                        let custom = p.tabs.iter().find(|t| t.at > x + 0.01).copied();
                        // A hanging indent is itself a stop.
                        let hang = (p.first < 0.0 || start < label) && x + 0.01 < p.left;
                        let custom = custom.filter(|t| !hang || t.at < p.left);
                        let tab = custom.unwrap_or(Tab {
                            at: if hang {
                                p.left
                            } else {
                                ((x + 0.01) / step).floor() * step + step
                            },
                            kind: TabKind::Left,
                            leader: None,
                        });
                        let (mut seg, mut point) = (0.0, None);
                        for it in &items[i + 1..] {
                            match it {
                                Item::Glyph(g) => {
                                    if g.c == '.' && point.is_none() {
                                        point = Some(seg);
                                    }
                                    seg += g.adv;
                                }
                                Item::Image(_, w, _) => seg += w,
                                _ => break,
                            }
                        }
                        let to = match tab.kind {
                            TabKind::Left => tab.at,
                            TabKind::Center => tab.at - seg / 2.0,
                            TabKind::Right => tab.at.min(right.max(tab.at)) - seg,
                            TabKind::Decimal => tab.at - point.unwrap_or(seg),
                        };
                        let next = to.max(x);
                        if next > right + 0.5 && i > start && custom.is_none() {
                            xs.pop();
                            end = Some(i);
                            break;
                        }
                        if let Some(c) = tab.leader {
                            leaders.push((x, next, c, style.clone()));
                        }
                        x = next;
                        i += 1;
                        after_tab = i;
                        opportunity = Some(i);
                    }
                    Item::Image(_, w, _) => {
                        if x + w > right + 0.01 && i > start {
                            xs.pop();
                            end = Some(opportunity.filter(|o| *o > start).unwrap_or(i));
                            break;
                        }
                        x += w;
                        i += 1;
                        opportunity = Some(i);
                    }
                    Item::Glyph(g) => {
                        if cjk(g.c) && i > start && !"、。，．！？」』）】".contains(g.c)
                        {
                            opportunity = Some(i);
                        }
                        let trailing = g.c == ' ' || g.c == '\u{3000}';
                        if !trailing && x + g.adv > right + 0.01 && i > start {
                            xs.pop();
                            end = Some(opportunity.filter(|o| *o > start).unwrap_or(i));
                            break;
                        }
                        if self.doc.strict_layout && !trailing && x + g.adv > right + 0.01 {
                            return Err(
                                "paragraph indentation leaves too little room for a glyph".into()
                            );
                        }
                        x += g.adv;
                        i += 1;
                        if trailing || matches!(g.c, '-' | '\u{2013}' | '\u{2014}') || cjk(g.c) {
                            opportunity = Some(i);
                        }
                    }
                }
            }
            let stop = end.unwrap_or(items.len());
            xs.truncate(stop - start);
            i = stop;
            let line = &items[start..stop];
            let forced = match line.last() {
                Some(Item::Break(b)) => Some(*b),
                _ => None,
            };
            let last = stop >= items.len() && forced != Some(Break::Line);
            leaders.retain(|l| l.0 <= xs.last().copied().unwrap_or(x0));

            // The line's size, from what is on it.
            let (mut asc, mut desc, mut tall) = (0.0f64, 0.0f64, 0.0f64);
            let mut any = false;
            let mut image_height = 0.0f64;
            for it in line {
                match it {
                    Item::Glyph(g) => {
                        let f = &self.fonts.faces[g.face];
                        let s = g.style.size;
                        // A symbol drawn from a fallback font does not
                        // make its line taller than its own style would.
                        asc = asc.max(f.ascent * s);
                        desc = desc.max(f.descent * s);
                        tall = tall.max(f.line * s);
                        any = true;
                    }
                    Item::Image(_, _, h) => {
                        image_height = image_height.max(*h);
                        any = true;
                    }
                    _ => {}
                }
            }
            if !any || tall == 0.0 {
                (asc, desc, tall) = mark;
            } else if strips.is_empty() && p.gutter_label.is_some() {
                asc = asc.max(mark.0);
                desc = desc.max(mark.1);
                tall = tall.max(mark.2);
            }
            let natural = tall.max(image_height + desc);
            let pad = (tall - asc - desc).max(0.0);
            let box_height = match p.leading {
                Leading::Multiple(m) => {
                    if image_height > tall {
                        natural + tall * (m - 1.0).max(0.0)
                    } else {
                        natural * m
                    }
                }
                Leading::Exact(h) => h,
                Leading::AtLeast(h) => natural.max(h),
            };
            // Extra leading goes above the text, as Word puts it, except
            // the proportional kind, which goes below.
            let baseline = match p.leading {
                Leading::Exact(h) => h - desc - (h - asc - desc) * 0.2,
                Leading::Multiple(m) if m < 1.0 => (box_height - desc - pad / 2.0).max(0.0),
                Leading::Multiple(_) => asc.max(image_height) + pad / 2.0,
                Leading::AtLeast(_) => box_height - desc - pad / 2.0,
            };

            // Alignment.
            let mut ink = line.len();
            while ink > 0 {
                match &line[ink - 1] {
                    Item::Glyph(g) if g.c == ' ' || g.c == '\u{3000}' => ink -= 1,
                    Item::Break(_) => ink -= 1,
                    _ => break,
                }
            }
            let advance = |it: &Item| match it {
                Item::Glyph(g) => g.adv,
                Item::Image(_, w, _) => *w,
                _ => 0.0,
            };
            let reach = if ink > 0 {
                xs[ink - 1] + advance(&line[ink - 1])
            } else {
                x0
            };
            let slack = (right - reach).max(0.0);
            match p.align {
                Align::Left => {}
                Align::Center => xs.iter_mut().for_each(|x| *x += slack / 2.0),
                Align::Right => xs.iter_mut().for_each(|x| *x += slack),
                Align::Justify if !last && forced.is_none() => {
                    let from = (after_tab.saturating_sub(start)).min(ink);
                    let from = from.max(label.saturating_sub(start).min(ink));
                    let space =
                        |it: &Item| matches!(it, Item::Glyph(g) if g.c == ' ' || g.c == '\u{a0}');
                    let gaps = line[from..ink].iter().filter(|it| space(it)).count();
                    if gaps > 0 {
                        let each = slack / gaps as f64;
                        let mut add = 0.0;
                        for k in from..line.len() {
                            xs[k] += add;
                            if k < ink && space(&line[k]) {
                                add += each;
                            }
                        }
                    }
                }
                Align::Justify => {}
            }

            let mut s = Strip {
                height: box_height,
                break_before: pending.take(),
                ..Strip::default()
            };
            if strips.is_empty()
                && let Some((label, left)) = &p.gutter_label
            {
                let mut marker = Vec::new();
                self.glyphs(&label.text, &label.char, None, &mut marker)?;
                let mut x = *left;
                let positions: Vec<_> = marker
                    .iter()
                    .map(|item| {
                        let at = x;
                        if let Item::Glyph(glyph) = item {
                            x += glyph.adv;
                        }
                        at
                    })
                    .collect();
                self.draw(&marker, &positions, baseline, box_height, &mut s);
            }
            self.draw(line, &xs, baseline, box_height, &mut s);
            for (from, to, c, style) in leaders {
                let (face, gid) = self.fonts.glyph(&style.font, style.bold, style.italic, c)?;
                let adv = self.fonts.faces[face].advance(gid) * style.size;
                let shift = if p.align == Align::Center {
                    slack / 2.0
                } else {
                    0.0
                };
                let n = ((to - from) / adv.max(0.5)).floor() as usize;
                if n > 0 && n < 2000 {
                    s.ops.push(Op::Text {
                        x: shift + to - n as f64 * adv,
                        y: baseline,
                        face,
                        size: style.size,
                        color: style.color.unwrap_or_default(),
                        glyphs: vec![(gid, adv); n],
                    });
                }
            }
            if let Some(b @ (Break::Page | Break::Column)) = forced {
                // A break alone on its line takes no room of its own
                // when the paragraph goes on after it.
                if ink == 0 && stop < items.len() {
                    s.height = 0.0;
                }
                pending = Some(b);
            }
            strips.push(s);
            if stop >= items.len() {
                if let Some(b) = pending.take() {
                    strips.push(Strip {
                        break_before: Some(b),
                        ..Strip::default()
                    });
                } else if forced == Some(Break::Line) {
                    strips.push(Strip {
                        height: mark.2,
                        ..Strip::default()
                    });
                }
                break;
            }
        }
        Ok(strips)
    }

    fn draw(&mut self, line: &[Item], xs: &[f64], baseline: f64, tall: f64, s: &mut Strip) {
        let mut k = 0;
        while k < line.len() {
            match &line[k] {
                Item::Image(id, w, h) => {
                    if *id != usize::MAX {
                        s.ops.push(Op::Image {
                            x: xs[k],
                            y: baseline - h,
                            w: *w,
                            h: *h,
                            id: *id,
                            page: (false, false),
                        });
                    }
                    k += 1;
                }
                Item::Glyph(g) => {
                    let from = k;
                    let mut glyphs: Vec<(u32, f64)> = Vec::new();
                    while let Some(Item::Glyph(n)) = line.get(k) {
                        if n.face != g.face
                            || n.size != g.size
                            || !(Rc::ptr_eq(&n.style, &g.style) || n.style == g.style)
                        {
                            break;
                        }
                        if let Some(i) = n.note {
                            if s.notes.last() != Some(&i) {
                                s.notes.push(i);
                            }
                        }
                        if k > from {
                            if let Some(l) = glyphs.last_mut() {
                                l.1 = xs[k] - xs[k - 1];
                            }
                        }
                        glyphs.push((n.gid, n.adv));
                        k += 1;
                    }
                    let (x, w) = (xs[from], glyphs.iter().map(|g| g.1).sum::<f64>());
                    let st = &g.style;
                    let color = st.color.unwrap_or_default();
                    if let Some(back) = st.back {
                        let rect = Op::Rect {
                            x,
                            y: 0.0,
                            w,
                            h: tall,
                            color: back,
                        };
                        s.ops.push(rect);
                    }
                    let y = baseline - f64::from(st.rise.max(0)) * st.size * 0.35
                        + f64::from((-st.rise).max(0)) * st.size * 0.14;
                    s.ops.push(Op::Text {
                        x,
                        y,
                        face: g.face,
                        size: g.size,
                        color,
                        glyphs,
                    });
                    let thick = (st.size / 18.0).max(0.4);
                    if st.underline {
                        s.ops.push(Op::Rect {
                            x,
                            y: baseline + st.size * 0.1,
                            w,
                            h: thick,
                            color,
                        });
                    }
                    if st.strike {
                        s.ops.push(Op::Rect {
                            x,
                            y: y - g.size * 0.28,
                            w,
                            h: thick,
                            color,
                        });
                    }
                    if let Some(url) = &st.link {
                        s.ops.push(Op::Link {
                            x,
                            y: 0.0,
                            w,
                            h: tall,
                            url: url.clone(),
                        });
                    }
                }
                _ => k += 1,
            }
        }
    }

    fn blocks(&mut self, blocks: &[Block], width: f64, depth: usize) -> Result<Vec<Strip>, String> {
        let mut out = Vec::new();
        let mut gap = 0.0;
        for (i, b) in blocks.iter().enumerate() {
            let (strips, after) = self.block(blocks, i, width, depth)?;
            let at = out.len();
            out.extend(strips);
            if let Some(s) = out.get_mut(at) {
                // Space between paragraphs: the larger of the two wins.
                s.before = if matches!(b, Block::Para(_)) && !self.doc.add_space {
                    s.before.max(gap)
                } else {
                    s.before + gap
                };
            }
            gap = after;
        }
        if let Some(l) = out.last_mut() {
            l.height += gap;
        }
        Ok(out)
    }

    /// One block's strips, and the space wanted after it.
    fn block(
        &mut self,
        blocks: &[Block],
        i: usize,
        width: f64,
        depth: usize,
    ) -> Result<(Vec<Strip>, f64), String> {
        let near = |j: Option<usize>| match j.and_then(|j| blocks.get(j)) {
            Some(Block::Para(p)) => Some(p),
            _ => None,
        };
        match &blocks[i] {
            Block::Para(p) => {
                let same = |q: Option<&Para>| q.is_some_and(|q| q.style == p.style);
                let (prev, next) = (near(i.checked_sub(1)), near(Some(i + 1)));
                // Paragraphs bordered alike share one box.
                let boxed = p.borders.iter().any(Option::is_some);
                let joins = |q: Option<&Para>| {
                    boxed
                        && q.is_some_and(|q| {
                            q.borders == p.borders && q.left == p.left && q.right == p.right
                        })
                };
                let (join_prev, join_next) = (joins(prev), joins(next));
                let mut q;
                let mut p = p;
                if join_prev || join_next || (p.contextual && same(prev)) {
                    q = p.clone();
                    if join_prev {
                        q.borders[0] = None;
                    }
                    if join_next {
                        q.borders[2] = None;
                    }
                    if p.contextual && same(prev) {
                        q.before = 0.0;
                    }
                    p = &q;
                }
                let strips = self.para(p, width)?;
                let after = if p.contextual && same(next) {
                    0.0
                } else {
                    p.after
                };
                Ok((strips, after))
            }
            Block::Table(t) => Ok((self.table(t, width, depth)?, 0.0)),
        }
    }

    fn table(&mut self, t: &Table, width: f64, depth: usize) -> Result<Vec<Strip>, String> {
        if depth >= MAX_NESTING {
            return Err("the document's tables are nested too deeply".into());
        }
        let span = |c: &Cell| c.span.max(1);
        let columns = t
            .rows
            .iter()
            .map(|r| r.skip + r.cells.iter().map(span).sum::<usize>())
            .max()
            .unwrap_or(0)
            .min(4096);
        let mut grid: Vec<f64> = t.grid.iter().copied().take(columns).collect();
        if grid.iter().sum::<f64>() < 1.0 {
            grid = vec![width / columns.max(1) as f64; columns];
        }
        while grid.len() < columns {
            grid.push(36.0);
        }
        let total: f64 = grid.iter().sum();
        // Nested tables may not spill out of their cell.
        if depth > 0 && total > width {
            grid.iter_mut().for_each(|g| *g *= width / total);
        }
        let total: f64 = grid.iter().sum();
        let left = match t.align {
            Align::Center => (width - total) / 2.0,
            Align::Right => width - total,
            _ => t.indent,
        };
        let edge = |i: usize| left + grid.iter().take(i).sum::<f64>();

        let mut rows: Vec<(f64, RowStrip, bool)> = Vec::new();
        // For each merged cell still open: its row and cell, and its column.
        let mut open: HashMap<usize, (usize, usize)> = HashMap::new();
        let mut merges: Vec<(usize, usize, usize)> = Vec::new();
        for (ri, row) in t.rows.iter().enumerate() {
            let mut col = row.skip;
            let mut cells = Vec::new();
            let mut high = 0.0f64;
            let mut notes_keep = false;
            for c in &row.cells {
                let (x, w) = (edge(col), edge(col + span(c)) - edge(col));
                let inner = (w - c.pad[1] - c.pad[3]).max(4.0);
                let strips = if c.merge == Merge::Continue {
                    Vec::new()
                } else {
                    self.blocks(&c.blocks, inner, depth + 1)?
                };
                match c.merge {
                    Merge::None => {
                        open.remove(&col);
                        high = high.max(full(&strips) + c.pad[0] + c.pad[2]);
                    }
                    Merge::Start => {
                        open.insert(col, (ri, cells.len()));
                        merges.push((ri, cells.len(), ri));
                    }
                    Merge::Continue => {
                        notes_keep = true;
                        if let Some(at) = open.get(&col) {
                            if let Some(m) = merges.iter_mut().rev().find(|m| (m.0, m.1) == *at) {
                                m.2 = ri;
                            }
                        }
                    }
                }
                cells.push(CellStrip {
                    x,
                    w,
                    strips,
                    pad: c.pad,
                    borders: c.borders,
                    diagonals: c.diagonals,
                    shade: c.shade,
                    valign: c.valign,
                    tall: 0.0,
                    shade_full_span: self.doc.strict_layout && c.merge == Merge::Start,
                    merge: c.merge,
                });
                col += span(c);
            }
            let h = if row.exact && row.height > 0.0 {
                row.height
            } else {
                high.max(row.height).max(1.0)
            };
            // A row goes on the page its merged cells started on.
            if notes_keep {
                if let Some(l) = rows.last_mut() {
                    l.2 = true;
                }
            }
            rows.push((
                h,
                RowStrip {
                    cells,
                    header: row.header && rows.iter().all(|r| r.1.header),
                    splits: !row.whole && !row.exact,
                    first: ri == 0,
                },
                false,
            ));
        }
        for (ri, row) in t.rows.iter().enumerate() {
            let end = (ri + row.keep_with).min(rows.len().saturating_sub(1));
            for kept in rows.iter_mut().take(end).skip(ri) {
                kept.2 = true;
            }
        }
        for (from, cell, to) in merges {
            let c = &rows[from].1.cells[cell];
            let need = full(&c.strips) + c.pad[0] + c.pad[2];
            let have: f64 = rows[from..=to].iter().map(|r| r.0).sum();
            if need > have {
                rows[to].0 += need - have;
            }
            let tall: f64 = rows[from..=to].iter().map(|r| r.0).sum();
            rows[from].1.cells[cell].tall = tall;
            // The bottom border belongs to the last row's continuation.
            if to > from {
                let bottom = rows[from].1.cells[cell].borders[2].take();
                if self.doc.strict_layout {
                    let start = &rows[from].1.cells[cell];
                    let (x, left, right) = (start.x, start.borders[1], start.borders[3]);
                    for (i, (_, row, _)) in rows[from + 1..=to].iter_mut().enumerate() {
                        if let Some(next) = row
                            .cells
                            .iter_mut()
                            .find(|c| c.x == x && c.merge == Merge::Continue)
                        {
                            next.borders[1] = left;
                            next.borders[3] = right;
                            if from + i + 1 == to {
                                next.borders[2] = bottom;
                            }
                        }
                    }
                }
            }
        }
        if self.doc.strict_layout {
            let header_count = rows.iter().take_while(|row| row.1.header).count();
            for (index, (_, _, keep)) in rows.iter_mut().take(header_count).enumerate() {
                *keep |= index + 1 < header_count || header_count < t.rows.len();
            }
        }
        Ok(rows
            .into_iter()
            .map(|(h, row, keep)| {
                // A row that covers merged cells is not split across pages.
                let mut row = row;
                if row.cells.iter().any(|c| c.merge != Merge::None) {
                    row.splits = false;
                }
                Strip {
                    height: h,
                    keep,
                    notes: row
                        .cells
                        .iter()
                        .flat_map(|c| c.strips.iter().flat_map(|s| s.notes.clone()))
                        .collect(),
                    row: Some(Box::new(row)),
                    ..Strip::default()
                }
            })
            .collect())
    }
}

/// A strip's drawing, from its top left.
fn paint(s: &Strip, out: &mut Vec<Op>, x: f64, y: f64) {
    for op in &s.ops {
        let mut op = op.clone();
        op.shift(x, y);
        out.push(op);
    }
    let Some(row) = &s.row else {
        return;
    };
    for c in &row.cells {
        let tall = if c.tall > s.height { c.tall } else { s.height };
        if let Some(color) = c.shade {
            out.push(Op::Rect {
                x: x + c.x,
                y,
                w: c.w,
                h: if c.shade_full_span { tall } else { s.height },
                color,
            });
        }
        let room = tall - c.pad[0] - c.pad[2] - full(&c.strips);
        let mut at = y
            + c.pad[0]
            + match c.valign {
                VAlign::Top => 0.0,
                VAlign::Middle => room.max(0.0) / 2.0,
                VAlign::Bottom => room.max(0.0),
            };
        for s in &c.strips {
            at += s.before;
            paint(s, out, x + c.x + c.pad[1], at);
            at += s.height;
        }
    }
    for c in &row.cells {
        let mut b = c.borders;
        if c.merge == Merge::Continue {
            b[0] = None;
        }
        border_ops(&b, x + c.x, y, c.w, s.height, out);
        if c.merge != Merge::Continue {
            let h = if c.merge == Merge::Start {
                c.tall
            } else {
                s.height
            };
            let (l, r) = (x + c.x, x + c.x + c.w);
            for (d, (y1, y2)) in c.diagonals.iter().zip([(y, y + h), (y + h, y)]) {
                // In PDF, a zero-width stroke is a visible hairline.
                if let Some(d) = d.filter(|border| border.width > 0.0) {
                    out.push(Op::Line {
                        x: l,
                        y: y1,
                        x2: r,
                        y2,
                        width: d.width,
                        color: d.color,
                    });
                }
            }
        }
    }
}

/// Space needed to start a splittable row with the first strip of each cell.
fn row_start(strip: &Strip, row: &RowStrip) -> f64 {
    row.cells
        .iter()
        .map(|cell| {
            let content = cell
                .strips
                .first()
                .map_or(0.0, |line| line.before + line.height);
            cell.pad[0] + cell.pad[2] + content
        })
        .fold(1.0, f64::max)
        .min(strip.height)
}

/// Cuts a row at a height: what fits, and what is left.
fn split(s: &Strip, room: f64) -> Option<(Strip, Strip)> {
    let row = s.row.as_ref().filter(|r| r.splits)?;
    let (mut a, mut b) = (row.clone(), row.clone());
    b.first = false;
    let (mut high, mut rest) = (0.0f64, 0.0f64);
    let mut moved = false;
    for (ca, cb) in a.cells.iter_mut().zip(&mut b.cells) {
        let mut used = ca.pad[0] + ca.pad[2];
        let mut n = 0;
        for s in &ca.strips {
            if used + s.before + s.height > room {
                break;
            }
            used += s.before + s.height;
            n += 1;
        }
        if n == 0 && !ca.strips.is_empty() {
            return None;
        }
        moved |= n < ca.strips.len();
        ca.strips.truncate(n);
        cb.strips.drain(..n);
        if let Some(f) = cb.strips.first_mut() {
            f.before = 0.0;
        }
        ca.valign = VAlign::Top;
        cb.valign = VAlign::Top;
        high = high.max(used);
        rest = rest.max(full(&cb.strips) + cb.pad[0] + cb.pad[2]);
    }
    if !moved {
        return None;
    }
    let notes = |r: &RowStrip| {
        r.cells
            .iter()
            .flat_map(|c| c.strips.iter().flat_map(|s| s.notes.clone()))
            .collect()
    };
    let (na, nb) = (notes(&a), notes(&b));
    let top = Strip {
        before: s.before,
        height: high,
        notes: na,
        row: Some(a),
        ..Strip::default()
    };
    let bottom = Strip {
        height: rest,
        keep: s.keep,
        notes: nb,
        row: Some(b),
        ..Strip::default()
    };
    Some((top, bottom))
}

struct Open {
    ops: Vec<Op>,
    notes: Vec<Strip>,
    notes_height: f64,
    seen: Vec<usize>,
    section: usize,
    first: bool,
    number: usize,
}

struct Pager<'a, 'b> {
    l: &'a mut Layout<'b>,
    done: Vec<Open>,
    now: Open,
    column: usize,
    /// The top of the columns, lower down after a continuous break.
    top: f64,
    bottom: f64,
    y: f64,
    lowest: f64,
    /// Whether the column was reached by overflow, with nothing on it yet.
    fresh: bool,
    empty: bool,
    head: Vec<Strip>,
}

const NOTE_GAP: f64 = 8.0;

impl Pager<'_, '_> {
    fn section(&self) -> &Section {
        &self.l.doc.sections[self.now.section]
    }

    fn width(&self) -> f64 {
        let s = self.section();
        let n = s.columns.max(1) as f64;
        ((s.width - s.margin[1] - s.margin[3] - s.column_gap * (n - 1.0)) / n).max(20.0)
    }

    fn x(&self) -> f64 {
        self.section().margin[1] + self.column as f64 * (self.width() + self.section().column_gap)
    }

    fn floor(&self) -> f64 {
        let bottom = if self.l.doc.strict_layout {
            self.bottom
        } else {
            self.section().height - self.section().margin[2]
        };
        bottom - self.now.notes_height
    }

    fn notes(&mut self, ids: &[usize]) -> Result<(Vec<Strip>, f64, Vec<usize>), String> {
        let s = self.section();
        let width = (s.width - s.margin[1] - s.margin[3]).max(20.0);
        let fresh: Vec<usize> = ids
            .iter()
            .copied()
            .filter(|i| !self.now.seen.contains(i))
            .collect();
        let mut strips = Vec::new();
        let doc = self.l.doc;
        for i in &fresh {
            if let Some(b) = doc.notes.get(*i) {
                strips.extend(self.l.blocks(b, width, 0)?);
            }
        }
        let mut h = full(&strips);
        if h > 0.0 && self.now.notes.is_empty() {
            h += NOTE_GAP;
        }
        Ok((strips, h, fresh))
    }

    fn next_page(&mut self) -> Result<(), String> {
        if self.done.len() > MAX_PAGES {
            return Err("the document makes too many pages".into());
        }
        let next = Open {
            ops: Vec::new(),
            notes: Vec::new(),
            notes_height: 0.0,
            seen: Vec::new(),
            section: self.now.section,
            first: false,
            number: self.now.number + 1,
        };
        self.done.push(std::mem::replace(&mut self.now, next));
        self.column = 0;
        self.l.page = self.now.number;
        self.set_body_bounds()?;
        self.y = self.top;
        self.lowest = self.top;
        self.fresh = true;
        self.empty = true;
        Ok(())
    }

    /// Keeps the flow area clear of repeating banners in generated documents.
    fn set_body_bounds(&mut self) -> Result<(), String> {
        // Borrowed through the document, not cloned: a section holds all of
        // its blocks, and copying them for every page made long documents
        // take time in the square of their length.
        let doc = self.l.doc;
        let s = &doc.sections[self.now.section];
        let h = banner(
            &s.headers,
            s,
            self.l.doc.even_odd,
            self.now.first,
            self.now.number,
        );
        let width = s.width - s.margin[1] - s.margin[3];
        let tall = match h.map(|b| self.l.blocks(&b.blocks, width, 0)) {
            Some(Ok(strips)) => full(&strips),
            Some(Err(error)) if doc.strict_layout => return Err(error),
            _ => 0.0,
        };
        self.top = if tall > 0.0 {
            s.margin[0].max(s.header_at + tall)
        } else {
            s.margin[0]
        };
        self.bottom = s.height - s.margin[2];
        if doc.strict_layout {
            if let Some(footer) =
                banner(&s.footers, s, doc.even_odd, self.now.first, self.now.number)
            {
                let height = full(&self.l.blocks(&footer.blocks, width, 0)?);
                self.bottom = self.bottom.min(s.height - s.footer_at - height);
            }
            if self.bottom <= self.top {
                return Err("repeating banners leave no room for page content".into());
            }
        }
        Ok(())
    }

    fn next_column(&mut self) -> Result<(), String> {
        self.lowest = self.lowest.max(self.y);
        if self.column + 1 < self.section().columns.max(1) {
            self.column += 1;
            self.y = self.top;
            self.fresh = true;
            self.empty = true;
            Ok(())
        } else {
            self.next_page()
        }
    }

    fn place(&mut self, strips: Vec<Strip>) -> Result<(), String> {
        let mut queue: std::collections::VecDeque<Strip> = strips.into();
        let strict = self.l.doc.strict_layout;
        while let Some(s) = queue.pop_front() {
            if strict && s.row.as_ref().is_some_and(|row| row.first) {
                self.head.clear();
            }
            match s.break_before {
                Some(Break::Page) => {
                    self.next_page()?;
                    self.fresh = false;
                }
                Some(Break::Column) => {
                    self.next_column()?;
                    self.fresh = false;
                }
                _ => {}
            }
            let before = if self.fresh { 0.0 } else { s.before };
            let (notes, notes_h, ids) = self.notes(&s.notes)?;
            // What must stay on one page with this strip.
            let mut group = before + s.height + notes_h;
            if s.keep {
                for n in &queue {
                    if n.break_before.is_some() {
                        break;
                    }
                    group += n.before;
                    group += match n.row.as_ref().filter(|r| r.splits) {
                        Some(row) if strict => row_start(n, row),
                        Some(_) => n.height.min(40.0),
                        None => n.height,
                    };
                    if !n.keep {
                        break;
                    }
                }
            }
            let room = self.floor() - self.y;
            let page = self.floor()
                - if strict {
                    self.top
                } else {
                    self.section().margin[0]
                };
            let group_on_fresh_page = group - if strict { before } else { 0.0 };
            if strict
                && s.row.as_ref().is_some_and(|row| row.header)
                && group_on_fresh_page > page + 0.1
            {
                return Err("the repeating table header and the start of its first row cannot fit on a page".into());
            }
            if strict
                && s.row
                    .as_ref()
                    .is_some_and(|row| row.cells.iter().any(|cell| cell.merge == Merge::Start))
                && group_on_fresh_page > page + 0.1
            {
                return Err("a group of merged table rows cannot fit on a page".into());
            }
            let alone = before + s.height + notes_h;
            let fits = if group_on_fresh_page <= page + if strict { 0.1 } else { 0.0 } {
                group <= room + 0.1
            } else {
                alone <= room + 0.1
            };
            if !fits {
                let parts = if strict || room > 24.0 {
                    split(&s, room - before)
                } else {
                    None
                };
                if let Some((a, b)) = parts {
                    queue.push_front(b);
                    let mut a = a;
                    a.break_before = None;
                    queue.push_front(a);
                    continue;
                }
                if !self.empty {
                    let rep = s.row.as_ref().is_some_and(|r| !r.header) && !self.head.is_empty();
                    self.next_column()?;
                    if rep {
                        for h in self.head.clone() {
                            let x = self.x();
                            paint(&h, &mut self.now.ops, x, self.y);
                            self.y += h.height;
                            self.fresh = false;
                        }
                        // Only a header so far: still the start of the page.
                        self.empty = true;
                    }
                    let mut s = s;
                    s.break_before = None;
                    if strict || !rep || s.height < self.floor() - self.y {
                        queue.push_front(s);
                        continue;
                    }
                    queue.push_front(s);
                    self.head.clear();
                    continue;
                }
                if strict {
                    return Err(
                        "a block or table row cannot fit on a fresh page with its repeating header"
                            .into(),
                    );
                }
                // Too tall for any page: it is cut off at the foot.
                self.l
                    .warn("Something is taller than a page and runs off the bottom.");
            }
            if let Some(r) = &s.row {
                if r.first {
                    self.head.clear();
                }
                if r.header {
                    let mut h = s.clone();
                    h.before = 0.0;
                    self.head.push(h);
                }
            } else if !s.keep || s.row.is_none() {
                self.head.clear();
            }
            self.y += before;
            let x = self.x();
            paint(&s, &mut self.now.ops, x, self.y);
            for a in &s.anchors {
                self.l.found.entry(a.clone()).or_insert(self.now.number);
            }
            self.y += s.height;
            self.now.notes.extend(notes);
            self.now.notes_height += notes_h;
            self.now.seen.extend(ids);
            if s.height > 0.0 {
                self.fresh = false;
                self.empty = false;
            }
        }
        Ok(())
    }
}

fn banner<'a>(
    set: &'a [Option<Banner>; 3],
    s: &Section,
    even_odd: bool,
    first: bool,
    number: usize,
) -> Option<&'a Banner> {
    if first && s.title_page {
        set[1].as_ref()
    } else if even_odd && number % 2 == 0 {
        set[2].as_ref()
    } else {
        set[0].as_ref()
    }
}

fn run<'a>(
    doc: &'a Doc,
    total: usize,
    known: HashMap<Rc<str>, usize>,
) -> Result<(Vec<Page>, Layout<'a>), String> {
    let mut l = Layout {
        doc,
        fonts: Fonts::strict(doc.strict_fonts),
        images: Vec::new(),
        seen: HashMap::new(),
        picture_bytes: 0,
        too_big: false,
        warnings: Vec::new(),
        page: 1,
        total,
        used_total: false,
        known,
        found: HashMap::new(),
        used_refs: false,
        unresolved: None,
    };
    let start = doc
        .sections
        .first()
        .and_then(|s| s.first_number)
        .unwrap_or(1);
    l.page = start;
    let mut pager = Pager {
        l: &mut l,
        done: Vec::new(),
        now: Open {
            ops: Vec::new(),
            notes: Vec::new(),
            notes_height: 0.0,
            seen: Vec::new(),
            section: 0,
            first: true,
            number: start,
        },
        column: 0,
        top: 0.0,
        bottom: 0.0,
        y: 0.0,
        lowest: 0.0,
        fresh: false,
        empty: true,
        head: Vec::new(),
    };
    for (i, s) in doc.sections.iter().enumerate() {
        let same = i > 0 && {
            let p = &doc.sections[i - 1];
            (p.width, p.height) == (s.width, s.height)
        };
        if i > 0 && s.continuous && same {
            // Columns that have been filled end where the lowest did.
            let y = pager.lowest.max(pager.y);
            if y + 12.0 > pager.floor() {
                pager.next_page()?;
                pager.now.section = i;
            } else {
                pager.column = 0;
                pager.top = y;
                pager.y = y;
                let first = pager.now.ops.is_empty();
                pager.now.section = i;
                pager.now.first |= first;
            }
        } else {
            if i > 0 {
                pager.next_page()?;
            }
            pager.now.section = i;
            pager.now.first = true;
            if let Some(n) = s.first_number {
                pager.now.number = n;
                pager.l.page = n;
            }
            pager.set_body_bounds()?;
            pager.y = pager.top;
            pager.lowest = pager.top;
            pager.fresh = false;
            pager.empty = true;
        }
        let width = pager.width();
        // Blocks that must stay with the next are placed together.
        let mut held: Vec<Strip> = Vec::new();
        let mut gap = 0.0;
        for b in 0..s.blocks.len() {
            let (mut strips, after) = pager.l.block(&s.blocks, b, width, 0)?;
            if let Some(f) = strips.first_mut() {
                f.before = match &s.blocks[b] {
                    Block::Para(_) if !doc.add_space => f.before.max(gap),
                    _ => f.before + gap,
                };
            }
            gap = after;
            held.extend(strips);
            if held.last().is_some_and(|l| l.keep) && held.len() < 400 {
                continue;
            }
            pager.place(std::mem::take(&mut held))?;
        }
        pager.place(held)?;
    }
    let Pager { mut done, now, .. } = pager;
    done.push(now);

    let mut pages = Vec::new();
    for open in done {
        let s = &doc.sections[open.section];
        let width = (s.width - s.margin[1] - s.margin[3]).max(20.0);
        let mut ops = Vec::new();
        l.page = open.number;
        if let Some(b) = banner(&s.headers, s, doc.even_odd, open.first, open.number) {
            let mut y = s.header_at;
            for st in l.blocks(&b.blocks, width, 0)? {
                y += st.before;
                paint(&st, &mut ops, s.margin[1], y);
                y += st.height;
            }
        }
        if let Some(b) = banner(&s.footers, s, doc.even_odd, open.first, open.number) {
            let strips = l.blocks(&b.blocks, width, 0)?;
            let mut y = s.height - s.footer_at - full(&strips);
            for st in strips {
                y += st.before;
                paint(&st, &mut ops, s.margin[1], y);
                y += st.height;
            }
        }
        for f in &s.frames {
            let shown = match f.pages {
                FramePages::All => true,
                FramePages::First => open.first,
                FramePages::Later => !open.first,
            };
            if !shown {
                continue;
            }
            if let Some(color) = f.fill {
                ops.push(Op::Rect {
                    x: f.x,
                    y: f.y,
                    w: f.w,
                    h: f.h,
                    color,
                });
            }
            let strips = l.blocks(&f.blocks, f.w, 0)?;
            if doc.strict_layout && full(&strips) > f.h + 0.01 {
                return Err(format!(
                    "a positioned frame's content needs {:.1} pt but the frame is {:.1} pt tall",
                    full(&strips),
                    f.h
                ));
            }
            let mut y = f.y;
            for st in strips {
                y += st.before;
                paint(&st, &mut ops, f.x, y);
                y += st.height;
            }
            if let Some(b) = f.border {
                let t = b.width;
                for (x, y, w, h) in [
                    (f.x, f.y, f.w, t),
                    (f.x, f.y + f.h - t, f.w, t),
                    (f.x, f.y, t, f.h),
                    (f.x + f.w - t, f.y, t, f.h),
                ] {
                    ops.push(Op::Rect {
                        x,
                        y,
                        w,
                        h,
                        color: b.color,
                    });
                }
            }
        }
        ops.extend(open.ops);
        if !open.notes.is_empty() {
            let mut y = s.height - s.margin[2] - open.notes_height + NOTE_GAP / 2.0;
            ops.push(Op::Rect {
                x: s.margin[1],
                y,
                w: 144.0f64.min(width),
                h: 0.5,
                color: [0; 3],
            });
            y += NOTE_GAP / 2.0;
            for st in open.notes {
                y += st.before;
                paint(&st, &mut ops, s.margin[1], y);
                y += st.height;
            }
        }
        pages.push(Page {
            section: open.section,
            width: s.width,
            height: s.height,
            ops,
        });
    }
    Ok((pages, l))
}

pub fn lay_out(doc: &Doc) -> Result<Output, String> {
    if doc.sections.is_empty() {
        return Err("the document has nothing in it".into());
    }
    let (mut pages, mut l) = run(doc, 1, HashMap::new())?;
    // Page counts and page references can only be known after a pass; repeat
    // until a pass agrees with the one before it.
    for _ in 0..3 {
        let total_settled = !l.used_total || pages.len() == l.total;
        let refs_settled = !l.used_refs || l.found == l.known;
        if total_settled && refs_settled {
            break;
        }
        let found = std::mem::take(&mut l.found);
        (pages, l) = run(doc, pages.len(), found)?;
    }
    if doc.strict_layout
        && let Some(missing) = &l.unresolved
    {
        return Err(format!("no paragraph has the anchor {missing}"));
    }
    let mut warnings = doc.warnings.clone();
    warnings.append(&mut l.warnings);
    warnings.extend(l.fonts.take_warnings());
    Ok(Output {
        pages,
        fonts: l.fonts,
        images: l.images,
        warnings,
    })
}
