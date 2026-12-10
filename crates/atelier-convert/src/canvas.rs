//! Vector drawings given as a list of operations, for charts, labels and forms.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;

use crate::metafile::{Drawing, Seg, Shape, Text};
use crate::model::Rgb;

const MAX_OPERATIONS: usize = 100_000;
const MAX_POINTS: usize = 400_000;
const MAX_CHARS: usize = 200_000;
const MAX_IMAGES: usize = 256;
const LIMIT: f64 = 20_000.0;

/// One drawing operation, in points from the canvas's top left, y down.
#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CanvasOp {
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        #[serde(flatten)]
        paint: Paint,
    },
    Rectangle {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(default)]
        radius: f64,
        #[serde(flatten)]
        paint: Paint,
    },
    Polygon {
        /// x/y pairs.
        points: Vec<f64>,
        #[serde(default)]
        closed: bool,
        #[serde(flatten)]
        paint: Paint,
    },
    Ellipse {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(flatten)]
        paint: Paint,
    },
    Pie {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        /// Degrees clockwise from three o'clock.
        start_angle: f64,
        sweep_angle: f64,
        #[serde(flatten)]
        paint: Paint,
    },
    Text {
        x: f64,
        y: f64,
        text: String,
        font: Option<String>,
        size: f64,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        italic: bool,
        #[serde(default)]
        color: u32,
        /// Degrees counterclockwise.
        #[serde(default)]
        angle: f64,
        /// 0 = start at x, 1 = centre on x, 2 = end at x.
        #[serde(default)]
        align: u8,
        /// 0 = y is the top of the text, 1 = the baseline, 2 = the bottom.
        #[serde(default)]
        baseline: u8,
        #[serde(default)]
        box_width: Option<f64>,
        #[serde(default)]
        box_height: Option<f64>,
        #[serde(default)]
        fit: u8,
    },
    Image {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        data: String,
    },
    /// Remembers the transform, clip, dash and opacity until the matching restore.
    Save,
    Restore,
    /// Multiplies the current transform by [a b c d e f]: x' = a x + c y + e, y' = b x + d y + f.
    Transform {
        matrix: Vec<f64>,
    },
    /// Limits later drawing to a rectangle with optional rounded corners, until restored.
    Clip {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(default)]
        radius: f64,
    },
    /// Dash and gap lengths for later strokes; empty for solid lines.
    Dash {
        pattern: Vec<f64>,
    },
    /// Fill and stroke opacity from 0 to 1 for later drawing.
    Opacity {
        fill: f64,
        stroke: f64,
    },
}

fn rectangle(x: f64, y: f64, width: f64, height: f64, radius: f64) -> Vec<Seg> {
    let r = radius.clamp(0.0, width.min(height) / 2.0);
    let mut segs = Vec::new();
    if r == 0.0 {
        segs.extend([
            Seg::Move((x, y)),
            Seg::Line((x + width, y)),
            Seg::Line((x + width, y + height)),
            Seg::Line((x, y + height)),
        ]);
    } else {
        let (l, t, rt, b) = (x + r, y + r, x + width - r, y + height - r);
        arc(&mut segs, (rt, t), (r, r), 270.0, 90.0, false);
        arc(&mut segs, (rt, b), (r, r), 0.0, 90.0, true);
        arc(&mut segs, (l, b), (r, r), 90.0, 90.0, true);
        arc(&mut segs, (l, t), (r, r), 180.0, 90.0, true);
    }
    segs.push(Seg::Close);
    segs
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paint {
    fill: Option<u32>,
    stroke: Option<u32>,
    #[serde(default)]
    stroke_width: f64,
    #[serde(default)]
    even_odd: bool,
}

fn rgb(value: u32) -> Result<Rgb, String> {
    if value > 0xFF_FFFF {
        return Err("use colours as 0xRRGGBB".into());
    }
    Ok([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

fn finite(values: &[f64]) -> bool {
    values.iter().all(|v| v.is_finite() && v.abs() <= LIMIT)
}

/// Bézier segments for an elliptical arc; angles in degrees, clockwise on a y-down page.
fn arc(segs: &mut Vec<Seg>, c: (f64, f64), r: (f64, f64), start: f64, sweep: f64, join: bool) {
    let parts = (sweep.abs() / 90.0).ceil().max(1.0) as usize;
    let step = sweep.to_radians() / parts as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut a = start.to_radians();
    let at = |a: f64| (c.0 + r.0 * a.cos(), c.1 + r.1 * a.sin());
    let first = at(a);
    segs.push(if join {
        Seg::Line(first)
    } else {
        Seg::Move(first)
    });
    for _ in 0..parts {
        let b = a + step;
        let (p0, p3) = (at(a), at(b));
        let c1 = (p0.0 - k * r.0 * a.sin(), p0.1 + k * r.1 * a.cos());
        let c2 = (p3.0 + k * r.0 * b.sin(), p3.1 - k * r.1 * b.cos());
        segs.push(Seg::Curve(c1, c2, p3));
        a = b;
    }
}

fn path(segs: Vec<Seg>, paint: &Paint) -> Result<Shape, String> {
    if paint.fill.is_none() && paint.stroke.is_none() {
        return Err("give a fill, a stroke or both".into());
    }
    let stroke = match paint.stroke {
        Some(c) if paint.stroke_width > 0.0 && paint.stroke_width <= 144.0 => {
            Some((rgb(c)?, paint.stroke_width))
        }
        Some(_) => return Err("a stroke needs a width above 0 and at most 144 points".into()),
        None => None,
    };
    Ok(Shape::Path {
        segs,
        fill: paint.fill.map(rgb).transpose()?,
        even_odd: paint.even_odd,
        stroke,
    })
}

/// Builds a drawing of the given size from operations, checking every value.
pub fn build(width: f64, height: f64, ops: Vec<CanvasOp>, font: &str) -> Result<Drawing, String> {
    if !(width > 0.0 && width <= 1584.0 && height > 0.0 && height <= 1584.0) {
        return Err("a canvas must be 0 to 1584 points wide and tall".into());
    }
    if ops.len() > MAX_OPERATIONS {
        return Err(format!("use at most {MAX_OPERATIONS} canvas operations"));
    }
    let (mut points, mut chars, mut images, mut depth) = (0usize, 0usize, 0usize, 0usize);
    let mut shapes = Vec::with_capacity(ops.len());
    for (i, op) in ops.into_iter().enumerate() {
        let shape = (|| -> Result<Shape, String> {
            Ok(match op {
                CanvasOp::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    paint,
                } => {
                    if !finite(&[x1, y1, x2, y2]) || paint.fill.is_some() {
                        return Err("a line needs finite ends and no fill".into());
                    }
                    path(vec![Seg::Move((x1, y1)), Seg::Line((x2, y2))], &paint)?
                }
                CanvasOp::Rectangle {
                    x,
                    y,
                    width,
                    height,
                    radius,
                    paint,
                } => {
                    if !finite(&[x, y, width, height, radius]) || width < 0.0 || height < 0.0 {
                        return Err("invalid rectangle".into());
                    }
                    path(rectangle(x, y, width, height, radius), &paint)?
                }
                CanvasOp::Polygon {
                    points: p,
                    closed,
                    paint,
                } => {
                    points += p.len() / 2;
                    if p.len() < 4 || p.len() % 2 != 0 || !finite(&p) || points > MAX_POINTS {
                        return Err("a polygon needs at least two finite x/y pairs".into());
                    }
                    let mut segs: Vec<Seg> = p.chunks(2).map(|q| Seg::Line((q[0], q[1]))).collect();
                    segs[0] = Seg::Move((p[0], p[1]));
                    if closed || paint.fill.is_some() {
                        segs.push(Seg::Close);
                    }
                    path(segs, &paint)?
                }
                CanvasOp::Ellipse {
                    x,
                    y,
                    width,
                    height,
                    paint,
                } => {
                    if !finite(&[x, y, width, height]) || width <= 0.0 || height <= 0.0 {
                        return Err("invalid ellipse".into());
                    }
                    let mut segs = Vec::new();
                    let (rx, ry) = (width / 2.0, height / 2.0);
                    arc(&mut segs, (x + rx, y + ry), (rx, ry), 0.0, 360.0, false);
                    segs.push(Seg::Close);
                    path(segs, &paint)?
                }
                CanvasOp::Pie {
                    x,
                    y,
                    width,
                    height,
                    start_angle,
                    sweep_angle,
                    paint,
                } => {
                    if !finite(&[x, y, width, height, start_angle, sweep_angle])
                        || width <= 0.0
                        || height <= 0.0
                        || sweep_angle.abs() > 360.0
                    {
                        return Err("invalid pie slice".into());
                    }
                    let (rx, ry) = (width / 2.0, height / 2.0);
                    let c = (x + rx, y + ry);
                    let mut segs = vec![Seg::Move(c)];
                    arc(&mut segs, c, (rx, ry), start_angle, sweep_angle, true);
                    segs.push(Seg::Close);
                    path(segs, &paint)?
                }
                CanvasOp::Text {
                    x,
                    y,
                    text,
                    font: family,
                    size,
                    bold,
                    italic,
                    color,
                    angle,
                    align,
                    baseline,
                    box_width,
                    box_height,
                    fit,
                } => {
                    chars += text.chars().count();
                    if !finite(&[x, y, angle])
                        || !(1.0..=400.0).contains(&size)
                        || align > 2
                        || baseline > 2
                        || fit > 2
                        || (fit != 0
                            && (box_width.is_none_or(|v| v <= 0.0 || !v.is_finite())
                                || box_height.is_none_or(|v| v <= 0.0 || !v.is_finite())))
                        || chars > MAX_CHARS
                        || text.chars().any(char::is_control)
                        || family.as_ref().is_some_and(|f| f.trim().is_empty())
                    {
                        return Err("invalid canvas text".into());
                    }
                    Shape::Text(Text {
                        at: (x, y),
                        text: text.chars().collect(),
                        advances: None,
                        size,
                        cell: false,
                        angle,
                        family: family.unwrap_or_else(|| font.to_owned()),
                        bold,
                        italic,
                        underline: false,
                        strike: false,
                        color: rgb(color)?,
                        across: align,
                        // The drawing code reads 0 as top, 1 as baseline, 2 as bottom.
                        down: baseline,
                        fit: if fit == 0 {
                            None
                        } else {
                            Some((box_width.unwrap_or(0.0), box_height.unwrap_or(0.0), fit))
                        },
                    })
                }
                CanvasOp::Image {
                    x,
                    y,
                    width,
                    height,
                    data,
                } => {
                    images += 1;
                    let data = STANDARD
                        .decode(data)
                        .map_err(|_| "canvas image data is not base64".to_string())?;
                    if !finite(&[x, y, width, height])
                        || width <= 0.0
                        || height <= 0.0
                        || images > MAX_IMAGES
                        || crate::image::read(&data).is_none()
                    {
                        return Err("invalid canvas image; use PNG or JPEG".into());
                    }
                    Shape::Bitmap {
                        at: (x, y),
                        size: (width, height),
                        data,
                    }
                }
                CanvasOp::Save => {
                    depth += 1;
                    if depth > 64 {
                        return Err("save nests more than 64 deep".into());
                    }
                    Shape::Save
                }
                CanvasOp::Restore => {
                    depth = depth
                        .checked_sub(1)
                        .ok_or_else(|| "restore without a matching save".to_string())?;
                    Shape::Restore
                }
                CanvasOp::Transform { matrix } => {
                    let m: [f64; 6] = matrix
                        .try_into()
                        .map_err(|_| "a transform needs six numbers".to_string())?;
                    let det = m[0] * m[3] - m[1] * m[2];
                    if !finite(&m) || det.abs() < 1e-9 {
                        return Err("a transform needs finite numbers and must not flatten".into());
                    }
                    Shape::Transform(m)
                }
                CanvasOp::Clip {
                    x,
                    y,
                    width,
                    height,
                    radius,
                } => {
                    if !finite(&[x, y, width, height, radius]) || width < 0.0 || height < 0.0 {
                        return Err("invalid clip rectangle".into());
                    }
                    Shape::Clip {
                        segs: rectangle(x, y, width, height, radius),
                        even_odd: false,
                    }
                }
                CanvasOp::Dash { pattern } => {
                    if pattern.len() > 16
                        || pattern
                            .iter()
                            .any(|v| !(v.is_finite() && *v >= 0.0 && *v <= 1000.0))
                        || (!pattern.is_empty() && pattern.iter().all(|v| *v == 0.0))
                    {
                        return Err(
                            "a dash needs up to 16 lengths of 0 to 1000 points, not all 0".into(),
                        );
                    }
                    Shape::Dash(pattern)
                }
                CanvasOp::Opacity { fill, stroke } => {
                    if !((0.0..=1.0).contains(&fill) && (0.0..=1.0).contains(&stroke)) {
                        return Err("opacity runs from 0 to 1".into());
                    }
                    Shape::Alpha(
                        (fill * 1000.0).round() as u16,
                        (stroke * 1000.0).round() as u16,
                    )
                }
            })
        })()
        .map_err(|e| format!("canvas operation {}: {e}", i + 1))?;
        shapes.push(shape);
    }
    shapes.extend((0..depth).map(|_| Shape::Restore));
    Ok(Drawing {
        width,
        height,
        shapes,
        incomplete: false,
    })
}
