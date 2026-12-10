//! Writes laid-out pages as a PDF.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use atelier_filters::encode_flate;
use atelier_syntax::{Dict, Name, ObjRef, Object, PdfString, Stream, serialize};

use crate::layout::{Graphic, Op, Output, Vector, VectorOp};
use crate::metafile::Seg;
use crate::model::Rgb;

#[derive(Default)]
struct Writer {
    objects: Vec<Object>,
}

fn name(s: &str) -> Object {
    Object::Name(Name::new(s))
}

fn int(n: usize) -> Object {
    Object::Integer(n as i64)
}

fn dict(entries: Vec<(&str, Object)>) -> Dict {
    let mut d = Dict::new();
    for (k, v) in entries {
        d.insert(Name::new(k), v);
    }
    d
}

fn numbers(list: &[f64]) -> Object {
    Object::Array(
        list.iter()
            .map(|v| Object::Real((v * 1000.0).round() / 1000.0))
            .collect(),
    )
}

impl Writer {
    fn reserve(&mut self) -> usize {
        self.objects.push(Object::Null);
        self.objects.len()
    }

    fn add(&mut self, o: Object) -> Object {
        let n = self.reserve();
        self.objects[n - 1] = o;
        reference(n)
    }

    /// A stream, packed unless it already is.
    fn stream(&mut self, mut d: Dict, data: &[u8], pack: bool) -> Object {
        let data = if pack {
            d.insert(Name::new("Filter"), name("FlateDecode"));
            encode_flate(data)
        } else {
            data.to_vec()
        };
        d.insert(Name::new("Length"), int(data.len()));
        self.add(Object::Stream(Stream {
            dict: d,
            data: data.into(),
        }))
    }

    fn finish(self, root: Object, info: Object) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut at = Vec::new();
        for (i, o) in self.objects.iter().enumerate() {
            at.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).bytes());
            serialize(&mut out, o);
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
        for a in &at {
            out.extend(format!("{a:010} 00000 n \n").bytes());
        }
        out.extend(b"trailer\n");
        let trailer = dict(vec![
            ("Size", int(at.len() + 1)),
            ("Root", root),
            ("Info", info),
        ]);
        serialize(&mut out, &Object::Dict(trailer));
        out.extend(format!("\nstartxref\n{xref}\n%%EOF\n").bytes());
        out
    }
}

fn reference(n: usize) -> Object {
    Object::Reference(ObjRef {
        num: n as u32,
        generation: 0,
    })
}

fn unicode_map(used: &BTreeMap<u32, char>) -> Vec<u8> {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
         /CMapName /Adobe-Identity-UCS def /CMapType 2 def\n\
         1 begincodespacerange <0000> <FFFF> endcodespacerange\n",
    );
    let all: Vec<_> = used.iter().collect();
    for part in all.chunks(100) {
        let _ = writeln!(s, "{} beginbfchar", part.len());
        for (g, c) in part {
            let mut units = [0; 2];
            let hex: String = c
                .encode_utf16(&mut units)
                .iter()
                .map(|u| format!("{u:04X}"))
                .collect();
            let _ = writeln!(s, "<{g:04X}> <{hex}>");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap CMapName currentdict /CMap defineresource pop end end\n");
    s.into_bytes()
}

fn paint(c: Rgb, kind: &str) -> String {
    let f = |v: u8| (f64::from(v) / 255.0 * 1000.0).round() / 1000.0;
    format!("{} {} {} {kind}\n", f(c[0]), f(c[1]), f(c[2]))
}

/// Glyphs set from (x, y) on a page that runs up, turned `angle` degrees.
#[allow(clippy::too_many_arguments)]
fn text(
    s: &mut String,
    out: &Output,
    face: usize,
    size: f64,
    color: Rgb,
    (x, y): (f64, f64),
    angle: f64,
    glyphs: &[(u32, f64)],
) {
    let f = &out.fonts.faces[face];
    s.push_str("BT ");
    s.push_str(&paint(color, "rg"));
    if f.fake_bold {
        s.push_str(&paint(color, "RG"));
        let _ = write!(s, "2 Tr {:.3} w ", size / 30.0);
    }
    let slant = if f.fake_italic { 0.21 } else { 0.0 };
    let (sin, cos) = angle.to_radians().sin_cos();
    let _ = write!(
        s,
        "/F{face} {size:.3} Tf {cos:.4} {sin:.4} {:.4} {:.4} {x:.3} {y:.3} Tm [<",
        slant * cos - sin,
        slant * sin + cos,
    );
    for (g, adv) in glyphs {
        let _ = write!(s, "{g:04X}");
        let off = (f.advance(*g) * size - adv) / size * 1000.0;
        if off.abs() > 0.05 {
            let _ = write!(s, "> {off:.2} <");
        }
    }
    s.push_str(">] TJ");
    if f.fake_bold {
        s.push_str(" 0 Tr");
    }
    s.push_str(" ET\n");
}

/// Writes path segments given in y-down points of a drawing `h` tall.
fn trace(s: &mut String, segs: &[Seg], h: f64) {
    let pt = |s: &mut String, (x, y): (f64, f64)| {
        let _ = write!(s, "{x:.3} {:.3} ", h - y);
    };
    for g in segs {
        match g {
            Seg::Move(p) => {
                pt(s, *p);
                s.push_str(
                    "m
",
                );
            }
            Seg::Line(p) => {
                pt(s, *p);
                s.push_str(
                    "l
",
                );
            }
            Seg::Curve(a, b, c) => {
                pt(s, *a);
                pt(s, *b);
                pt(s, *c);
                s.push_str(
                    "c
",
                );
            }
            Seg::Close => s.push_str(
                "h
",
            ),
        }
    }
}

/// The ExtGState resource name for fill and stroke opacity in thousandths.
pub(crate) fn alpha_name(fill: u16, stroke: u16) -> String {
    format!("A{fill}_{stroke}")
}

/// A drawing's content, in its own points with y running up.
fn drawing(v: &Vector, out: &Output) -> String {
    let mut s = String::from("1 J 1 j\n");
    let h = v.height;
    let mut depth = 0usize;
    for op in &v.ops {
        match op {
            VectorOp::Save => {
                depth += 1;
                s.push_str(
                    "q
",
                );
            }
            VectorOp::Restore => {
                if depth > 0 {
                    depth -= 1;
                    s.push_str(
                        "Q
",
                    );
                }
            }
            VectorOp::Transform([a, b, c, d, e, f]) => {
                // The same matrix in y-up points: flip, apply, flip back.
                let _ = writeln!(
                    s,
                    "{a:.6} {:.6} {:.6} {d:.6} {:.3} {:.3} cm",
                    -b,
                    -c,
                    c * h + e,
                    h - d * h - f
                );
            }
            VectorOp::Clip { segs, even_odd } => {
                trace(&mut s, segs, h);
                s.push_str(if *even_odd {
                    "W* n
"
                } else {
                    "W n
"
                });
            }
            VectorOp::Dash(d) => {
                s.push('[');
                for (i, v) in d.iter().enumerate() {
                    let _ = write!(s, "{}{v:.3}", if i > 0 { " " } else { "" });
                }
                s.push_str(
                    "] 0 d
",
                );
            }
            VectorOp::Alpha(fill, stroke) => {
                let _ = writeln!(s, "/{} gs", alpha_name(*fill, *stroke));
            }
            VectorOp::Path {
                segs,
                fill,
                even_odd,
                stroke,
            } => {
                if let Some(c) = fill {
                    s.push_str(&paint(*c, "rg"));
                }
                if let Some((c, width)) = stroke {
                    s.push_str(&paint(*c, "RG"));
                    let _ = writeln!(s, "{width:.3} w");
                }
                trace(&mut s, segs, h);
                let star = if *even_odd { "*" } else { "" };
                s.push_str(match (fill.is_some(), stroke.is_some()) {
                    (true, true) => {
                        if *even_odd {
                            "B*\n"
                        } else {
                            "B\n"
                        }
                    }
                    (true, false) => {
                        if star.is_empty() {
                            "f\n"
                        } else {
                            "f*\n"
                        }
                    }
                    (false, true) => "S\n",
                    (false, false) => "n\n",
                });
            }
            VectorOp::Text {
                x,
                y,
                angle,
                face,
                size,
                color,
                glyphs,
            } => text(
                &mut s,
                out,
                *face,
                *size,
                *color,
                (*x, h - y),
                *angle,
                glyphs,
            ),
            VectorOp::Image {
                x,
                y,
                w,
                h: tall,
                id,
            } => {
                let _ = writeln!(
                    s,
                    "q {w:.3} 0 0 {tall:.3} {x:.3} {:.3} cm /I{id} Do Q",
                    h - y - tall
                );
            }
        }
    }
    s
}

/// Only links that cannot run anything are kept.
pub(crate) fn safe(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "ftp://", "tel:"]
        .iter()
        .any(|p| u.starts_with(p))
}

pub fn write(out: &Output, title: &str) -> Vec<u8> {
    write_with_metadata(out, title, &BTreeMap::new())
}

pub fn write_with_metadata(
    out: &Output,
    title: &str,
    metadata: &BTreeMap<String, String>,
) -> Vec<u8> {
    let mut w = Writer::default();
    let pages_ref = w.reserve();

    let mut fonts = Dict::new();
    for (i, f) in out.fonts.faces.iter().enumerate() {
        if f.used.is_empty() {
            continue;
        }
        let tag: String = (0..6)
            .map(|k| char::from(b'A' + ((i / 26usize.pow(k)) % 26) as u8))
            .collect();
        let base = format!("{tag}+{}", f.name);
        let program = f.embed();
        let file = if f.cff {
            let d = dict(vec![("Subtype", name("CIDFontType0C"))]);
            ("FontFile3", w.stream(d, &program, true))
        } else {
            let d = dict(vec![("Length1", int(program.len()))]);
            ("FontFile2", w.stream(d, &program, true))
        };
        let descriptor = w.add(Object::Dict(dict(vec![
            ("Type", name("FontDescriptor")),
            ("FontName", name(&base)),
            ("Flags", int(4)),
            ("FontBBox", numbers(&f.bbox())),
            ("ItalicAngle", int(0)),
            ("Ascent", Object::Real((f.ascent * 1000.0).round())),
            ("Descent", Object::Real(-(f.descent * 1000.0).round())),
            ("CapHeight", int(700)),
            ("StemV", int(80)),
            file,
        ])));
        let widths = f
            .used
            .keys()
            .flat_map(|g| [int(*g as usize), numbers(&[f.advance(*g) * 1000.0])])
            .collect();
        let system = Object::Dict(dict(vec![
            ("Registry", Object::String(PdfString::literal("Adobe"))),
            ("Ordering", Object::String(PdfString::literal("Identity"))),
            ("Supplement", int(0)),
        ]));
        let mut d = dict(vec![
            ("Type", name("Font")),
            ("BaseFont", name(&base)),
            ("CIDSystemInfo", system),
            ("FontDescriptor", descriptor),
            ("W", Object::Array(widths)),
        ]);
        let kind = if f.cff {
            "CIDFontType0"
        } else {
            "CIDFontType2"
        };
        d.insert(Name::new("Subtype"), name(kind));
        if !f.cff {
            d.insert(Name::new("CIDToGIDMap"), name("Identity"));
        }
        let child = w.add(Object::Dict(d));
        let unicode = w.stream(Dict::new(), &unicode_map(&f.used), true);
        let font = w.add(Object::Dict(dict(vec![
            ("Type", name("Font")),
            ("Subtype", name("Type0")),
            ("BaseFont", name(&base)),
            ("Encoding", name("Identity-H")),
            ("DescendantFonts", Object::Array(vec![child])),
            ("ToUnicode", unicode),
        ])));
        fonts.insert(Name::new(format!("F{i}")), font);
    }

    let mut images = Dict::new();
    for (i, p) in out.images.iter().enumerate() {
        let Graphic::Raster(p) = p else { continue };
        let space = ["DeviceGray", "", "DeviceRGB", "DeviceCMYK"][p.channels.clamp(1, 4) - 1];
        let mut d = dict(vec![
            ("Type", name("XObject")),
            ("Subtype", name("Image")),
            ("Width", int(p.width)),
            ("Height", int(p.height)),
            ("ColorSpace", name(space)),
            ("BitsPerComponent", int(8)),
        ]);
        if let Some(a) = &p.alpha {
            let mut m = d.clone();
            m.insert(Name::new("ColorSpace"), name("DeviceGray"));
            let mask = w.stream(m, a, true);
            d.insert(Name::new("SMask"), mask);
        }
        if p.inverted {
            let flip = [1, 0].repeat(4).into_iter().map(Object::Integer).collect();
            d.insert(Name::new("Decode"), Object::Array(flip));
        }
        if p.jpeg {
            d.insert(Name::new("Filter"), name("DCTDecode"));
        }
        let o = w.stream(d, &p.data, !p.jpeg);
        images.insert(Name::new(format!("I{i}")), o);
    }
    // Vector Forms share fonts and bitmaps and retain their own point coordinates.
    let mut states = Dict::new();
    for g in &out.images {
        let Graphic::Vector(v) = g else { continue };
        for op in &v.ops {
            if let VectorOp::Alpha(fill, stroke) = op {
                let key = Name::new(alpha_name(*fill, *stroke));
                if !states.contains_key(key.as_bytes()) {
                    let state = dict(vec![
                        ("Type", name("ExtGState")),
                        ("ca", Object::Real(f64::from(*fill) / 1000.0)),
                        ("CA", Object::Real(f64::from(*stroke) / 1000.0)),
                    ]);
                    states.insert(key, Object::Dict(state));
                }
            }
        }
    }
    let inner = w.add(Object::Dict(dict(vec![
        ("Font", Object::Dict(fonts.clone())),
        ("XObject", Object::Dict(images.clone())),
        ("ExtGState", Object::Dict(states)),
    ])));
    for (i, g) in out.images.iter().enumerate() {
        let Graphic::Vector(v) = g else { continue };
        let d = dict(vec![
            ("Type", name("XObject")),
            ("Subtype", name("Form")),
            ("BBox", numbers(&[0.0, 0.0, v.width, v.height])),
            ("Resources", inner.clone()),
        ]);
        let o = w.stream(d, drawing(v, out).as_bytes(), true);
        images.insert(Name::new(format!("I{i}")), o);
    }
    let resources = w.add(Object::Dict(dict(vec![
        ("Font", Object::Dict(fonts)),
        ("XObject", Object::Dict(images)),
    ])));

    let mut kids = Vec::new();
    for page in &out.pages {
        let mut s = String::new();
        let mut links = Vec::new();
        for op in &page.ops {
            let flip = |y: f64| page.height - y;
            match op {
                Op::Rect { x, y, w, h, color } => {
                    s.push_str(&paint(*color, "rg"));
                    let _ = writeln!(s, "{x:.3} {:.3} {w:.3} {h:.3} re f", flip(y + h));
                }
                Op::Line {
                    x,
                    y,
                    x2,
                    y2,
                    width,
                    color,
                } => {
                    s.push_str(&paint(*color, "RG"));
                    let _ = writeln!(
                        s,
                        "{width:.3} w 0 J {x:.3} {:.3} m {x2:.3} {:.3} l S",
                        flip(*y),
                        flip(*y2)
                    );
                }
                Op::Image { x, y, w, h, id, .. } => {
                    let bottom = flip(y + h);
                    match &out.images[*id] {
                        Graphic::Vector(v) => {
                            // Scale the authored Form directly into its destination.
                            let sx = w / v.width;
                            let sy = h / v.height;
                            let _ = writeln!(
                                s,
                                "q {sx:.12} 0 0 {sy:.12} {x:.3} {bottom:.3} cm /I{id} Do Q"
                            );
                        }
                        Graphic::Raster(_) => {
                            let _ = writeln!(
                                s,
                                "q {w:.3} 0 0 {h:.3} {x:.3} {bottom:.3} cm /I{id} Do Q"
                            );
                        }
                    }
                }
                Op::Field { .. } => {}
                Op::Link {
                    x,
                    y,
                    w: wide,
                    h,
                    url,
                } => {
                    if safe(url) {
                        let action = dict(vec![
                            ("S", name("URI")),
                            ("URI", Object::String(PdfString::literal(url.as_bytes()))),
                        ]);
                        links.push(w.add(Object::Dict(dict(vec![
                            ("Type", name("Annot")),
                            ("Subtype", name("Link")),
                            ("Rect", numbers(&[*x, flip(y + h), x + wide, flip(*y)])),
                            ("Border", numbers(&[0.0, 0.0, 0.0])),
                            ("A", Object::Dict(action)),
                        ]))));
                    }
                }
                Op::Text {
                    x,
                    y,
                    face,
                    size,
                    color,
                    glyphs,
                } => text(
                    &mut s,
                    out,
                    *face,
                    *size,
                    *color,
                    (*x, flip(*y)),
                    0.0,
                    glyphs,
                ),
            }
        }
        let content = w.stream(Dict::new(), s.as_bytes(), true);
        let mut d = dict(vec![
            ("Type", name("Page")),
            ("Parent", reference(pages_ref)),
            ("MediaBox", numbers(&[0.0, 0.0, page.width, page.height])),
            ("Resources", resources.clone()),
            ("Contents", content),
        ]);
        if !links.is_empty() {
            d.insert(Name::new("Annots"), Object::Array(links));
        }
        kids.push(w.add(Object::Dict(d)));
    }
    let count = int(kids.len());
    w.objects[pages_ref - 1] = Object::Dict(dict(vec![
        ("Type", name("Pages")),
        ("Count", count),
        ("Kids", Object::Array(kids)),
    ]));
    let root = w.add(Object::Dict(dict(vec![
        ("Type", name("Catalog")),
        ("Pages", reference(pages_ref)),
    ])));
    let mut info = dict(vec![(
        "Producer",
        Object::String(PdfString::literal("Atelier")),
    )]);
    if !title.is_empty() {
        info.insert(
            Name::new("Title"),
            Object::String(PdfString::from_text(title)),
        );
    }
    for (key, value) in metadata {
        info.insert(
            Name::new(key.as_str()),
            Object::String(PdfString::from_text(value)),
        );
    }
    let info = w.add(Object::Dict(info));
    w.finish(root, info)
}
