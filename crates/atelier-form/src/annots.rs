//! Annotations made in the viewer: highlights over text, comments (sticky
//! notes) and ink (freehand drawing and signatures). Each is written with
//! its own appearance stream, so every PDF app draws it the same way.

use atelier_raster::{Point, Transform};
use atelier_render::TextGlyph;
use atelier_syntax::{Dict, Name, ObjRef, Object, PdfString, Result, Stream, Update};

/// Standard PDF review metadata. Authorship is descriptive, not authenticated.
#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub text: String,
    pub author: String,
    pub subject: String,
    pub created: String,
    pub modified: String,
    /// PDF review state: Accepted or Rejected; None means pending.
    pub state: Option<String>,
}

/// The appearance and content of an editable annotation box.
#[derive(Debug, Clone, PartialEq)]
pub enum BoxContent {
    Rectangle,
    Ellipse,
    Text(String),
}

/// What an annotation marks.
#[derive(Debug, Clone, PartialEq)]
pub enum Graphic {
    Rectangle,
    Ellipse,
    Arrow,
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Markup {
    /// Boxes over text, each bottom left, bottom right, top right, top
    /// left in user space.
    Highlight { quads: Vec<[Point; 4]> },
    /// Underline or strikeout over selected text.
    TextLine {
        quads: Vec<[Point; 4]>,
        strike: bool,
    },
    /// A comment pinned at a point (the icon's top left).
    Note { at: Point, review: Review },
    /// An inline highlight with an attached review note.
    Comment {
        quads: Vec<[Point; 4]>,
        review: Review,
    },
    /// A rectangle, ellipse, or text box in PDF page coordinates.
    Box {
        bounds: [f64; 4],
        content: BoxContent,
    },
    /// Freehand lines, `width` points wide.
    Ink {
        strokes: Vec<Vec<Point>>,
        width: f64,
    },
    Graphic {
        kind: Graphic,
        from: Point,
        to: Point,
        width: f64,
    },
}

/// An annotation to add, in the colour it is drawn with (RGB, 0 to 1).
#[derive(Debug, Clone, PartialEq)]
pub struct NewAnnot {
    pub markup: Markup,
    pub color: [f64; 3],
}

/// The size of a comment's icon, in points.
pub const NOTE_SIZE: f64 = 20.0;

impl NewAnnot {
    pub fn review(&self) -> Option<&Review> {
        match &self.markup {
            Markup::Note { review, .. } | Markup::Comment { review, .. } => Some(review),
            _ => None,
        }
    }
    pub fn set_review(&mut self, value: Review) -> bool {
        match &mut self.markup {
            Markup::Note { review, .. } | Markup::Comment { review, .. } => {
                *review = value;
                true
            }
            _ => false,
        }
    }

    /// The box the annotation covers, in user space.
    pub fn rect(&self) -> [f64; 4] {
        let grow = |pts: &mut dyn Iterator<Item = Point>, by: f64| {
            let mut r = [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for p in pts {
                r = [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)];
            }
            if r[0] > r[2] {
                return [0.0; 4];
            }
            [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
        };
        match &self.markup {
            Markup::Highlight { quads }
            | Markup::Comment { quads, .. }
            | Markup::TextLine { quads, .. } => grow(&mut quads.iter().flatten().copied(), 0.0),
            Markup::Note { at, .. } => [at.x, at.y - NOTE_SIZE, at.x + NOTE_SIZE, at.y],
            Markup::Box { bounds, .. } => *bounds,
            Markup::Ink { strokes, width } => {
                grow(&mut strokes.iter().flatten().copied(), width / 2.0 + 1.0)
            }
            Markup::Graphic {
                kind,
                from,
                to,
                width,
            } => {
                let mut points = vec![*from, *to];
                if matches!(kind, Graphic::Arrow) {
                    points.extend(arrow_head(*from, *to, *width));
                }
                grow(&mut points.into_iter(), width / 2.0 + 1.0)
            }
        }
    }

    pub(crate) fn transform(&mut self, transform: Transform) {
        let point = |p: &mut Point| *p = transform.apply(*p);
        match &mut self.markup {
            Markup::Highlight { quads }
            | Markup::TextLine { quads, .. }
            | Markup::Comment { quads, .. } => quads.iter_mut().flatten().for_each(point),
            Markup::Note { at, .. } => point(at),
            Markup::Ink { strokes, width } => {
                strokes.iter_mut().flatten().for_each(point);
                *width *= transform.determinant().abs().sqrt();
            }
            Markup::Box { bounds, .. } => {
                let [left, bottom, right, top] = *bounds;
                let corners = [
                    Point::new(left, bottom),
                    Point::new(left, top),
                    Point::new(right, bottom),
                    Point::new(right, top),
                ]
                .map(|p| transform.apply(p));
                let [first, remaining @ ..] = corners;
                *bounds = remaining
                    .iter()
                    .fold([first.x, first.y, first.x, first.y], |b, p| {
                        [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
                    });
            }
            Markup::Graphic {
                from, to, width, ..
            } => {
                point(from);
                point(to);
                *width *= transform.determinant().abs().sqrt();
            }
        }
    }
}

fn arrow_head(from: Point, to: Point, width: f64) -> [Point; 2] {
    let delta = to - from;
    let along = delta.normalize();
    let length = (width * 5.0).max(7.0).min(delta.length() * 0.5);
    let base = to - along * length;
    let sideways = along.perp() * (length * 0.45);
    [base + sideways, base - sideways]
}

/// Joins the glyphs of a selection into one box per line of text.
pub fn line_quads(glyphs: &[TextGlyph]) -> Vec<[Point; 4]> {
    let mut out: Vec<[Point; 4]> = Vec::new();
    let mut last: Option<[Point; 4]> = None;
    for g in glyphs {
        let [bl, br, tr, tl] = g.quad;
        let height = (tl - bl).length();
        if height <= 0.0 {
            continue;
        }
        let joins = last.is_some_and(|q| {
            let along = q[1] - q[0];
            let len = along.length().max(1e-9);
            let gap = bl - q[1];
            // How far the glyph sits from the line, square to it.
            let off = (gap.x * -along.y + gap.y * along.x).abs() / len;
            off < height * 0.5 && gap.length() < height * 3.0
        });
        if joins {
            if let Some(q) = out.last_mut() {
                q[1] = br;
                q[2] = tr;
            }
        } else if !g.text.trim().is_empty() {
            out.push([bl, br, tr, tl]);
        } else {
            continue;
        }
        last = out.last().copied();
    }
    out
}

fn num(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn rect_obj(r: [f64; 4]) -> Object {
    Object::Array(r.iter().map(|&v| Object::Real(v)).collect())
}

fn name(s: &str) -> Object {
    Object::Name(Name::new(s))
}

/// The time now as a PDF date, in UTC.
pub fn annotation_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "D:{y:04}{m:02}{d:02}{:02}{:02}{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

pub(crate) fn write_review(dict: &mut Dict, review: &Review) {
    if let Some(state) = &review.state {
        dict.insert("StateModel", Object::String(PdfString::from_text("Review")));
        dict.insert("State", Object::String(PdfString::from_text(state)));
    }

    for (key, text) in [
        ("Contents", &review.text),
        ("T", &review.author),
        ("Subj", &review.subject),
        ("CreationDate", &review.created),
        ("M", &review.modified),
    ] {
        dict.insert(key, Object::String(PdfString::from_text(text)));
    }
}

/// Whether the standard PDF text box can show all of the supplied text.
pub fn box_text_fits(doc: &atelier_syntax::Document, text: &str, width: f64, height: f64) -> bool {
    if text.trim().is_empty() || width <= 8.0 || height < 18.0 {
        return false;
    }
    let chosen = crate::appearance::fallback_font(doc);
    let font = &chosen.font;
    let lines = box_lines(font, text, width);
    18.0 + 15.0 * lines.len().saturating_sub(1) as f64 <= height
        && lines.iter().all(|line| {
            font.encode(line)
                .is_some_and(|bytes| font.width(&bytes) * 12.0 <= width - 8.0)
        })
}

fn box_lines(font: &atelier_render::TextFont, text: &str, width: f64) -> Vec<String> {
    atelier_render::wrap_measured(text, (width - 8.0).max(1.0), |line| {
        font.width(&crate::appearance::encode_lossy(font, line).0) * 12.0
    })
}

/// The drawing of an annotation, in user space.
fn appearance(doc: &atelier_syntax::Document, a: &NewAnnot) -> (Vec<u8>, Dict) {
    let [r, g, b] = a.color.map(num);
    let mut resources = Dict::new();
    let mut ops = String::new();
    match &a.markup {
        Markup::Highlight { quads } | Markup::Comment { quads, .. } => {
            // Multiply, so the text shows through like a marker pen.
            let mut gs = Dict::new();
            gs.insert("Type", name("ExtGState"));
            gs.insert("BM", name("Multiply"));
            let mut states = Dict::new();
            states.insert("H", Object::Dict(gs));
            resources.insert("ExtGState", Object::Dict(states));
            ops.push_str(&format!("/H gs {r} {g} {b} rg\n"));
            for q in quads {
                ops.push_str(&format!(
                    "{} {} m {} {} l {} {} l {} {} l h f\n",
                    num(q[0].x),
                    num(q[0].y),
                    num(q[1].x),
                    num(q[1].y),
                    num(q[2].x),
                    num(q[2].y),
                    num(q[3].x),
                    num(q[3].y)
                ));
            }
        }
        Markup::TextLine { quads, strike } => {
            ops.push_str(&format!("{r} {g} {b} RG 1 w\n"));
            for q in quads {
                let t = if *strike { 0.45 } else { 0.08 };
                let left = q[0] + (q[3] - q[0]) * t;
                let right = q[1] + (q[2] - q[1]) * t;
                ops.push_str(&format!(
                    "{} {} m {} {} l S\n",
                    num(left.x),
                    num(left.y),
                    num(right.x),
                    num(right.y)
                ));
            }
        }
        Markup::Note { at, .. } => {
            // A folded note: the colour, a dark edge and three lines.
            let (x, y, s) = (at.x, at.y - NOTE_SIZE, NOTE_SIZE);
            ops.push_str(&format!(
                "{r} {g} {b} rg 0.25 0.25 0.25 RG 1 w\n\
                 {} {} {} {} re B\n0.25 0.25 0.25 RG 1.2 w\n",
                num(x + 0.5),
                num(y + 0.5),
                num(s - 1.0),
                num(s - 1.0)
            ));
            for i in 1..=3 {
                let ly = y + s - s * f64::from(i) / 4.0;
                ops.push_str(&format!(
                    "{} {} m {} {} l S\n",
                    num(x + 4.0),
                    num(ly),
                    num(x + s - 4.0),
                    num(ly)
                ));
            }
        }
        Markup::Box {
            bounds: [x0, y0, x1, y1],
            content,
        } => {
            let (w, h) = (x1 - x0, y1 - y0);
            use std::fmt::Write as _;
            let _ = writeln!(ops, "q 1 0 0 1 {} {} cm", num(*x0), num(*y0));
            match content {
                BoxContent::Rectangle => {
                    let _ = writeln!(
                        ops,
                        "{r} {g} {b} RG 1.5 w 0.75 0.75 {} {} re S",
                        num((w - 1.5).max(0.0)),
                        num((h - 1.5).max(0.0))
                    );
                }
                BoxContent::Ellipse => {
                    let (cx, cy) = (w / 2.0, h / 2.0);
                    let (rx, ry) = ((cx - 0.75).max(0.0), (cy - 0.75).max(0.0));
                    let k = 0.552_284_749_8;
                    let _ = writeln!(ops, "{r} {g} {b} RG 1.5 w {} {} m", num(cx + rx), num(cy));
                    for [x, y, a, b, c, d] in [
                        [cx + rx, cy + k * ry, cx + k * rx, cy + ry, cx, cy + ry],
                        [cx - k * rx, cy + ry, cx - rx, cy + k * ry, cx - rx, cy],
                        [cx - rx, cy - k * ry, cx - k * rx, cy - ry, cx, cy - ry],
                        [cx + k * rx, cy - ry, cx + rx, cy - k * ry, cx + rx, cy],
                    ] {
                        let [x, y, a, b, c0, d] = [x, y, a, b, c, d].map(num);
                        let _ = writeln!(ops, "{x} {y} {a} {b} {c0} {d} c");
                    }
                    ops.push_str("h S\n");
                }
                BoxContent::Text(text) => {
                    let chosen = crate::appearance::fallback_font(doc);
                    let font = &chosen.font;
                    let lines = box_lines(font, text, w);
                    let _ = writeln!(
                        ops,
                        "0 0 {} {} re W n {r} {g} {b} rg BT /AtelierHelv 12 Tf 15 TL 4 {} Td",
                        num(w),
                        num(h),
                        num(h - 14.0)
                    );
                    for line in lines {
                        ops.push('<');
                        for byte in crate::appearance::encode_lossy(font, &line).0 {
                            let _ = write!(ops, "{byte:02X}");
                        }
                        ops.push_str("> Tj T*\n");
                    }
                    ops.push_str("ET\n");
                    let mut fonts = Dict::new();
                    fonts.insert("AtelierHelv", chosen.object);
                    resources.insert("Font", Object::Dict(fonts));
                }
            }
            ops.push_str("Q\n");
        }
        Markup::Ink { strokes, width } => {
            ops.push_str(&format!("{r} {g} {b} RG {} w 1 J 1 j\n", num(*width)));
            for s in strokes {
                let Some(first) = s.first() else { continue };
                ops.push_str(&format!("{} {} m\n", num(first.x), num(first.y)));
                if s.len() == 1 {
                    // A dot.
                    ops.push_str(&format!("{} {} l\n", num(first.x), num(first.y)));
                }
                for p in &s[1..] {
                    ops.push_str(&format!("{} {} l\n", num(p.x), num(p.y)));
                }
                ops.push_str("S\n");
            }
        }
        Markup::Graphic {
            kind,
            from,
            to,
            width,
        } => {
            let (x, y) = (from.x.min(to.x), from.y.min(to.y));
            let (w, h) = ((from.x - to.x).abs(), (from.y - to.y).abs());
            ops.push_str(&format!(
                "{r} {g} {b} RG {r} {g} {b} rg {} w 1 j\n",
                num(*width)
            ));
            match kind {
                Graphic::Rectangle => ops.push_str(&format!(
                    "{} {} {} {} re S\n",
                    num(x),
                    num(y),
                    num(w),
                    num(h)
                )),
                Graphic::Ellipse => {
                    let (cx, cy, rx, ry) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
                    let cardinal = [
                        Point::new(cx + rx, cy),
                        Point::new(cx, cy + ry),
                        Point::new(cx - rx, cy),
                        Point::new(cx, cy - ry),
                    ];
                    let tangent = [
                        Point::new(0.0, ry),
                        Point::new(-rx, 0.0),
                        Point::new(0.0, -ry),
                        Point::new(rx, 0.0),
                    ];
                    ops.push_str(&format!(
                        "{} {} m\n",
                        num(cardinal[0].x),
                        num(cardinal[0].y)
                    ));
                    for i in 0..4 {
                        let j = (i + 1) % 4;
                        let a = cardinal[i] + tangent[i] * 0.55228475;
                        let b = cardinal[j] - tangent[j] * 0.55228475;
                        let c = cardinal[j];
                        ops.push_str(&format!(
                            "{} {} {} {} {} {} c\n",
                            num(a.x),
                            num(a.y),
                            num(b.x),
                            num(b.y),
                            num(c.x),
                            num(c.y)
                        ));
                    }
                    ops.push_str("h S\n");
                }
                Graphic::Arrow => {
                    let [a, b] = arrow_head(*from, *to, *width);
                    ops.push_str(&format!(
                        "{} {} m {} {} l S\n{} {} m {} {} l {} {} l S\n",
                        num(from.x),
                        num(from.y),
                        num(to.x),
                        num(to.y),
                        num(a.x),
                        num(a.y),
                        num(to.x),
                        num(to.y),
                        num(b.x),
                        num(b.y)
                    ));
                }
                Graphic::Text(text) => {
                    let font = crate::appearance::fallback_font(doc);
                    let mut fonts = Dict::new();
                    fonts.insert(Name(font.name.clone()), font.object);
                    resources.insert("Font", Object::Dict(fonts));
                    let columns = (w / 7.0).max(1.0) as usize;
                    let mut lines = Vec::new();
                    for line in text.lines() {
                        let chars: Vec<_> = line.chars().collect();
                        lines.extend(
                            chars
                                .chunks(columns)
                                .map(|part| part.iter().copied().collect::<String>()),
                        );
                    }
                    let size = ((h - 6.0) / lines.len().max(1) as f64 / 1.2).clamp(3.0, 12.0);
                    ops.push_str(&format!(
                        "{} {} {} {} re S\nBT /AtelierHelv {} Tf\n",
                        num(x),
                        num(y),
                        num(w),
                        num(h),
                        num(size)
                    ));
                    for (index, line) in lines.iter().enumerate() {
                        let baseline = y + h - 3.0 - size - index as f64 * size * 1.2;
                        let (text, _) = crate::appearance::encode_lossy(&font.font, line);
                        ops.push_str(&format!(
                            "1 0 0 1 {} {} Tm {} Tj\n",
                            num(x + 3.0),
                            num(baseline),
                            PdfString::literal(text)
                        ));
                    }
                    ops.push_str("ET\n");
                }
            }
        }
    }
    (ops.into_bytes(), resources)
}

/// Writes an annotation onto a page and returns it.
pub(crate) fn add(update: &mut Update, page: ObjRef, a: &NewAnnot, n: usize) -> Result<ObjRef> {
    let rect = a.rect();
    let (content, resources) = appearance(update.document(), a);
    let mut ap = Dict::new();
    ap.insert("Type", name("XObject"));
    ap.insert("Subtype", name("Form"));
    ap.insert("BBox", rect_obj(rect));
    ap.insert("Resources", Object::Dict(resources));
    let packed = atelier_filters::encode_flate(&content);
    ap.insert("Filter", name("FlateDecode"));
    ap.insert("Length", Object::Integer(packed.len() as i64));
    let ap = update.add(Object::Stream(Stream {
        dict: ap,
        data: packed.into(),
    }));
    let mut d = Dict::new();
    d.insert("Type", name("Annot"));
    let date = a
        .review()
        .map_or_else(annotation_date, |review| review.created.clone());
    d.insert(
        "NM",
        Object::String(PdfString::from_text(&format!("atelier-{date}-{n}"))),
    );
    d.insert(
        "M",
        Object::String(PdfString::from_text(
            a.review()
                .map_or(date.as_str(), |review| review.modified.as_str()),
        )),
    );
    d.insert("CreationDate", Object::String(PdfString::from_text(&date)));
    d.insert("Rect", rect_obj(rect));
    d.insert(
        "C",
        Object::Array(a.color.iter().map(|&c| Object::Real(c)).collect()),
    );
    // Print.
    d.insert("F", Object::Integer(4));
    d.insert("P", Object::Reference(page));
    let mut aps = Dict::new();
    aps.insert("N", Object::Reference(ap));
    d.insert("AP", Object::Dict(aps));
    match &a.markup {
        Markup::Highlight { quads }
        | Markup::Comment { quads, .. }
        | Markup::TextLine { quads, .. } => {
            let subtype = match &a.markup {
                Markup::TextLine { strike: true, .. } => "StrikeOut",
                Markup::TextLine { strike: false, .. } => "Underline",
                _ => "Highlight",
            };
            d.insert("Subtype", name(subtype));
            // QuadPoints go top left, top right, bottom left, bottom right.
            let mut pts = Vec::new();
            for q in quads {
                for p in [q[3], q[2], q[0], q[1]] {
                    pts.push(Object::Real(p.x));
                    pts.push(Object::Real(p.y));
                }
            }
            d.insert("QuadPoints", Object::Array(pts));
        }
        Markup::Note { .. } => {
            d.insert("Subtype", name("Text"));
            d.insert("Name", name("Comment"));
            d.insert("Open", Object::Bool(false));
            // NoZoom and NoRotate, as sticky notes are.
            d.insert("F", Object::Integer(4 | 8 | 16));
        }
        Markup::Box { content, .. } => {
            let subtype = match content {
                BoxContent::Rectangle => "Square",
                BoxContent::Ellipse => "Circle",
                BoxContent::Text(text) => {
                    d.insert("Contents", Object::String(PdfString::from_text(text)));
                    let [r, g, b] = a.color.map(num);
                    d.insert(
                        "DA",
                        Object::String(PdfString::from_text(&format!(
                            "/AtelierHelv 12 Tf {r} {g} {b} rg"
                        ))),
                    );
                    "FreeText"
                }
            };
            d.insert("Subtype", name(subtype));
            if !matches!(content, BoxContent::Text(_)) {
                let mut border = Dict::new();
                border.insert("W", Object::Real(1.5));
                d.insert("BS", Object::Dict(border));
            }
        }
        Markup::Ink { strokes, width } => {
            d.insert("Subtype", name("Ink"));
            let list = strokes
                .iter()
                .map(|s| {
                    Object::Array(
                        s.iter()
                            .flat_map(|p| [Object::Real(p.x), Object::Real(p.y)])
                            .collect(),
                    )
                })
                .collect();
            d.insert("InkList", Object::Array(list));
            let mut bs = Dict::new();
            bs.insert("W", Object::Real(*width));
            d.insert("BS", Object::Dict(bs));
        }
        Markup::Graphic {
            kind,
            from,
            to,
            width,
        } => {
            let subtype = match kind {
                Graphic::Rectangle => "Square",
                Graphic::Ellipse => "Circle",
                Graphic::Arrow => "Line",
                Graphic::Text(_) => "FreeText",
            };
            d.insert("Subtype", name(subtype));
            let mut border = Dict::new();
            border.insert("W", Object::Real(*width));
            d.insert("BS", Object::Dict(border));
            if matches!(kind, Graphic::Arrow) {
                d.insert("L", rect_obj([from.x, from.y, to.x, to.y]));
                d.insert("LE", Object::Array(vec![name("None"), name("OpenArrow")]));
            }
            if let Graphic::Text(text) = kind {
                d.insert("Contents", Object::String(PdfString::from_text(text)));
                d.insert(
                    "DA",
                    Object::String(PdfString::from_text("/Helv 12 Tf 0 g")),
                );
            }
        }
    }
    if let Some(review) = a.review() {
        write_review(&mut d, review);
    }
    let annot = update.add(Object::Dict(d));
    let Object::Dict(mut page_dict) = update.get(page)? else {
        return Ok(annot);
    };
    let mut list = match page_dict.get(b"Annots") {
        Some(a) => match update.resolve(a)? {
            Object::Array(items) => items,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    list.push(Object::Reference(annot));
    page_dict.insert("Annots", Object::Array(list));
    update.set(page, Object::Dict(page_dict));
    Ok(annot)
}

/// Places upright text in a PDF user-space rectangle on a rotated page.
pub fn add_display_stamp(
    update: &mut Update<'_>,
    page: &atelier_syntax::Page,
    bounds: [f64; 4],
    text: &str,
    color: [f64; 3],
) -> Result<()> {
    let page_ref = page.obj_ref.ok_or_else(|| {
        atelier_syntax::Error::Unsupported("stamping requires an indirect page".into())
    })?;
    let [x0, y0, x1, y1] = bounds;
    let (mut width, mut height) = (x1 - x0, y1 - y0);
    if page.rotate % 180 == 90 {
        std::mem::swap(&mut width, &mut height);
    }
    if !box_text_fits(update.document(), text, width, height) {
        return Err(atelier_syntax::Error::Unsupported(
            "review stamp text does not fit or cannot be represented by the annotation font".into(),
        ));
    }
    let stamp = NewAnnot {
        markup: Markup::Box {
            bounds: [0.0, 0.0, width, height],
            content: BoxContent::Text(text.into()),
        },
        color,
    };
    let annotation = add(
        update,
        page_ref,
        &stamp,
        update.document().next_object_number() as usize,
    )?;
    let Object::Dict(mut dict) = update.get(annotation)? else {
        unreachable!()
    };
    let ap = dict
        .get(b"AP")
        .and_then(Object::as_dict)
        .and_then(|d| d.get(b"N"))
        .and_then(Object::as_reference)
        .ok_or_else(|| atelier_syntax::Error::Structure("missing stamp appearance".into()))?;
    let Object::Stream(mut stream) = update.get(ap)? else {
        unreachable!()
    };
    let matrix = match page.rotate {
        90 => [0, 1, -1, 0, 0, 0],
        180 => [-1, 0, 0, -1, 0, 0],
        270 => [0, -1, 1, 0, 0, 0],
        _ => [1, 0, 0, 1, 0, 0],
    };
    stream.dict.insert(
        "Matrix",
        Object::Array(matrix.map(Object::Integer).to_vec()),
    );
    dict.insert("Rect", rect_obj(bounds));
    update.set(ap, Object::Stream(stream));
    update.set(annotation, Object::Dict(dict));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_pdf_dates() {
        let d = annotation_date();
        assert!(
            d.starts_with("D:20") && d.ends_with('Z') && d.len() == 17,
            "{d}"
        );
    }
}
