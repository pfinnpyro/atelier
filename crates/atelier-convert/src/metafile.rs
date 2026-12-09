//! EMF and WMF pictures, read into paths, text and bitmaps to be drawn as
//! vectors. Charts, embedded objects and equations in Word files carry one
//! of these as the picture to show.
//!
//! Records are played as Windows would: logical units through the world
//! transform and the window and viewport to the device, then from the
//! device to points. What comes out is in points from the picture's top
//! left, downwards.

use std::collections::HashMap;

use crate::model::Rgb;

/// The most a packed picture may unpack to.
pub const MAX_BYTES: usize = 64 << 20;
/// Records read at most from one picture.
const MAX_RECORDS: usize = 1_000_000;
/// Points in all its paths together.
const MAX_POINTS: usize = 2_000_000;
/// Characters in all its text together.
const MAX_CHARS: usize = 200_000;
/// Bitmaps in one picture.
const MAX_BITMAPS: usize = 256;
/// Objects (pens, brushes, fonts) defined at once.
const MAX_OBJECTS: usize = 65_536;
/// Saved device contexts held at once.
const MAX_SAVED: usize = 256;

pub type P = (f64, f64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(P),
    Line(P),
    Curve(P, P, P),
    Close,
}

#[derive(Debug)]
pub enum Shape {
    Path {
        segs: Vec<Seg>,
        fill: Option<Rgb>,
        even_odd: bool,
        /// Colour and width.
        stroke: Option<(Rgb, f64)>,
    },
    Text(Text),
    /// Graphics state, for drawings built from canvas operations.
    Save,
    Restore,
    /// A matrix [a b c d e f] in the drawing's y-down points.
    Transform([f64; 6]),
    Clip {
        segs: Vec<Seg>,
        even_odd: bool,
    },
    /// Dash lengths for later strokes; empty for solid.
    Dash(Vec<f64>),
    /// Fill and stroke opacity in thousandths.
    Alpha(u16, u16),
    /// A bitmap file (BMP) set in a box: its top left and size.
    Bitmap {
        at: P,
        size: P,
        data: Vec<u8>,
    },
}

#[derive(Debug)]
pub struct Text {
    /// Where the text is set from; `align` says which part of it.
    pub at: P,
    pub text: Vec<char>,
    /// How far each character moves the next, along the line.
    pub advances: Option<Vec<f64>>,
    /// The font's height: of its em, or of its whole cell when `cell`.
    pub size: f64,
    pub cell: bool,
    /// Degrees, counterclockwise.
    pub angle: f64,
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Rgb,
    /// 0 left, 1 centre, 2 right.
    pub across: u8,
    /// 0 top, 1 baseline, 2 bottom.
    pub down: u8,
    /// Optional `(width, height, fit)` box. Fit 1 shrinks one line; fit 2 also wraps.
    pub fit: Option<(f64, f64, u8)>,
}

#[derive(Debug)]
pub struct Drawing {
    /// Its own size, in points.
    pub width: f64,
    pub height: f64,
    pub shapes: Vec<Shape>,
    /// Some of it was not drawn: what is not supported, or past a limit.
    pub incomplete: bool,
}

/// Whether these bytes are an EMF or WMF picture.
pub fn is_metafile(d: &[u8]) -> bool {
    is_emf(d) || is_wmf(d)
}

fn is_emf(d: &[u8]) -> bool {
    d.get(..4) == Some(&[1, 0, 0, 0]) && d.get(40..44) == Some(b" EMF")
}

fn is_wmf(d: &[u8]) -> bool {
    matches!(d.get(..4), Some([0xd7, 0xcd, 0xc6, 0x9a]))
        || (matches!(d.get(..2), Some([1 | 2, 0])) && d.get(2..4) == Some(&[9, 0]))
}

/// Reads an EMF or WMF picture.
pub fn read(d: &[u8]) -> Option<Drawing> {
    if is_emf(d) {
        emf(d)
    } else if is_wmf(d) {
        wmf(d)
    } else {
        None
    }
}

fn u16le(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        d.get(i..i.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn i16le(d: &[u8], i: usize) -> Option<f64> {
    Some(f64::from(u16le(d, i)? as i16))
}
fn u32le(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        d.get(i..i.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn i32le(d: &[u8], i: usize) -> Option<f64> {
    Some(f64::from(u32le(d, i)? as i32))
}
fn f32le(d: &[u8], i: usize) -> Option<f64> {
    let v = f64::from(f32::from_bits(u32le(d, i)?));
    v.is_finite().then_some(v)
}
fn color(d: &[u8], i: usize) -> Option<Rgb> {
    let c = d.get(i..i + 3)?;
    Some([c[0], c[1], c[2]])
}

#[derive(Clone, Debug)]
struct Pen {
    color: Rgb,
    /// Logical units; 0 is as thin as the device draws.
    width: f64,
    none: bool,
}

#[derive(Clone, Debug)]
struct Font {
    height: f64,
    escapement: f64,
    weight: i32,
    italic: bool,
    underline: bool,
    strike: bool,
    symbol: bool,
    face: String,
}

impl Default for Font {
    fn default() -> Self {
        Font {
            height: 12.0,
            escapement: 0.0,
            weight: 400,
            italic: false,
            underline: false,
            strike: false,
            symbol: false,
            face: "Arial".into(),
        }
    }
}

#[derive(Clone, Debug)]
enum Obj {
    Pen(Pen),
    Brush(Option<Rgb>),
    Font(Font),
    /// Palettes, regions and the like, which take a place but are not drawn.
    Other,
}

#[derive(Clone, Debug)]
struct Dc {
    pen: Pen,
    brush: Option<Rgb>,
    font: Font,
    text_color: Rgb,
    align: u32,
    even_odd: bool,
    map_mode: u32,
    window: (P, P),
    viewport: (P, P),
    viewport_set: bool,
    window_set: bool,
    /// Logical to page: x' = a x + c y + e, y' = b x + d y + f.
    world: [f64; 6],
    /// The current position, in device units.
    at: P,
    clockwise: bool,
}

impl Default for Dc {
    fn default() -> Self {
        Dc {
            pen: Pen {
                color: [0, 0, 0],
                width: 0.0,
                none: false,
            },
            brush: Some([255, 255, 255]),
            font: Font::default(),
            text_color: [0, 0, 0],
            align: 0,
            even_odd: true,
            map_mode: 1,
            window: ((0.0, 0.0), (1.0, 1.0)),
            viewport: ((0.0, 0.0), (1.0, 1.0)),
            viewport_set: false,
            window_set: false,
            world: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            at: (0.0, 0.0),
            clockwise: false,
        }
    }
}

fn stock(i: u32) -> Option<Obj> {
    let gray = |v| Obj::Brush(Some([v, v, v]));
    Some(match i & 0x7fff_ffff {
        0 => gray(255),
        1 => gray(192),
        2 => gray(128),
        3 => gray(64),
        4 => gray(0),
        5 => Obj::Brush(None),
        6..=8 => Obj::Pen(Pen {
            color: if i & 0xff == 6 { [255; 3] } else { [0; 3] },
            width: 0.0,
            none: i & 0xff == 8,
        }),
        10..=17 => Obj::Font(Font::default()),
        18 => gray(255),
        19 => Obj::Pen(Pen {
            color: [0; 3],
            width: 0.0,
            none: false,
        }),
        _ => return None,
    })
}

/// Plays records, in device units.
struct Gdi {
    dc: Dc,
    saved: Vec<Dc>,
    objects: HashMap<u32, Obj>,
    /// Inside a path bracket: the path so far.
    path: Option<Vec<Seg>>,
    shapes: Vec<Shape>,
    points: usize,
    chars: usize,
    bitmaps: usize,
    incomplete: bool,
    /// EMF: millimetres a device pixel is across and down.
    mm: P,
    /// WMF: the placeable header's box, which the window is shown in.
    placeable: Option<(P, P)>,
    wmf: bool,
}

impl Gdi {
    fn new(wmf: bool) -> Gdi {
        Gdi {
            dc: Dc::default(),
            saved: Vec::new(),
            objects: HashMap::new(),
            path: None,
            shapes: Vec::new(),
            points: 0,
            chars: 0,
            bitmaps: 0,
            incomplete: false,
            mm: (25.4 / 96.0, 25.4 / 96.0),
            placeable: None,
            wmf,
        }
    }

    /// Page units to device units, across and down.
    fn scale(&self) -> P {
        let dc = &self.dc;
        let ratio = |v: f64, w: f64| {
            let r = v / w;
            if r.is_finite() && r != 0.0 { r } else { 1.0 }
        };
        let (wo, we) = dc.window;
        let (_, ve) = dc.viewport;
        let _ = wo;
        if self.wmf {
            if let Some((_, size)) = self.placeable {
                return (ratio(size.0, we.0), ratio(size.1, we.1));
            }
            if dc.viewport_set {
                return (ratio(ve.0, we.0), ratio(ve.1, we.1));
            }
            return (we.0.signum(), we.1.signum());
        }
        match dc.map_mode {
            2..=6 => {
                let mm = [0.1, 0.01, 0.254, 0.0254, 25.4 / 1440.0][dc.map_mode as usize - 2];
                (mm / self.mm.0, -mm / self.mm.1)
            }
            7 => {
                let (x, y) = (ratio(ve.0, we.0), ratio(ve.1, we.1));
                let m = x.abs().min(y.abs());
                (m.copysign(x), m.copysign(y))
            }
            8 => (ratio(ve.0, we.0), ratio(ve.1, we.1)),
            _ => (1.0, 1.0),
        }
    }

    fn origin(&self) -> P {
        if self.wmf {
            if let Some((at, _)) = self.placeable {
                return at;
            }
            if !self.dc.viewport_set {
                return (0.0, 0.0);
            }
        }
        if !self.wmf && matches!(self.dc.map_mode, 1..=6) {
            // The fixed modes have a viewport origin but no extent.
            return self.dc.viewport.0;
        }
        self.dc.viewport.0
    }

    /// A logical point on the device.
    fn dev(&self, p: P) -> P {
        let w = &self.dc.world;
        let (x, y) = (
            w[0] * p.0 + w[2] * p.1 + w[4],
            w[1] * p.0 + w[3] * p.1 + w[5],
        );
        let (sx, sy) = self.scale();
        let (wo, _) = self.dc.window;
        let vo = self.origin();
        ((x - wo.0) * sx + vo.0, (y - wo.1) * sy + vo.1)
    }

    /// A logical length on the device, taken across.
    fn len(&self, v: f64) -> f64 {
        let (sx, sy) = self.scale();
        let w = &self.dc.world;
        let k = ((w[0] * w[3] - w[1] * w[2]).abs()).sqrt();
        v.abs() * (sx.abs() + sy.abs()) / 2.0 * if k.is_finite() { k } else { 1.0 }
    }

    /// A logical height on the device, taken down.
    fn height(&self, v: f64) -> f64 {
        let w = &self.dc.world;
        let k = (w[2] * w[2] + w[3] * w[3]).sqrt();
        v.abs() * self.scale().1.abs() * if k.is_finite() { k } else { 1.0 }
    }

    fn count(&mut self, n: usize) -> bool {
        self.points = self.points.saturating_add(n);
        if self.points > MAX_POINTS {
            self.incomplete = true;
            return false;
        }
        true
    }

    fn select(&mut self, i: u32) {
        let o = if i & 0x8000_0000 != 0 {
            stock(i)
        } else {
            self.objects.get(&i).cloned()
        };
        match o {
            Some(Obj::Pen(p)) => self.dc.pen = p,
            Some(Obj::Brush(b)) => self.dc.brush = b,
            Some(Obj::Font(f)) => self.dc.font = f,
            _ => {}
        }
    }

    fn define(&mut self, i: u32, o: Obj) {
        if self.objects.len() < MAX_OBJECTS || self.objects.contains_key(&i) {
            self.objects.insert(i, o);
        } else {
            self.incomplete = true;
        }
    }

    fn save(&mut self) {
        if self.saved.len() < MAX_SAVED {
            self.saved.push(self.dc.clone());
        }
    }

    fn restore(&mut self, n: i64) {
        // Negative counts back from the latest; positive names one.
        let keep = if n < 0 {
            self.saved.len().checked_sub(n.unsigned_abs() as usize)
        } else {
            (n as usize).checked_sub(1)
        };
        if let Some(keep) = keep.filter(|k| *k < self.saved.len()) {
            self.saved.truncate(keep + 1);
            if let Some(dc) = self.saved.pop() {
                self.dc = dc;
            }
        }
    }

    fn stroke(&self) -> Option<(Rgb, f64)> {
        let p = &self.dc.pen;
        (!p.none).then(|| (p.color, self.len(p.width)))
    }

    /// Draws a figure, or adds it to the path when one is being made.
    fn draw(&mut self, segs: Vec<Seg>, fill: bool) {
        if segs.is_empty() {
            return;
        }
        if let Some(path) = &mut self.path {
            path.extend(segs);
            return;
        }
        let fill = if fill { self.dc.brush } else { None };
        let stroke = self.stroke();
        if fill.is_none() && stroke.is_none() {
            return;
        }
        self.shapes.push(Shape::Path {
            segs,
            fill,
            even_odd: self.dc.even_odd,
            stroke,
        });
    }

    fn poly(&mut self, pts: &[P], closed: bool, fill: bool) {
        if pts.len() < 2 || !self.count(pts.len()) {
            return;
        }
        let mut segs = Vec::with_capacity(pts.len() + 1);
        segs.push(Seg::Move(self.dev(pts[0])));
        segs.extend(pts[1..].iter().map(|p| Seg::Line(self.dev(*p))));
        if closed {
            segs.push(Seg::Close);
        }
        self.draw(segs, fill);
    }

    fn polys(&mut self, sets: &[Vec<P>], closed: bool) {
        let n: usize = sets.iter().map(Vec::len).sum();
        if !self.count(n) {
            return;
        }
        let mut segs = Vec::with_capacity(n + sets.len());
        for pts in sets.iter().filter(|p| p.len() >= 2) {
            segs.push(Seg::Move(self.dev(pts[0])));
            segs.extend(pts[1..].iter().map(|p| Seg::Line(self.dev(*p))));
            if closed {
                segs.push(Seg::Close);
            }
        }
        self.draw(segs, closed);
    }

    fn bezier(&mut self, pts: &[P], from_current: bool) {
        if !self.count(pts.len()) {
            return;
        }
        let mut segs = Vec::new();
        let rest = if from_current {
            if self.path.is_none() {
                segs.push(Seg::Move(self.dc.at));
            }
            pts
        } else {
            let Some(first) = pts.first() else { return };
            segs.push(Seg::Move(self.dev(*first)));
            &pts[1..]
        };
        for c in rest.chunks_exact(3) {
            segs.push(Seg::Curve(self.dev(c[0]), self.dev(c[1]), self.dev(c[2])));
        }
        if let Some(Seg::Curve(_, _, end)) = segs.last() {
            self.dc.at = *end;
        }
        self.draw(segs, false);
    }

    fn move_to(&mut self, p: P) {
        self.dc.at = self.dev(p);
        if let Some(path) = &mut self.path {
            path.push(Seg::Move(self.dc.at));
        }
    }

    fn line_to(&mut self, p: P) {
        let to = self.dev(p);
        if let Some(path) = &mut self.path {
            if path.is_empty() {
                path.push(Seg::Move(self.dc.at));
            }
            path.push(Seg::Line(to));
        } else if self.count(2) {
            let segs = vec![Seg::Move(self.dc.at), Seg::Line(to)];
            self.draw(segs, false);
        }
        self.dc.at = to;
    }

    fn lines_to(&mut self, pts: &[P]) {
        for p in pts {
            if self.points > MAX_POINTS {
                break;
            }
            self.line_to(*p);
        }
    }

    /// A box's corners on the device, in order.
    fn dev_box(&self, l: f64, t: f64, r: f64, b: f64) -> (P, P) {
        let (a, c) = (self.dev((l, t)), self.dev((r, b)));
        ((a.0.min(c.0), a.1.min(c.1)), (a.0.max(c.0), a.1.max(c.1)))
    }

    fn rectangle(&mut self, l: f64, t: f64, r: f64, b: f64) {
        if !self.count(4) {
            return;
        }
        let (a, c) = self.dev_box(l, t, r, b);
        let segs = vec![
            Seg::Move(a),
            Seg::Line((c.0, a.1)),
            Seg::Line(c),
            Seg::Line((a.0, c.1)),
            Seg::Close,
        ];
        self.draw(segs, true);
    }

    fn round_rect(&mut self, l: f64, t: f64, r: f64, b: f64, cw: f64, ch: f64) {
        if !self.count(16) {
            return;
        }
        let (a, c) = self.dev_box(l, t, r, b);
        let (sx, sy) = self.scale();
        let rx = (cw * sx).abs().min(c.0 - a.0) / 2.0;
        let ry = (ch * sy).abs().min(c.1 - a.1) / 2.0;
        let k = 0.552_284_75;
        let (kx, ky) = (rx * k, ry * k);
        let segs = vec![
            Seg::Move((a.0 + rx, a.1)),
            Seg::Line((c.0 - rx, a.1)),
            Seg::Curve((c.0 - rx + kx, a.1), (c.0, a.1 + ry - ky), (c.0, a.1 + ry)),
            Seg::Line((c.0, c.1 - ry)),
            Seg::Curve((c.0, c.1 - ry + ky), (c.0 - rx + kx, c.1), (c.0 - rx, c.1)),
            Seg::Line((a.0 + rx, c.1)),
            Seg::Curve((a.0 + rx - kx, c.1), (a.0, c.1 - ry + ky), (a.0, c.1 - ry)),
            Seg::Line((a.0, a.1 + ry)),
            Seg::Curve((a.0, a.1 + ry - ky), (a.0 + rx - kx, a.1), (a.0 + rx, a.1)),
            Seg::Close,
        ];
        self.draw(segs, true);
    }

    /// Arcs, chords, pies and ellipses: `kind` 0 arc, 1 chord, 2 pie, 3
    /// ellipse, 4 arc joined from the current position.
    fn arc(&mut self, bx: [f64; 4], start: P, end: P, kind: u8) {
        if !self.count(20) {
            return;
        }
        let (a, c) = self.dev_box(bx[0], bx[1], bx[2], bx[3]);
        let (cx, cy) = ((a.0 + c.0) / 2.0, (a.1 + c.1) / 2.0);
        let (rx, ry) = ((c.0 - a.0) / 2.0, (c.1 - a.1) / 2.0);
        if rx <= 0.0 || ry <= 0.0 {
            return;
        }
        let angle = |p: P| {
            let d = self.dev(p);
            (-(d.1 - cy) / ry).atan2((d.0 - cx) / rx)
        };
        let tau = std::f64::consts::TAU;
        let (mut from, mut to) = if kind == 3 {
            (0.0, tau)
        } else {
            (angle(start), angle(end))
        };
        // Clockwise in the device is the same arc taken backwards.
        if self.dc.clockwise && kind != 3 {
            std::mem::swap(&mut from, &mut to);
        }
        while to <= from {
            to += tau;
        }
        let at = |t: f64| (cx + rx * t.cos(), cy - ry * t.sin());
        let slope = |t: f64| (-rx * t.sin(), -ry * t.cos());
        let mut curves = Vec::new();
        let pieces = ((to - from) / (tau / 4.0)).ceil().clamp(1.0, 4.0) as usize;
        let step = (to - from) / pieces as f64;
        for i in 0..pieces {
            let (s, e) = (from + step * i as f64, from + step * (i + 1) as f64);
            let k = 4.0 / 3.0 * ((e - s) / 4.0).tan();
            let (p0, d0, p1, d1) = (at(s), slope(s), at(e), slope(e));
            curves.push(Seg::Curve(
                (p0.0 + k * d0.0, p0.1 + k * d0.1),
                (p1.0 - k * d1.0, p1.1 - k * d1.1),
                p1,
            ));
        }
        if self.dc.clockwise && kind != 3 {
            // Drawn from the end back to the start.
            let mut back = Vec::new();
            let mut ends: Vec<P> = vec![at(from)];
            for c in &curves {
                if let Seg::Curve(_, _, e) = c {
                    ends.push(*e);
                }
            }
            for (i, c) in curves.iter().enumerate().rev() {
                if let Seg::Curve(c1, c2, _) = c {
                    back.push(Seg::Curve(*c2, *c1, ends[i]));
                }
            }
            curves = back;
            std::mem::swap(&mut from, &mut to);
        }
        let first = at(from);
        let mut segs = Vec::new();
        match kind {
            4 => {
                if self.path.is_none() {
                    segs.push(Seg::Move(self.dc.at));
                }
                segs.push(Seg::Line(first));
            }
            2 => {
                segs.push(Seg::Move((cx, cy)));
                segs.push(Seg::Line(first));
            }
            _ => segs.push(Seg::Move(first)),
        }
        if let Some(Seg::Curve(_, _, e)) = curves.last() {
            self.dc.at = *e;
        }
        segs.extend(curves);
        if matches!(kind, 1..=3) {
            segs.push(Seg::Close);
        }
        self.draw(segs, matches!(kind, 1..=3));
    }

    fn finish_path(&mut self, fill: bool, stroke: bool) {
        let Some(segs) = self.path.take() else { return };
        if segs.is_empty() {
            return;
        }
        let fill = if fill { self.dc.brush } else { None };
        let stroke = if stroke { self.stroke() } else { None };
        if fill.is_some() || stroke.is_some() {
            self.shapes.push(Shape::Path {
                segs,
                fill,
                even_odd: self.dc.even_odd,
                stroke,
            });
        }
    }

    fn text(&mut self, at: P, text: Vec<char>, dx: Option<Vec<f64>>) {
        if text.is_empty() {
            return;
        }
        self.chars = self.chars.saturating_add(text.len());
        if self.chars > MAX_CHARS {
            self.incomplete = true;
            return;
        }
        let f = self.dc.font.clone();
        let update = self.dc.align & 1 != 0;
        let from = if update { self.dc.at } else { self.dev(at) };
        let (sx, sy) = self.scale();
        let mut angle = f.escapement / 10.0;
        // A device whose y runs up turns the text the other way round.
        if sy > 0.0 && !self.wmf && matches!(self.dc.map_mode, 2..=6) {
            angle = -angle;
        }
        let advances = dx.map(|d| d.iter().map(|v| v * sx.abs()).collect::<Vec<_>>());
        if update && let Some(a) = &advances {
            let run: f64 = a.iter().sum();
            let t = angle.to_radians();
            self.dc.at = (from.0 + run * t.cos(), from.1 - run * t.sin());
        }
        let text = if f.symbol {
            text.into_iter().map(symbol).collect()
        } else {
            text
        };
        let align = self.dc.align;
        self.shapes.push(Shape::Text(Text {
            at: from,
            text,
            advances,
            size: self.height(f.height).max(0.1),
            cell: f.height > 0.0,
            angle,
            family: f.face,
            bold: f.weight >= 600,
            italic: f.italic,
            underline: f.underline,
            strike: f.strike,
            color: self.dc.text_color,
            across: match align & 6 {
                6 => 1,
                2 => 2,
                _ => 0,
            },
            down: match align & 24 {
                24 => 1,
                8 => 2,
                _ => 0,
            },
            fit: None,
        }));
    }

    /// A device-independent bitmap set in a box given in logical units.
    fn bitmap(&mut self, dest: [f64; 4], bmi: &[u8], bits: &[u8]) {
        if self.bitmaps >= MAX_BITMAPS {
            self.incomplete = true;
            return;
        }
        let Some(head) = u32le(bmi, 0).map(|h| h as usize) else {
            return;
        };
        if head < 40 || bmi.len() < head {
            self.incomplete = true;
            return;
        }
        self.bitmaps += 1;
        let mut file = b"BM".to_vec();
        let total = 14 + bmi.len() + bits.len();
        file.extend((total as u32).to_le_bytes());
        file.extend([0; 4]);
        file.extend(((14 + bmi.len()) as u32).to_le_bytes());
        file.extend(bmi);
        file.extend(bits);
        let a = self.dev((dest[0], dest[1]));
        let c = self.dev((dest[0] + dest[2], dest[1] + dest[3]));
        let in_path = self.path.is_some();
        if !in_path {
            self.shapes.push(Shape::Bitmap {
                at: (a.0.min(c.0), a.1.min(c.1)),
                size: ((c.0 - a.0).abs(), (c.1 - a.1).abs()),
                data: file,
            });
        }
    }

    /// A box filled with the brush, as a pattern blit does.
    fn fill_box(&mut self, dest: [f64; 4], rop: u32) {
        let fill = match rop {
            0x0000_0042 => Some([0, 0, 0]),
            0x00ff_0062 => Some([255, 255, 255]),
            0x00f0_0021 => self.dc.brush,
            _ => None,
        };
        let Some(fill) = fill else { return };
        let a = self.dev((dest[0], dest[1]));
        let c = self.dev((dest[0] + dest[2], dest[1] + dest[3]));
        self.shapes.push(Shape::Path {
            segs: vec![
                Seg::Move(a),
                Seg::Line((c.0, a.1)),
                Seg::Line(c),
                Seg::Line((a.0, c.1)),
                Seg::Close,
            ],
            fill: Some(fill),
            even_odd: false,
            stroke: None,
        });
    }

    /// Takes the shapes from device units to points, `frame` being the
    /// device box that the picture is and `k` points a device unit.
    fn finish(self, frame: Option<(P, P)>, k: P) -> Option<Drawing> {
        let mut shapes = self.shapes;
        let frame = frame
            .filter(|(_, s)| s.0 > 0.0 && s.1 > 0.0 && s.0.is_finite() && s.1.is_finite())
            .or_else(|| extent(&shapes))?;
        let (o, size) = frame;
        let at = |p: &mut P| *p = ((p.0 - o.0) * k.0, (p.1 - o.1) * k.1);
        let mean = (k.0.abs() + k.1.abs()) / 2.0;
        for s in &mut shapes {
            match s {
                Shape::Save
                | Shape::Restore
                | Shape::Transform(_)
                | Shape::Clip { .. }
                | Shape::Dash(_)
                | Shape::Alpha(..) => {}
                Shape::Path { segs, stroke, .. } => {
                    for g in segs.iter_mut() {
                        match g {
                            Seg::Move(p) | Seg::Line(p) => at(p),
                            Seg::Curve(a, b, c) => {
                                at(a);
                                at(b);
                                at(c);
                            }
                            Seg::Close => {}
                        }
                    }
                    if let Some((_, w)) = stroke {
                        // Zero is a device's thinnest line: one pixel.
                        *w = if *w > 0.0 { *w * mean } else { mean.min(1.0) };
                    }
                }
                Shape::Text(t) => {
                    at(&mut t.at);
                    t.size *= k.1.abs();
                    if let Some(a) = &mut t.advances {
                        for v in a.iter_mut() {
                            *v *= k.0.abs();
                        }
                    }
                }
                Shape::Bitmap { at: p, size, .. } => {
                    at(p);
                    size.0 *= k.0.abs();
                    size.1 *= k.1.abs();
                }
            }
        }
        let (width, height) = (size.0 * k.0.abs(), size.1 * k.1.abs());
        let finite = |v: f64| v.is_finite() && v > 0.0;
        if !finite(width) || !finite(height) {
            return None;
        }
        Some(Drawing {
            width,
            height,
            shapes,
            incomplete: self.incomplete,
        })
    }
}

/// The box the shapes take, when the picture does not say.
fn extent(shapes: &[Shape]) -> Option<(P, P)> {
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    let mut see = |p: &P| {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    };
    for s in shapes {
        match s {
            Shape::Path { segs, .. } => {
                for g in segs {
                    match g {
                        Seg::Move(p) | Seg::Line(p) => see(p),
                        Seg::Curve(a, b, c) => {
                            see(a);
                            see(b);
                            see(c);
                        }
                        Seg::Close => {}
                    }
                }
            }
            Shape::Save
            | Shape::Restore
            | Shape::Transform(_)
            | Shape::Clip { .. }
            | Shape::Dash(_)
            | Shape::Alpha(..) => {}
            Shape::Text(t) => see(&t.at),
            Shape::Bitmap { at, size, .. } => {
                see(at);
                see(&(at.0 + size.0, at.1 + size.1));
            }
        }
    }
    let size = (hi.0 - lo.0, hi.1 - lo.1);
    (size.0 > 0.0 && size.1 > 0.0 && size.0.is_finite() && size.1.is_finite()).then_some((lo, size))
}

/// The Symbol font's characters as Unicode.
fn symbol(c: char) -> char {
    let code = match u32::from(c) {
        v @ 0xf020..=0xf0ff => v - 0xf000,
        v @ 0x20..=0xff => v,
        _ => return c,
    };
    const GREEK_UPPER: &str = "ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ";
    const GREEK_LOWER: &str = "αβχδεφγηιϕκλμνοπθρστυϖωξψζ";
    const HIGH: &str = "€ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓°±″≥×∝∂•÷≠≡≈…⏐⎯↵ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓◊〈®©™∑⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪\u{f8ff}〉∫⌠⎮⌡⎞⎟⎠⎤⎥⎦⎫⎬⎭";
    let found = match code {
        0x22 => Some('∀'),
        0x24 => Some('∃'),
        0x27 => Some('∋'),
        0x2a => Some('∗'),
        0x2d => Some('−'),
        0x40 => Some('≅'),
        0x41..=0x5a => GREEK_UPPER.chars().nth((code - 0x41) as usize),
        0x5c => Some('∴'),
        0x5e => Some('⊥'),
        0x60 => Some('‾'),
        0x61..=0x7a => GREEK_LOWER.chars().nth((code - 0x61) as usize),
        0x7e => Some('∼'),
        0xa0..=0xfe => HIGH.chars().nth((code - 0xa0) as usize),
        _ => char::from_u32(code),
    };
    found.unwrap_or(c)
}

fn points32(d: &[u8], at: usize, n: usize) -> Option<Vec<P>> {
    let need = n.checked_mul(8)?.checked_add(at)?;
    if need > d.len() {
        return None;
    }
    (0..n)
        .map(|i| Some((i32le(d, at + i * 8)?, i32le(d, at + i * 8 + 4)?)))
        .collect()
}

fn points16(d: &[u8], at: usize, n: usize) -> Option<Vec<P>> {
    let need = n.checked_mul(4)?.checked_add(at)?;
    if need > d.len() {
        return None;
    }
    (0..n)
        .map(|i| Some((i16le(d, at + i * 4)?, i16le(d, at + i * 4 + 2)?)))
        .collect()
}

fn face_name(d: &[u8], wide: bool) -> String {
    let name: String = if wide {
        char::decode_utf16(
            d.chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|u| *u != 0),
        )
        .map(|c| c.unwrap_or('\u{fffd}'))
        .collect()
    } else {
        d.iter()
            .take_while(|b| **b != 0)
            .map(|b| crate::rtf::decode(*b, 1252))
            .collect()
    };
    let name = name.trim().to_owned();
    if name.is_empty() {
        "Arial".into()
    } else {
        name
    }
}

fn font(height: f64, esc: f64, weight: i32, flags: [u8; 4], face: String) -> Font {
    let symbol = flags[3] == 2 || face.eq_ignore_ascii_case("symbol");
    Font {
        height: if height == 0.0 { 12.0 } else { height },
        escapement: esc,
        weight,
        italic: flags[0] != 0,
        underline: flags[1] != 0,
        strike: flags[2] != 0,
        symbol,
        face,
    }
}

fn emf(d: &[u8]) -> Option<Drawing> {
    let mut g = Gdi::new(false);
    let frame = [i32le(d, 24)?, i32le(d, 28)?, i32le(d, 32)?, i32le(d, 36)?];
    let bounds = [i32le(d, 8)?, i32le(d, 12)?, i32le(d, 16)?, i32le(d, 20)?];
    let device = (i32le(d, 72).unwrap_or(0.0), i32le(d, 76).unwrap_or(0.0));
    let mm = (i32le(d, 80).unwrap_or(0.0), i32le(d, 84).unwrap_or(0.0));
    if device.0 > 0.0 && device.1 > 0.0 && mm.0 > 0.0 && mm.1 > 0.0 {
        g.mm = (mm.0 / device.0, mm.1 / device.1);
    }
    let mut at = 0usize;
    let mut plus_only = false;
    for _ in 0..MAX_RECORDS {
        let (Some(kind), Some(size)) = (u32le(d, at), u32le(d, at + 4)) else {
            break;
        };
        let size = size as usize;
        if size < 8 || size % 4 != 0 {
            break;
        }
        let Some(r) = d.get(at..at.saturating_add(size)) else {
            break;
        };
        if kind == 14 {
            break;
        }
        if emf_record(&mut g, kind, r).is_none() {
            g.incomplete = true;
        }
        if kind == 70 && r.get(12..16) == Some(b"EMF+") {
            // The EMF+ header says whether the GDI records follow too.
            if u16le(r, 16) == Some(0x4001) && u16le(r, 18).is_some_and(|f| f & 1 == 0) {
                plus_only = true;
            }
        }
        at += size;
    }
    if plus_only && g.shapes.is_empty() {
        return None;
    }
    let px = |v: f64, k: f64| v / 100.0 / k;
    let frame_dev = (
        (px(frame[0], g.mm.0), px(frame[1], g.mm.1)),
        (
            px(frame[2] - frame[0], g.mm.0),
            px(frame[3] - frame[1], g.mm.1),
        ),
    );
    let bounds_dev = (
        (bounds[0], bounds[1]),
        (bounds[2] - bounds[0] + 1.0, bounds[3] - bounds[1] + 1.0),
    );
    let ok = |f: &(P, P)| f.1.0 > 0.0 && f.1.1 > 0.0;
    let frame = if ok(&frame_dev) {
        Some(frame_dev)
    } else if ok(&bounds_dev) {
        Some(bounds_dev)
    } else {
        None
    };
    let k = (g.mm.0 * 72.0 / 25.4, g.mm.1 * 72.0 / 25.4);
    g.finish(frame, k)
}

fn emf_record(g: &mut Gdi, kind: u32, r: &[u8]) -> Option<()> {
    let at = |i| Some((i32le(r, i)?, i32le(r, i + 4)?));
    match kind {
        // Lines and shapes, in 32 and 16 bits.
        2..=6 | 85..=89 => {
            let n = (u32le(r, 24)? as usize).min(MAX_POINTS);
            let pts = if kind < 80 {
                points32(r, 28, n)?
            } else {
                points16(r, 28, n)?
            };
            match kind {
                2 | 85 => g.bezier(&pts, false),
                3 | 86 => g.poly(&pts, true, true),
                4 | 87 => g.poly(&pts, false, false),
                5 | 88 => g.bezier(&pts, true),
                _ => g.lines_to(&pts),
            }
        }
        7 | 8 | 90 | 91 => {
            let polys = (u32le(r, 24)? as usize).min(MAX_POINTS);
            let total = (u32le(r, 28)? as usize).min(MAX_POINTS);
            let counts: Vec<usize> = (0..polys)
                .map(|i| u32le(r, 32 + i * 4).map(|n| n as usize))
                .collect::<Option<_>>()?;
            let start = 32 + polys * 4;
            let all = if kind < 80 {
                points32(r, start, total)?
            } else {
                points16(r, start, total)?
            };
            let mut sets = Vec::new();
            let mut i = 0usize;
            for n in counts {
                let end = i.checked_add(n)?;
                sets.push(all.get(i..end)?.to_vec());
                i = end;
            }
            g.polys(&sets, matches!(kind, 8 | 91));
        }
        9 => {
            g.dc.window.1 = at(8)?;
            g.dc.window_set = true;
        }
        10 => g.dc.window.0 = at(8)?,
        11 => {
            g.dc.viewport.1 = at(8)?;
            g.dc.viewport_set = true;
        }
        12 => g.dc.viewport.0 = at(8)?,
        17 => g.dc.map_mode = u32le(r, 8)?,
        19 => g.dc.even_odd = u32le(r, 8)? != 2,
        22 => g.dc.align = u32le(r, 8)?,
        24 => g.dc.text_color = color(r, 8)?,
        27 => g.move_to(at(8)?),
        33 => g.save(),
        34 => g.restore(i64::from(u32le(r, 8)? as i32)),
        35 => g.dc.world = xform(r, 8)?,
        36 => {
            let x = xform(r, 8)?;
            g.dc.world = match u32le(r, 32)? {
                1 => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                2 => compose(&x, &g.dc.world),
                3 => compose(&g.dc.world, &x),
                _ => x,
            };
        }
        37 => g.select(u32le(r, 8)?),
        38 => {
            let style = u32le(r, 12)?;
            let o = Obj::Pen(Pen {
                width: i32le(r, 16)?,
                color: color(r, 24)?,
                none: style & 0xf == 5,
            });
            g.define(u32le(r, 8)?, o);
        }
        95 => {
            let style = u32le(r, 28)?;
            let geometric = style & 0x000f_0000 != 0;
            let o = Obj::Pen(Pen {
                width: if geometric {
                    f64::from(u32le(r, 32)?)
                } else {
                    0.0
                },
                color: color(r, 40)?,
                none: style & 0xf == 5 || u32le(r, 36)? == 1,
            });
            g.define(u32le(r, 8)?, o);
        }
        39 => {
            let o = Obj::Brush(match u32le(r, 12)? {
                1 => None,
                0 | 2 => Some(color(r, 16)?),
                _ => Some([192, 192, 192]),
            });
            g.define(u32le(r, 8)?, o);
        }
        // Pattern brushes: drawn as gray.
        93 | 94 => g.define(u32le(r, 8)?, Obj::Brush(Some([192, 192, 192]))),
        40 => {
            g.objects.remove(&u32le(r, 8)?);
        }
        42 => g.arc(
            [i32le(r, 8)?, i32le(r, 12)?, i32le(r, 16)?, i32le(r, 20)?],
            (0.0, 0.0),
            (0.0, 0.0),
            3,
        ),
        43 => g.rectangle(i32le(r, 8)?, i32le(r, 12)?, i32le(r, 16)?, i32le(r, 20)?),
        44 => g.round_rect(
            i32le(r, 8)?,
            i32le(r, 12)?,
            i32le(r, 16)?,
            i32le(r, 20)?,
            i32le(r, 24)?,
            i32le(r, 28)?,
        ),
        45..=47 | 55 => {
            let bx = [i32le(r, 8)?, i32le(r, 12)?, i32le(r, 16)?, i32le(r, 20)?];
            let k = match kind {
                45 => 0,
                46 => 1,
                47 => 2,
                _ => 4,
            };
            g.arc(bx, at(24)?, at(32)?, k);
        }
        54 => g.line_to(at(8)?),
        57 => g.dc.clockwise = u32le(r, 8)? == 2,
        59 => g.path = Some(Vec::new()),
        60 => {}
        61 => {
            if let Some(p) = &mut g.path {
                p.push(Seg::Close);
            }
        }
        62 => g.finish_path(true, false),
        63 => g.finish_path(true, true),
        64 => g.finish_path(false, true),
        // A path made a clip, or given up.
        67 | 68 => g.path = None,
        76 | 77 => {
            let dest = [i32le(r, 24)?, i32le(r, 28)?, i32le(r, 32)?, i32le(r, 36)?];
            let (off_bmi, cb_bmi) = (u32le(r, 84)? as usize, u32le(r, 88)? as usize);
            let (off_bits, cb_bits) = (u32le(r, 92)? as usize, u32le(r, 96)? as usize);
            if cb_bmi == 0 {
                g.fill_box(dest, u32le(r, 40)?);
            } else {
                let bmi = r.get(off_bmi..off_bmi.checked_add(cb_bmi)?)?;
                let bits = r.get(off_bits..off_bits.checked_add(cb_bits)?)?;
                g.bitmap(dest, bmi, bits);
            }
        }
        81 => {
            let dest = [i32le(r, 24)?, i32le(r, 28)?, i32le(r, 72)?, i32le(r, 76)?];
            let (off_bmi, cb_bmi) = (u32le(r, 48)? as usize, u32le(r, 52)? as usize);
            let (off_bits, cb_bits) = (u32le(r, 56)? as usize, u32le(r, 60)? as usize);
            let bmi = r.get(off_bmi..off_bmi.checked_add(cb_bmi)?)?;
            let bits = r.get(off_bits..off_bits.checked_add(cb_bits)?)?;
            g.bitmap(dest, bmi, bits);
        }
        82 => {
            let f = font(
                i32le(r, 12)?,
                i32le(r, 20)?,
                u32le(r, 28)? as i32,
                r.get(32..36)?.try_into().ok()?,
                face_name(r.get(40..104)?, true),
            );
            g.define(u32le(r, 8)?, Obj::Font(f));
        }
        83 | 84 => {
            let n = u32le(r, 44)? as usize;
            let off = u32le(r, 48)? as usize;
            let options = u32le(r, 52)?;
            if options & 0x10 != 0 {
                // Glyph numbers in a font, not characters.
                g.incomplete = true;
                return Some(());
            }
            let text: Vec<char> = if kind == 84 {
                let raw = r.get(off..off.checked_add(n.checked_mul(2)?)?)?;
                char::decode_utf16(
                    raw.chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]])),
                )
                .map(|c| c.unwrap_or('\u{fffd}'))
                .collect()
            } else {
                let raw = r.get(off..off.checked_add(n)?)?;
                raw.iter().map(|b| crate::rtf::decode(*b, 1252)).collect()
            };
            let off_dx = u32le(r, 72)? as usize;
            let step = if options & 0x2000 != 0 { 8 } else { 4 };
            let dx = (off_dx > 0)
                .then(|| {
                    (0..n)
                        .map(|i| i32le(r, off_dx + i * step))
                        .collect::<Option<Vec<_>>>()
                })
                .flatten()
                .filter(|v| v.len() == text.len());
            g.text(at(36)?, text, dx);
        }
        // Everything else (clipping, palettes, colour management, EMF+
        // comments) draws nothing that can be shown.
        _ => {}
    }
    Some(())
}

fn xform(r: &[u8], i: usize) -> Option<[f64; 6]> {
    Some([
        f32le(r, i)?,
        f32le(r, i + 4)?,
        f32le(r, i + 8)?,
        f32le(r, i + 12)?,
        f32le(r, i + 16)?,
        f32le(r, i + 20)?,
    ])
}

/// `first` then `then`.
fn compose(first: &[f64; 6], then: &[f64; 6]) -> [f64; 6] {
    let [a, b, c, d, e, f] = *first;
    let [a2, b2, c2, d2, e2, f2] = *then;
    [
        a * a2 + b * c2,
        a * b2 + b * d2,
        c * a2 + d * c2,
        c * b2 + d * d2,
        e * a2 + f * c2 + e2,
        e * b2 + f * d2 + f2,
    ]
}

fn wmf(d: &[u8]) -> Option<Drawing> {
    let mut g = Gdi::new(true);
    let mut at = 0usize;
    let mut inch = 0.0;
    if d.get(..4) == Some(&[0xd7, 0xcd, 0xc6, 0x9a]) {
        let (l, t, r, b) = (i16le(d, 6)?, i16le(d, 8)?, i16le(d, 10)?, i16le(d, 12)?);
        inch = f64::from(u16le(d, 14)?);
        if r != l && b != t {
            g.placeable = Some(((l.min(r), t.min(b)), ((r - l).abs(), (b - t).abs())));
        }
        at = 22;
    }
    let header = usize::from(u16le(d, at + 2)?) * 2;
    let objects = usize::from(u16le(d, at + 10)?).min(MAX_OBJECTS);
    at = at.checked_add(header.max(18))?;
    // A WMF's objects go to the lowest free place.
    let mut table: Vec<bool> = vec![false; objects.max(1)];
    for _ in 0..MAX_RECORDS {
        let (Some(words), Some(func)) = (u32le(d, at), u16le(d, at + 4)) else {
            break;
        };
        let size = (words as usize).checked_mul(2)?;
        if size < 6 {
            break;
        }
        let Some(r) = d.get(at..at.saturating_add(size)) else {
            break;
        };
        if func == 0 {
            break;
        }
        if wmf_record(&mut g, func, r, &mut table).is_none() {
            g.incomplete = true;
        }
        at += size;
    }
    let (frame, k) = match g.placeable {
        Some(f) => {
            let k = if inch > 0.0 {
                72.0 / inch
            } else {
                72.0 / 1440.0
            };
            (Some(f), (k, k))
        }
        None => {
            let we = g.dc.window.1;
            // Without a size of its own, only its shape matters: the
            // document gives the size it is shown at.
            let frame =
                g.dc.window_set
                    .then_some(((0.0, 0.0), (we.0.abs(), we.1.abs())));
            let big = frame.map_or(1.0, |f| f.1.0.max(f.1.1));
            let k = if big > 0.0 { 500.0 / big } else { 1.0 };
            (frame, (k, k))
        }
    };
    g.finish(frame, k)
}

fn wmf_record(g: &mut Gdi, func: u16, r: &[u8], table: &mut [bool]) -> Option<()> {
    let w = |i: usize| i16le(r, 6 + i * 2);
    let mut take = |g: &mut Gdi, o: Obj| {
        if let Some(i) = table.iter().position(|used| !used) {
            table[i] = true;
            g.define(i as u32, o);
        } else {
            g.incomplete = true;
        }
    };
    match func {
        0x001e => g.save(),
        0x0127 => g.restore(i64::from(w(0)? as i16)),
        0x0103 => g.dc.map_mode = w(0)? as u32,
        0x0106 => g.dc.even_odd = w(0)? as i32 != 2,
        0x012e => g.dc.align = u32::from(u16le(r, 6)?),
        0x0209 => g.dc.text_color = color(r, 6)?,
        0x020b => g.dc.window.0 = (w(1)?, w(0)?),
        0x020c => {
            g.dc.window.1 = (w(1)?, w(0)?);
            g.dc.window_set = true;
        }
        0x020d => g.dc.viewport.0 = (w(1)?, w(0)?),
        0x020e => {
            g.dc.viewport.1 = (w(1)?, w(0)?);
            g.dc.viewport_set = true;
        }
        0x020f => {
            let (x, y) = (w(1)?, w(0)?);
            g.dc.window.0 = (g.dc.window.0.0 + x, g.dc.window.0.1 + y);
        }
        0x0214 => g.move_to((w(1)?, w(0)?)),
        0x0213 => g.line_to((w(1)?, w(0)?)),
        0x0325 | 0x0324 => {
            let n = usize::from(u16le(r, 6)?);
            let pts = points16(r, 8, n)?;
            if func == 0x0324 {
                g.poly(&pts, true, true);
            } else {
                g.poly(&pts, false, false);
            }
        }
        0x0538 => {
            let polys = usize::from(u16le(r, 6)?);
            let counts: Vec<usize> = (0..polys)
                .map(|i| u16le(r, 8 + i * 2).map(usize::from))
                .collect::<Option<_>>()?;
            let mut at = 8 + polys * 2;
            let mut sets = Vec::new();
            for n in counts {
                sets.push(points16(r, at, n)?);
                at += n * 4;
            }
            g.polys(&sets, true);
        }
        0x041b => g.rectangle(w(3)?, w(2)?, w(1)?, w(0)?),
        0x0418 => g.arc([w(3)?, w(2)?, w(1)?, w(0)?], (0.0, 0.0), (0.0, 0.0), 3),
        0x061c => g.round_rect(w(5)?, w(4)?, w(3)?, w(2)?, w(1)?, w(0)?),
        0x0817 | 0x081a | 0x0830 => {
            let bx = [w(7)?, w(6)?, w(5)?, w(4)?];
            let k = match func {
                0x0817 => 0,
                0x0830 => 1,
                _ => 2,
            };
            g.arc(bx, (w(3)?, w(2)?), (w(1)?, w(0)?), k);
        }
        0x02fa => {
            let style = u16le(r, 6)?;
            let o = Obj::Pen(Pen {
                width: w(1)?,
                color: color(r, 10)?,
                none: style & 0xf == 5,
            });
            take(g, o);
        }
        0x02fc => {
            let o = Obj::Brush(match u16le(r, 6)? {
                1 => None,
                0 | 2 => Some(color(r, 8)?),
                _ => Some([192, 192, 192]),
            });
            take(g, o);
        }
        0x02fb => {
            let f = font(
                w(0)?,
                w(2)?,
                w(4)? as i32,
                r.get(16..20)?.try_into().ok()?,
                face_name(r.get(24..r.len().min(56))?, false),
            );
            take(g, Obj::Font(f));
        }
        // Palettes, pattern brushes and regions take a place too.
        0x00f7 | 0x0142 | 0x01f9 | 0x06ff => {
            let o = if func == 0x0142 || func == 0x01f9 {
                Obj::Brush(Some([192, 192, 192]))
            } else {
                Obj::Other
            };
            take(g, o);
        }
        0x012d => g.select(u32::from(u16le(r, 6)?)),
        0x01f0 => {
            let i = usize::from(u16le(r, 6)?);
            if let Some(used) = table.get_mut(i) {
                *used = false;
            }
            g.objects.remove(&(i as u32));
        }
        0x0521 => {
            let n = usize::from(u16le(r, 6)?);
            let text = r.get(8..8 + n)?;
            let after = 8 + n.div_ceil(2) * 2;
            let (y, x) = (i16le(r, after)?, i16le(r, after + 2)?);
            let text = text.iter().map(|b| crate::rtf::decode(*b, 1252)).collect();
            g.text((x, y), text, None);
        }
        0x0a32 => {
            let (y, x) = (w(0)?, w(1)?);
            let n = usize::from(u16le(r, 10)?);
            let options = u16le(r, 12)?;
            let mut at = 14;
            if options & 0x6 != 0 {
                at += 8;
            }
            let text: Vec<char> = r
                .get(at..at + n)?
                .iter()
                .map(|b| crate::rtf::decode(*b, 1252))
                .collect();
            let dx_at = at + n.div_ceil(2) * 2;
            let dx = (r.len() >= dx_at + n * 2)
                .then(|| {
                    (0..n)
                        .map(|i| i16le(r, dx_at + i * 2))
                        .collect::<Option<Vec<_>>>()
                })
                .flatten();
            g.text((x, y), text, dx);
        }
        0x0f43 => {
            // StretchDIB: rop, usage, source box, destination box, bitmap.
            let dest = [w(9)?, w(8)?, w(7)?, w(6)?];
            dib(g, [dest[0], dest[1], dest[2], dest[3]], r.get(28..)?);
        }
        0x0b41 => {
            let (dest, from) = if r.len() > 30 {
                ([w(8)?, w(7)?, w(6)?, w(5)?], 26)
            } else {
                return Some(());
            };
            dib(g, dest, r.get(from..)?);
        }
        0x0940 if r.len() > 24 => {
            let dest = [w(6)?, w(5)?, w(4)?, w(3)?];
            dib(g, dest, r.get(22..)?);
        }
        _ => {}
    }
    Some(())
}

/// A packed bitmap (header, colours, rows) set in `dest`: x, y, w, h.
fn dib(g: &mut Gdi, dest: [f64; 4], packed: &[u8]) {
    let Some(head) = u32le(packed, 0).map(|h| h as usize) else {
        return;
    };
    let bits = u16le(packed, 14).unwrap_or(24);
    let used = u32le(packed, 32).unwrap_or(0) as usize;
    let colors = match (used, bits) {
        (0, 1 | 4 | 8) => 1usize << bits,
        (n, _) => n.min(256),
    };
    let split = head.saturating_add(colors * 4);
    if split > packed.len() {
        g.incomplete = true;
        return;
    }
    let (bmi, rows) = packed.split_at(split);
    g.bitmap(dest, bmi, rows);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small EMF: a filled square and a word, a hundred device units
    /// across at 100 pixels to 25.4 mm.
    fn sample() -> Vec<u8> {
        let mut recs: Vec<Vec<u8>> = Vec::new();
        let rec = |kind: u32, body: &[u8]| {
            let mut r = kind.to_le_bytes().to_vec();
            r.extend(((body.len() + 8) as u32).to_le_bytes());
            r.extend(body);
            r
        };
        let mut head = vec![0u8; 100];
        let put = |h: &mut Vec<u8>, i: usize, v: i32| h[i..i + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut head, 0, 1);
        put(&mut head, 4, 108);
        put(&mut head, 24, 0);
        put(&mut head, 28, 0);
        put(&mut head, 32, 2540);
        put(&mut head, 36, 2540);
        head[40..44].copy_from_slice(b" EMF");
        put(&mut head, 72, 100);
        put(&mut head, 76, 100);
        put(&mut head, 80, 25);
        put(&mut head, 84, 25);
        head.truncate(108.min(head.len()));
        head.resize(108, 0);
        // Brush 1, red, selected.
        let mut b = 1u32.to_le_bytes().to_vec();
        b.extend(0u32.to_le_bytes());
        b.extend([255, 0, 0, 0]);
        b.extend(0u32.to_le_bytes());
        recs.push(rec(39, &b));
        recs.push(rec(37, &1u32.to_le_bytes()));
        let mut rect = Vec::new();
        for v in [10i32, 10, 50, 50] {
            rect.extend(v.to_le_bytes());
        }
        recs.push(rec(43, &rect));
        // "Hi" at (10, 60).
        let mut t = vec![0u8; 28];
        t.extend(10i32.to_le_bytes());
        t.extend(60i32.to_le_bytes());
        t.extend(2u32.to_le_bytes());
        t.extend(76u32.to_le_bytes());
        t.extend(0u32.to_le_bytes());
        t.extend([0u8; 16]);
        t.extend(0u32.to_le_bytes());
        t.extend([b'H', 0, b'i', 0]);
        recs.push(rec(84, &t));
        recs.push(rec(14, &[0; 12]));
        let mut out = head;
        for r in recs {
            out.extend(r);
        }
        out
    }

    #[test]
    fn reads_shapes_and_text_from_an_emf() {
        let d = read(&sample()).expect("read");
        assert!((d.width - 72.0).abs() < 1.0, "{}", d.width);
        let mut fills = 0;
        let mut words = String::new();
        for s in &d.shapes {
            match s {
                Shape::Path {
                    fill: Some([255, 0, 0]),
                    ..
                } => fills += 1,
                Shape::Text(t) => words.extend(t.text.iter()),
                _ => {}
            }
        }
        assert_eq!(fills, 1);
        assert_eq!(words, "Hi");
    }

    #[test]
    fn damaged_metafiles_are_refused_or_cut_short() {
        let whole = sample();
        for n in 0..whole.len() {
            let _ = read(&whole[..n]);
            let mut bad = whole.clone();
            bad[n] ^= 0xff;
            let _ = read(&bad);
        }
    }

    #[test]
    fn symbol_characters_become_unicode() {
        assert_eq!(symbol('a'), 'α');
        assert_eq!(symbol('\u{f053}'), 'Σ');
        assert_eq!(symbol('\u{f0e5}'), '∑');
        assert_eq!(symbol('\u{f0a3}'), '≤');
    }
}

#[cfg(test)]
mod probe {
    #[test]
    fn probe_file() {
        let Ok(p) = std::env::var("ATELIER_METAFILE") else {
            return;
        };
        let d = std::fs::read(p).unwrap();
        let r = super::read(&d);
        match r {
            None => eprintln!("NONE"),
            Some(d) => {
                eprintln!(
                    "{} x {} incomplete {} shapes {}",
                    d.width,
                    d.height,
                    d.incomplete,
                    d.shapes.len()
                );
                for s in d.shapes.iter().take(12) {
                    eprintln!("{s:?}");
                }
            }
        }
    }
}
