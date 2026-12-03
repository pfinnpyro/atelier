//! Charts in Word files (DrawingML), drawn from the values saved with them.
//!
//! The chart is drawn as an EMF picture, which the metafile reader then
//! sets like any other: one way of drawing, for both.

use crate::model::Rgb;
use crate::xml::Node;

/// Series drawn at most, and points in each.
const MAX_SERIES: usize = 255;
const MAX_POINTS: usize = 4_000;

/// Office's theme colours for series that do not give one.
const PALETTE: [Rgb; 6] = [
    [0x44, 0x72, 0xc4],
    [0xed, 0x7d, 0x31],
    [0xa5, 0xa5, 0xa5],
    [0xff, 0xc0, 0x00],
    [0x5b, 0x9b, 0xd5],
    [0x70, 0xad, 0x47],
];

const TEXT: Rgb = [0x40, 0x40, 0x40];
const GRID: Rgb = [0xd9, 0xd9, 0xd9];

/// What was drawn, and what was not drawn as Word would.
pub struct Drawn {
    pub emf: Vec<u8>,
    pub notes: Vec<&'static str>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Horizontal bars or upright columns.
    Bar {
        across: bool,
    },
    Line,
    Area,
    Scatter,
    Pie {
        hole: f64,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Stack {
    No,
    Yes,
    Percent,
}

struct Series {
    name: String,
    fill: Option<Rgb>,
    line: Option<Rgb>,
    values: Vec<Option<f64>>,
    xs: Vec<Option<f64>>,
    /// Colours of single points (pie slices).
    points: Vec<(usize, Rgb)>,
    marker: bool,
}

struct Group {
    kind: Kind,
    stack: Stack,
    gap: f64,
    series: Vec<Series>,
    vary: bool,
    labels: bool,
}

fn palette(i: usize) -> Rgb {
    let base = PALETTE[i % 6];
    // Past six, Office darkens the colours in turn.
    let round = i / 6;
    if round == 0 {
        return base;
    }
    let k = 1.0 - 0.25 * (round.min(3) as f64);
    base.map(|c| (f64::from(c) * k) as u8)
}

fn hex(s: &str) -> Option<Rgb> {
    let v = u32::from_str_radix(s.get(..6)?, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// A colour element (srgbClr, schemeClr, sysClr, prstClr).
fn color(n: &Node) -> Option<Rgb> {
    let c = n.els().next()?;
    let mut rgb = match c.name.as_str() {
        "srgbClr" => hex(c.attr("val")?)?,
        "sysClr" => hex(c.attr("lastClr").unwrap_or("000000"))?,
        "schemeClr" => match c.attr("val")? {
            "accent1" => PALETTE[0],
            "accent2" => PALETTE[1],
            "accent3" => PALETTE[2],
            "accent4" => PALETTE[3],
            "accent5" => PALETTE[4],
            "accent6" => PALETTE[5],
            "bg1" | "lt1" => [255; 3],
            "tx2" | "dk2" => [0x44, 0x54, 0x6a],
            "bg2" | "lt2" => [0xe7, 0xe6, 0xe6],
            _ => [0; 3],
        },
        "prstClr" => match c.attr("val")? {
            "white" => [255; 3],
            "red" => [255, 0, 0],
            "green" => [0, 128, 0],
            "blue" => [0, 0, 255],
            "yellow" => [255, 255, 0],
            "gray" | "grey" => [128; 3],
            _ => [0; 3],
        },
        _ => return None,
    };
    // Lighter and darker, as theme colours are given.
    for m in c.els() {
        let v = m
            .attr("val")
            .and_then(|v| v.parse::<f64>().ok())
            .map(|v| v / 100_000.0);
        let Some(v) = v.filter(|v| v.is_finite()) else {
            continue;
        };
        match m.name.as_str() {
            "lumMod" => rgb = rgb.map(|x| (f64::from(x) * v).clamp(0.0, 255.0) as u8),
            "lumOff" => rgb = rgb.map(|x| (f64::from(x) + 255.0 * v).clamp(0.0, 255.0) as u8),
            "tint" => {
                rgb = rgb.map(|x| (255.0 - (255.0 - f64::from(x)) * v).clamp(0.0, 255.0) as u8)
            }
            "shade" => rgb = rgb.map(|x| (f64::from(x) * v).clamp(0.0, 255.0) as u8),
            _ => {}
        }
    }
    Some(rgb)
}

/// A shape's fill and line colours: `Some(None)` when it says none.
fn paints(sp: Option<&Node>) -> (Option<Option<Rgb>>, Option<Option<Rgb>>) {
    let Some(sp) = sp else { return (None, None) };
    let fill = if sp.child("noFill").is_some() {
        Some(None)
    } else {
        sp.child("solidFill").map(color)
    };
    let line = sp.child("ln").and_then(|ln| {
        if ln.child("noFill").is_some() {
            Some(None)
        } else {
            ln.child("solidFill").map(color)
        }
    });
    (fill, line)
}

/// Cached values: numbers, or the text of categories.
fn cache(n: Option<&Node>) -> (Vec<Option<f64>>, Vec<String>) {
    let Some(n) = n else {
        return (Vec::new(), Vec::new());
    };
    let Some(c) = ["numCache", "strCache", "numLit", "strLit"]
        .iter()
        .find_map(|k| n.find(k))
    else {
        return (Vec::new(), Vec::new());
    };
    let count = c
        .val("ptCount")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0)
        .min(MAX_POINTS);
    let mut nums = vec![None; count];
    let mut text = vec![String::new(); count];
    for p in c.els().filter(|p| p.name == "pt") {
        let Some(i) = p.attr("idx").and_then(|v| v.parse::<usize>().ok()) else {
            continue;
        };
        if i >= MAX_POINTS {
            continue;
        }
        if i >= nums.len() {
            nums.resize(i + 1, None);
            text.resize(i + 1, String::new());
        }
        let v = p.child("v").map(Node::text).unwrap_or_default();
        nums[i] = v.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        text[i] = v;
    }
    (nums, text)
}

fn on(n: &Node, child: &str, default: bool) -> bool {
    match n.child(child) {
        Some(c) => !matches!(c.attr("val"), Some("0" | "false")),
        None => default,
    }
}

fn group(g: &Node, notes: &mut Vec<&'static str>, cats: &mut Vec<String>) -> Option<Group> {
    let flat = |n: &mut Vec<&'static str>| {
        if !n.contains(&"3-D charts are drawn flat.") {
            n.push("3-D charts are drawn flat.");
        }
    };
    let kind = match g.name.as_str() {
        "barChart" | "bar3DChart" => {
            if g.name == "bar3DChart" {
                flat(notes);
            }
            Kind::Bar {
                across: g.val("barDir") == Some("bar"),
            }
        }
        "lineChart" | "line3DChart" | "stockChart" | "radarChart" => {
            if g.name != "lineChart" {
                flat(notes);
            }
            Kind::Line
        }
        "areaChart" | "area3DChart" => Kind::Area,
        "scatterChart" | "bubbleChart" => Kind::Scatter,
        "pieChart" | "pie3DChart" | "ofPieChart" => Kind::Pie { hole: 0.0 },
        "doughnutChart" => Kind::Pie {
            hole: g
                .val("holeSize")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(50.0)
                .clamp(10.0, 90.0)
                / 100.0,
        },
        _ => return None,
    };
    if matches!(g.name.as_str(), "pie3DChart" | "area3DChart") {
        flat(notes);
    }
    let stack = match g.val("grouping") {
        Some("stacked") => Stack::Yes,
        Some("percentStacked") => Stack::Percent,
        _ => Stack::No,
    };
    let gap = g
        .val("gapWidth")
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(150.0)
        .clamp(0.0, 500.0);
    let markers = matches!(kind, Kind::Line | Kind::Scatter)
        && g.child("marker").is_none_or(|m| m.attr("val") != Some("0"))
        && g.val("scatterStyle") != Some("line")
        && g.val("scatterStyle") != Some("smooth");
    let mut series = Vec::new();
    for s in g.els().filter(|s| s.name == "ser").take(MAX_SERIES) {
        let (fill, line) = paints(s.child("spPr"));
        let (values, _) = cache(s.child("val").or_else(|| s.child("yVal")));
        let (xs, _) = cache(s.child("xVal"));
        let (_, names) = cache(s.child("cat").or_else(|| s.child("xVal")));
        if cats.is_empty() && names.iter().any(|n| !n.is_empty()) {
            *cats = names;
        }
        let name = s
            .child("tx")
            .map(|t| {
                let (_, n) = cache(Some(t));
                n.first().cloned().unwrap_or_else(|| t.text())
            })
            .unwrap_or_default();
        let points = s
            .els()
            .filter(|p| p.name == "dPt")
            .filter_map(|p| {
                let i = p.val("idx")?.parse::<usize>().ok()?;
                let (fill, _) = paints(p.child("spPr"));
                Some((i, fill??))
            })
            .collect();
        let marker = markers
            && s.child("marker")
                .is_none_or(|m| m.val("symbol") != Some("none"));
        series.push(Series {
            name: name.trim().to_owned(),
            fill: fill.flatten(),
            line: line.flatten(),
            values,
            xs,
            points,
            marker,
        });
    }
    if series.is_empty() {
        return None;
    }
    let vary = on(g, "varyColors", matches!(kind, Kind::Pie { .. })) && series.len() == 1;
    let labels = g.child("dLbls").is_some_and(|d| on(d, "showVal", false))
        || g.els()
            .filter(|s| s.name == "ser")
            .any(|s| s.child("dLbls").is_some_and(|d| on(d, "showVal", false)));
    Some(Group {
        kind,
        stack,
        gap,
        series,
        vary,
        labels,
    })
}

/// A number as the chart's format asks, or as Excel's General shows it.
fn number(v: f64, code: &str) -> String {
    let code = code.split(';').next().unwrap_or("");
    let percent = code.contains('%');
    let v = if percent { v * 100.0 } else { v };
    let decimals = code
        .split_once('.')
        .map(|(_, d)| d.chars().take_while(|c| matches!(c, '0' | '#')).count());
    let mut s = match decimals {
        Some(d) => format!("{v:.d$}"),
        None if code.is_empty() || code.eq_ignore_ascii_case("general") => {
            let r = (v * 1e9).round() / 1e9;
            let s = format!("{r}");
            if s.contains('e') {
                format!("{v:.3e}")
            } else {
                s
            }
        }
        None => format!("{v:.0}"),
    };
    if code.contains("#,##") {
        let (int, frac) = s
            .split_once('.')
            .map_or((s.as_str(), None), |(a, b)| (a, Some(b)));
        let (sign, digits) = int.strip_prefix('-').map_or(("", int), |d| ("-", d));
        let mut grouped = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(c);
        }
        s = format!(
            "{sign}{grouped}{}",
            frac.map(|f| format!(".{f}")).unwrap_or_default()
        );
    }
    if s == "-0" {
        s = "0".into();
    }
    if percent {
        s.push('%');
    }
    s
}

/// Ticks for a value axis: from, to and step, Excel's way.
fn ticks(lo: f64, hi: f64, fixed: (Option<f64>, Option<f64>, Option<f64>)) -> (f64, f64, f64) {
    let (mut lo, mut hi) = (lo.min(0.0), hi.max(0.0));
    if let Some(v) = fixed.0 {
        lo = v;
    }
    if let Some(v) = fixed.1 {
        hi = v;
    }
    if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
        hi = lo + 1.0;
    }
    let step = fixed
        .2
        .filter(|s| *s > 0.0 && (hi - lo) / s <= 1000.0)
        .unwrap_or_else(|| {
            let raw = (hi - lo) / 6.0;
            let mag = 10f64.powf(raw.log10().floor());
            [1.0, 2.0, 2.5, 5.0, 10.0]
                .into_iter()
                .map(|k| k * mag)
                .find(|s| *s >= raw)
                .unwrap_or(10.0 * mag)
        });
    // Room above the highest value, as Excel leaves.
    if fixed.1.is_none() {
        hi = ((hi + (hi - lo) * 0.05) / step).ceil() * step;
    }
    if fixed.0.is_none() && lo < 0.0 {
        lo = ((lo - (hi - lo) * 0.05) / step).floor() * step;
    }
    // Values past what can be measured: a plain axis instead.
    let span = hi - lo;
    if !(span.is_finite() && span > 0.0 && step.is_finite() && step > 0.0 && span / step <= 1000.0)
    {
        return (0.0, 1.0, 0.2);
    }
    (lo, hi, step)
}

/// Writes EMF records, in twentieths of a point.
struct Emf {
    recs: Vec<u8>,
    count: u32,
    w: f64,
    h: f64,
}

fn tw(v: f64) -> i32 {
    (v * 20.0).round().clamp(-2e9, 2e9) as i32
}

impl Emf {
    fn rec(&mut self, kind: u32, body: &[u8]) {
        self.recs.extend(kind.to_le_bytes());
        self.recs.extend(((body.len() + 8) as u32).to_le_bytes());
        self.recs.extend(body);
        self.count += 1;
    }

    fn ints(&mut self, kind: u32, v: &[i32]) {
        let body: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.rec(kind, &body);
    }

    /// Puts an object in place `slot`, letting the one before go.
    fn object(&mut self, slot: u32, stock: u32, kind: u32, body: &[u8]) {
        self.ints(37, &[stock as i32]);
        self.ints(40, &[slot as i32]);
        let mut b = slot.to_le_bytes().to_vec();
        b.extend(body);
        self.rec(kind, &b);
        self.ints(37, &[slot as i32]);
    }

    fn brush(&mut self, fill: Option<Rgb>) {
        let mut b = Vec::new();
        b.extend(u32::from(fill.is_none()).to_le_bytes());
        let c = fill.unwrap_or([0; 3]);
        b.extend([c[0], c[1], c[2], 0]);
        b.extend(0u32.to_le_bytes());
        self.object(1, 0x8000_0000, 39, &b);
    }

    fn pen(&mut self, stroke: Option<(Rgb, f64)>) {
        let mut b = Vec::new();
        let (c, w) = stroke.unwrap_or(([0; 3], 0.0));
        b.extend(if stroke.is_some() { 0u32 } else { 5 }.to_le_bytes());
        b.extend(tw(w).to_le_bytes());
        b.extend(0i32.to_le_bytes());
        b.extend([c[0], c[1], c[2], 0]);
        self.object(2, 0x8000_0007, 38, &b);
    }

    fn poly(&mut self, kind: u32, pts: &[(f64, f64)]) {
        let mut v = vec![0, 0, 0, 0, pts.len() as i32];
        for p in pts {
            v.push(tw(p.0));
            v.push(tw(p.1));
        }
        self.ints(kind, &v);
    }

    fn polygon(&mut self, pts: &[(f64, f64)], fill: Option<Rgb>, stroke: Option<(Rgb, f64)>) {
        if fill.is_none() && stroke.is_none() {
            return;
        }
        self.brush(fill);
        self.pen(stroke);
        self.poly(3, pts);
    }

    fn rect(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        fill: Option<Rgb>,
        stroke: Option<(Rgb, f64)>,
    ) {
        let (x, w) = if w < 0.0 { (x + w, -w) } else { (x, w) };
        let (y, h) = if h < 0.0 { (y + h, -h) } else { (y, h) };
        self.polygon(
            &[(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
            fill,
            stroke,
        );
    }

    fn line(&mut self, pts: &[(f64, f64)], color: Rgb, width: f64) {
        if pts.len() < 2 {
            return;
        }
        self.pen(Some((color, width)));
        self.poly(4, pts);
    }

    /// Text set from (x, y): `across` 0 left, 1 centre, 2 right; the point
    /// is the middle of the line's height.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        x: f64,
        y: f64,
        s: &str,
        size: f64,
        bold: bool,
        color: Rgb,
        across: u8,
        font: &str,
    ) {
        if s.is_empty() {
            return;
        }
        let mut f = Vec::new();
        f.extend((-tw(size)).to_le_bytes());
        f.extend([0u8; 12]);
        f.extend(if bold { 700i32 } else { 400 }.to_le_bytes());
        f.extend([0u8; 8]);
        let mut name: Vec<u16> = font.encode_utf16().take(31).collect();
        name.resize(32, 0);
        f.extend(name.iter().flat_map(|u| u.to_le_bytes()));
        // The rest of the extended font record.
        f.extend([0u8; 320 - 64 + 8]);
        self.object(3, 0x8000_000d, 82, &f);
        let align = match across {
            1 => 6,
            2 => 2,
            _ => 0,
        } | 24;
        self.ints(22, &[align]);
        let mut c = Vec::new();
        c.extend([color[0], color[1], color[2], 0]);
        self.rec(24, &c);
        let units: Vec<u16> = s.encode_utf16().take(2000).collect();
        let mut b = vec![0u8; 28];
        b.extend(tw(x).to_le_bytes());
        // The baseline, a third of the size below the middle.
        b.extend(tw(y + size * 0.35).to_le_bytes());
        b.extend((units.len() as u32).to_le_bytes());
        b.extend(76u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend([0u8; 16]);
        b.extend(0u32.to_le_bytes());
        b.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        while b.len() % 4 != 0 {
            b.push(0);
        }
        self.rec(84, &b);
    }

    fn finish(mut self) -> Vec<u8> {
        self.rec(14, &[0; 12]);
        let mut h = Vec::with_capacity(108);
        let (w, ht) = (tw(self.w), tw(self.h));
        let mm = |v: f64| (v * 2540.0 / 72.0).round() as i32;
        for v in [1, 108, 0, 0, w - 1, ht - 1, 0, 0, mm(self.w), mm(self.h)] {
            h.extend((v as u32).to_le_bytes());
        }
        h.extend(b" EMF");
        h.extend(0x10000u32.to_le_bytes());
        h.extend(((108 + self.recs.len()) as u32).to_le_bytes());
        h.extend((self.count + 1).to_le_bytes());
        h.extend(4u16.to_le_bytes());
        h.extend(0u16.to_le_bytes());
        h.extend([0u8; 12]);
        for v in [14_400, 14_400, 254, 254, 0, 0, 0, 254_000, 254_000] {
            h.extend((v as u32).to_le_bytes());
        }
        h.extend(self.recs);
        h
    }
}

/// Text's width, roughly: what the layout of the chart goes by.
fn wide(s: &str, size: f64) -> f64 {
    s.chars().count() as f64 * size * 0.52
}

/// The chart part's root: drawn at `width` by `height` points.
pub fn draw(space: &Node, width: f64, height: f64) -> Result<Drawn, &'static str> {
    let width = if width > 1.0 {
        width.min(2000.0)
    } else {
        360.0
    };
    let height = if height > 1.0 {
        height.min(2000.0)
    } else {
        216.0
    };
    let chart = space
        .child("chart")
        .ok_or("A chart could not be read and was left out.")?;
    let plot = chart
        .child("plotArea")
        .ok_or("A chart could not be read and was left out.")?;
    let mut notes = Vec::new();
    let mut cats = Vec::new();
    let groups: Vec<Group> = plot
        .els()
        .filter_map(|g| group(g, &mut notes, &mut cats))
        .collect();
    if groups.is_empty() {
        return Err("A chart of a kind not drawn here was left out.");
    }
    if plot.els().filter(|e| e.name.ends_with("Chart")).count() > groups.len() {
        notes.push("Part of a chart, of a kind not drawn here, was left out.");
    }

    let size = space
        .child("txPr")
        .and_then(|t| t.find("defRPr"))
        .and_then(|r| r.attr("sz"))
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(10.0, |v| (v / 100.0).clamp(4.0, 40.0));
    let font = space
        .child("txPr")
        .and_then(|t| t.find("latin"))
        .and_then(|l| l.attr("typeface"))
        .filter(|f| !f.starts_with('+'))
        .unwrap_or("Calibri")
        .to_owned();

    let mut e = Emf {
        recs: Vec::new(),
        count: 0,
        w: width,
        h: height,
    };
    e.ints(17, &[1]);
    e.ints(18, &[1]);
    e.ints(19, &[2]);
    let (back, edge) = paints(space.child("spPr"));
    e.rect(
        0.0,
        0.0,
        width,
        height,
        back.unwrap_or(Some([255; 3])),
        edge.flatten().map(|c| (c, 0.75)),
    );

    let pad = 9.0;
    let mut top = pad;
    let (mut left, mut right, mut bottom) = (pad, width - pad, height - pad);

    // The title.
    let auto_off = chart.val("autoTitleDeleted") == Some("1");
    if let Some(t) = chart.child("title").filter(|_| !auto_off) {
        let text = t
            .child("tx")
            .map(|x| {
                x.find("rich").map_or_else(
                    || cache(Some(x)).1.join(""),
                    |r| {
                        r.els()
                            .filter(|p| p.name == "p")
                            .map(|p| p.text())
                            .collect::<Vec<_>>()
                            .join(" ")
                    },
                )
            })
            .unwrap_or_else(|| {
                let all: Vec<&Series> = groups.iter().flat_map(|g| &g.series).collect();
                if all.len() == 1 {
                    all[0].name.clone()
                } else {
                    "Chart Title".into()
                }
            });
        let ts = size * 1.4;
        e.text(
            width / 2.0,
            top + ts * 0.6,
            text.trim(),
            ts,
            false,
            TEXT,
            1,
            &font,
        );
        top += ts * 1.6;
    }

    // The legend: series, or a pie's slices.
    let first = &groups[0];
    let entries: Vec<(String, Rgb)> = if first.vary {
        let s = &first.series[0];
        (0..s.values.len().max(cats.len()))
            .map(|i| {
                let c = s
                    .points
                    .iter()
                    .find(|p| p.0 == i)
                    .map_or(palette(i), |p| p.1);
                (
                    cats.get(i).cloned().unwrap_or_else(|| format!("{}", i + 1)),
                    c,
                )
            })
            .collect()
    } else {
        let mut i = 0;
        let mut out = Vec::new();
        for g in &groups {
            for s in &g.series {
                let c = if matches!(g.kind, Kind::Line | Kind::Scatter) {
                    s.line.or(s.fill).unwrap_or(palette(i))
                } else {
                    s.fill.unwrap_or(palette(i))
                };
                out.push((s.name.clone(), c));
                i += 1;
            }
        }
        out
    };
    if let Some(l) = chart.child("legend") {
        let pos = l.val("legendPos").unwrap_or("r");
        let sw = size * 0.7;
        let row = size * 1.5;
        let entries: Vec<_> = entries.iter().take(60).collect();
        if matches!(pos, "b" | "t") {
            let widths: Vec<f64> = entries
                .iter()
                .map(|(n, _)| sw + 4.0 + wide(n, size) + 10.0)
                .collect();
            let total: f64 = widths.iter().sum();
            let y = if pos == "b" {
                bottom -= row;
                bottom + row / 2.0
            } else {
                top += row;
                top - row / 2.0
            };
            let mut x = (width - total).max(0.0) / 2.0;
            for ((name, c), w) in entries.iter().zip(&widths) {
                e.rect(x, y - sw / 2.0, sw, sw, Some(*c), None);
                e.text(x + sw + 4.0, y, name, size, false, TEXT, 0, &font);
                x += w;
            }
        } else {
            let most = entries
                .iter()
                .map(|(n, _)| wide(n, size))
                .fold(0.0, f64::max);
            let w = (sw + 6.0 + most).min(width / 3.0);
            let x = if pos == "l" {
                left += w + 8.0;
                pad
            } else {
                right -= w + 8.0;
                right + 8.0
            };
            let mut y = (top + bottom) / 2.0 - row * entries.len() as f64 / 2.0 + row / 2.0;
            for (name, c) in &entries {
                e.rect(x, y - sw / 2.0, sw, sw, Some(*c), None);
                e.text(x + sw + 5.0, y, name, size, false, TEXT, 0, &font);
                y += row;
            }
        }
    }

    if let Kind::Pie { hole } = first.kind {
        pie(&mut e, first, (left, top, right, bottom), hole, size, &font);
        return Ok(Drawn {
            emf: e.finish(),
            notes,
        });
    }

    // The axes: the value axis, and the category one (or a second value
    // axis, for scatter charts).
    let val_ax = plot.els().find(|a| a.name == "valAx");
    let cat_ax = plot
        .els()
        .find(|a| matches!(a.name.as_str(), "catAx" | "dateAx"));
    let x_ax = if first.kind == Kind::Scatter {
        plot.els().filter(|a| a.name == "valAx").nth(1)
    } else {
        None
    };
    let y_ax = if first.kind == Kind::Scatter {
        plot.els()
            .find(|a| a.name == "valAx" && a.val("axPos").is_some_and(|p| p == "l" || p == "r"))
            .or(val_ax)
    } else {
        val_ax
    };
    let fixed = |a: Option<&Node>| {
        let get = |k: &str| {
            a.and_then(|a| a.child("scaling"))
                .and_then(|s| s.val(k))
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        let unit = a
            .and_then(|a| a.val("majorUnit"))
            .and_then(|v| v.parse::<f64>().ok());
        (get("min"), get("max"), unit)
    };
    let format = |a: Option<&Node>| {
        a.and_then(|a| a.child("numFmt"))
            .and_then(|f| f.attr("formatCode"))
            .unwrap_or("General")
            .to_owned()
    };
    let shown = |a: Option<&Node>| a.is_some_and(|a| a.val("delete") != Some("1"));

    // The values' range, stacked where they are.
    let n_cats = groups
        .iter()
        .flat_map(|g| &g.series)
        .map(|s| s.values.len())
        .max()
        .unwrap_or(0)
        .max(cats.len())
        .max(1);
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for g in &groups {
        for i in 0..n_cats {
            let mut up = 0.0;
            let mut down = 0.0;
            for s in &g.series {
                let Some(v) = s.values.get(i).copied().flatten() else {
                    continue;
                };
                if g.stack == Stack::No {
                    lo = lo.min(v);
                    hi = hi.max(v);
                } else if v >= 0.0 {
                    up += v;
                } else {
                    down += v;
                }
            }
            match g.stack {
                Stack::Yes => {
                    lo = lo.min(down);
                    hi = hi.max(up);
                }
                Stack::Percent => {
                    lo = lo.min(if down < 0.0 { -100.0 } else { 0.0 });
                    hi = hi.max(if up > 0.0 { 100.0 } else { 0.0 });
                }
                Stack::No => {}
            }
        }
    }
    if lo > hi {
        (lo, hi) = (0.0, 1.0);
    }
    let percent = groups.iter().any(|g| g.stack == Stack::Percent);
    let (vlo, vhi, step) = ticks(lo, hi, fixed(y_ax));
    let vfmt = if percent {
        "0%".to_owned()
    } else {
        format(y_ax)
    };
    let vlabel = |v: f64| number(if percent { v / 100.0 } else { v }, &vfmt);

    // Scatter: the x values' range too.
    let (xlo, xhi, xstep) = if first.kind == Kind::Scatter {
        let xs = groups
            .iter()
            .flat_map(|g| &g.series)
            .flat_map(|s| {
                if s.xs.is_empty() {
                    (1..=s.values.len())
                        .map(|i| Some(i as f64))
                        .collect::<Vec<_>>()
                } else {
                    s.xs.clone()
                }
            })
            .flatten();
        let (a, b) = xs.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
        if a > b {
            ticks(0.0, 1.0, fixed(x_ax))
        } else {
            ticks(a, b, fixed(x_ax))
        }
    } else {
        (0.0, 1.0, 1.0)
    };

    let across = matches!(first.kind, Kind::Bar { across: true });
    let n_ticks = (((vhi - vlo) / step).round() as usize).min(1000);
    let value_labels: Vec<String> = (0..=n_ticks)
        .map(|i| vlabel(vlo + step * i as f64))
        .collect();
    let label_w = value_labels
        .iter()
        .map(|l| wide(l, size))
        .fold(0.0, f64::max);
    let cat_w = cats.iter().map(|c| wide(c, size)).fold(0.0, f64::max);
    if across {
        if shown(cat_ax) {
            left += cat_w.min(width / 3.0) + 6.0;
        }
        if shown(val_ax) {
            bottom -= size * 1.6;
        }
    } else {
        if shown(y_ax) {
            left += label_w + 6.0;
        }
        if shown(if first.kind == Kind::Scatter {
            x_ax
        } else {
            cat_ax
        }) {
            bottom -= size * 1.6;
        }
    }
    right -= size * 0.5;
    if right - left < 20.0 || bottom - top < 20.0 {
        return Err("A chart too small to draw was left out.");
    }
    let (pw, ph) = (right - left, bottom - top);
    // A value's place along the value axis.
    let vpos = |v: f64| {
        let k = ((v - vlo) / (vhi - vlo)).clamp(-0.05, 1.05);
        if across {
            left + k * pw
        } else {
            bottom - k * ph
        }
    };
    let xpos = |v: f64| left + ((v - xlo) / (xhi - xlo)).clamp(-0.05, 1.05) * pw;
    // A category's slot: where it starts and how wide it is.
    let slot = if across { ph } else { pw } / n_cats as f64;
    let cpos = |i: usize| {
        if across {
            // The first category is at the bottom.
            bottom - slot * (i + 1) as f64
        } else {
            left + slot * i as f64
        }
    };

    // Gridlines, then the plot's own fill and border.
    let (plot_fill, plot_line) = paints(plot.child("spPr"));
    if let Some(Some(c)) = plot_fill {
        e.rect(left, top, pw, ph, Some(c), None);
    }
    let grid_color = |a: Option<&Node>| {
        let g = a.and_then(|a| a.child("majorGridlines"))?;
        paints(g.child("spPr")).1.unwrap_or(Some(GRID))
    };
    if let Some(c) = grid_color(y_ax) {
        for i in 0..=n_ticks {
            let p = vpos(vlo + step * i as f64);
            if across {
                e.line(&[(p, top), (p, bottom)], c, 0.75);
            } else {
                e.line(&[(left, p), (right, p)], c, 0.75);
            }
        }
    }
    if first.kind == Kind::Scatter
        && let Some(c) = grid_color(x_ax)
    {
        let n = (((xhi - xlo) / xstep).round() as usize).min(1000);
        for i in 0..=n {
            let p = xpos(xlo + xstep * i as f64);
            e.line(&[(p, top), (p, bottom)], c, 0.75);
        }
    }
    if let Some(Some(c)) = plot_line {
        e.rect(left, top, pw, ph, None, Some((c, 0.75)));
    }

    // The series.
    let mut index = 0;
    for g in &groups {
        let n_ser = g.series.len();
        let cluster = slot / (1.0 + g.gap / 100.0);
        let bar = if g.stack == Stack::No {
            cluster / n_ser as f64
        } else {
            cluster
        };
        let totals: Vec<f64> = (0..n_cats)
            .map(|i| {
                g.series
                    .iter()
                    .filter_map(|s| s.values.get(i).copied().flatten())
                    .map(f64::abs)
                    .sum()
            })
            .collect();
        let mut ups = vec![0.0; n_cats];
        let mut downs = vec![0.0; n_cats];
        for (k, s) in g.series.iter().enumerate() {
            let fill = s.fill.unwrap_or(palette(index));
            let stroke = s.line.or(s.fill).unwrap_or(palette(index));
            index += 1;
            // A value's place once stacked: from where to where.
            let mut placed = |i: usize, v: f64| -> (f64, f64) {
                let v = if g.stack == Stack::Percent && totals[i] > 0.0 {
                    v / totals[i] * 100.0
                } else {
                    v
                };
                match g.stack {
                    Stack::No => (0.0f64.clamp(vlo, vhi), v),
                    _ => {
                        let base = if v >= 0.0 { &mut ups[i] } else { &mut downs[i] };
                        let from = *base;
                        *base += v;
                        (from, *base)
                    }
                }
            };
            match g.kind {
                Kind::Bar { .. } => {
                    for i in 0..n_cats {
                        let Some(v) = s.values.get(i).copied().flatten() else {
                            continue;
                        };
                        let (from, to) = placed(i, v);
                        let off = cpos(i)
                            + (slot - cluster) / 2.0
                            + if g.stack == Stack::No {
                                bar * k as f64
                            } else {
                                0.0
                            };
                        let c = s.points.iter().find(|p| p.0 == i).map_or(fill, |p| p.1);
                        let c = if g.vary && !s.points.iter().any(|p| p.0 == i) {
                            palette(i)
                        } else {
                            c
                        };
                        let (a, b) = (vpos(from), vpos(to));
                        if across {
                            e.rect(a, off, b - a, bar, Some(c), None);
                        } else {
                            e.rect(off, b, bar, a - b, Some(c), None);
                        }
                        if g.labels {
                            let t = number(v, "General");
                            if across {
                                e.text(
                                    b + 3.0,
                                    off + bar / 2.0,
                                    &t,
                                    size * 0.9,
                                    false,
                                    TEXT,
                                    0,
                                    &font,
                                );
                            } else {
                                e.text(
                                    off + bar / 2.0,
                                    b - size * 0.7,
                                    &t,
                                    size * 0.9,
                                    false,
                                    TEXT,
                                    1,
                                    &font,
                                );
                            }
                        }
                    }
                }
                Kind::Line | Kind::Area => {
                    let mut pts = Vec::new();
                    let mut base = Vec::new();
                    for i in 0..n_cats {
                        let Some(v) = s.values.get(i).copied().flatten() else {
                            if g.kind == Kind::Line && !pts.is_empty() {
                                e.line(&pts, stroke, 2.0);
                                pts.clear();
                            }
                            continue;
                        };
                        let (from, to) = placed(i, v);
                        let x = cpos(i) + slot / 2.0;
                        pts.push((x, vpos(to)));
                        base.push((x, vpos(from)));
                        if g.labels {
                            e.text(
                                x,
                                vpos(to) - size * 0.8,
                                &number(v, "General"),
                                size * 0.9,
                                false,
                                TEXT,
                                1,
                                &font,
                            );
                        }
                    }
                    if g.kind == Kind::Area {
                        let mut poly = pts.clone();
                        poly.extend(base.iter().rev());
                        if poly.len() >= 3 {
                            e.polygon(&poly, Some(fill), None);
                        }
                    } else {
                        e.line(&pts, stroke, 2.0);
                        if s.marker {
                            for p in &pts {
                                e.rect(p.0 - 2.5, p.1 - 2.5, 5.0, 5.0, Some(stroke), None);
                            }
                        }
                    }
                }
                Kind::Scatter => {
                    let pts: Vec<(f64, f64)> = s
                        .values
                        .iter()
                        .enumerate()
                        .filter_map(|(i, v)| {
                            let x = if s.xs.is_empty() {
                                Some((i + 1) as f64)
                            } else {
                                s.xs.get(i).copied().flatten()
                            };
                            Some((xpos(x?), vpos((*v)?)))
                        })
                        .collect();
                    if !s.marker || s.line.is_some() {
                        e.line(&pts, stroke, 2.0);
                    }
                    if s.marker {
                        for p in &pts {
                            e.rect(p.0 - 2.5, p.1 - 2.5, 5.0, 5.0, Some(stroke), None);
                        }
                    }
                }
                Kind::Pie { .. } => {}
            }
        }
    }

    // Axis lines and labels.
    let axis_line = |a: Option<&Node>, default: Option<Rgb>| {
        a.map_or(default, |a| match paints(a.child("spPr")).1 {
            Some(c) => c,
            None => default,
        })
    };
    let zero = vpos(0.0f64.clamp(vlo, vhi));
    if first.kind == Kind::Scatter {
        if shown(x_ax) {
            if let Some(c) = axis_line(x_ax, Some(GRID)) {
                e.line(&[(left, zero), (right, zero)], c, 0.75);
            }
            let n = (((xhi - xlo) / xstep).round() as usize).min(1000);
            let f = format(x_ax);
            for i in 0..=n {
                let v = xlo + xstep * i as f64;
                e.text(
                    xpos(v),
                    bottom + size,
                    &number(v, &f),
                    size,
                    false,
                    TEXT,
                    1,
                    &font,
                );
            }
        }
    } else if shown(cat_ax) {
        if let Some(c) = axis_line(cat_ax, Some(GRID)) {
            if across {
                e.line(&[(zero, top), (zero, bottom)], c, 0.75);
            } else {
                e.line(&[(left, zero), (right, zero)], c, 0.75);
            }
        }
        // As many category labels as fit, evenly skipped.
        let room = if across { size * 1.3 } else { cat_w + size };
        let every = ((room / slot).ceil() as usize).max(1);
        for i in (0..n_cats).step_by(every) {
            let name = cats.get(i).cloned().unwrap_or_else(|| format!("{}", i + 1));
            if across {
                e.text(
                    left - 5.0,
                    cpos(i) + slot / 2.0,
                    &name,
                    size,
                    false,
                    TEXT,
                    2,
                    &font,
                );
            } else {
                e.text(
                    cpos(i) + slot / 2.0,
                    bottom + size,
                    &name,
                    size,
                    false,
                    TEXT,
                    1,
                    &font,
                );
            }
        }
    }
    if shown(y_ax) {
        if let Some(c) = y_ax.and_then(|a| paints(a.child("spPr")).1).flatten() {
            if across {
                e.line(&[(left, bottom), (right, bottom)], c, 0.75);
            } else {
                e.line(&[(left, top), (left, bottom)], c, 0.75);
            }
        }
        for (i, l) in value_labels.iter().enumerate() {
            let p = vpos(vlo + step * i as f64);
            if across {
                e.text(p, bottom + size, l, size, false, TEXT, 1, &font);
            } else {
                e.text(left - 5.0, p, l, size, false, TEXT, 2, &font);
            }
        }
    }
    Ok(Drawn {
        emf: e.finish(),
        notes,
    })
}

/// A pie or doughnut: the first series' slices, clockwise from the top.
fn pie(e: &mut Emf, g: &Group, area: (f64, f64, f64, f64), hole: f64, size: f64, font: &str) {
    let (l, t, r, b) = area;
    let s = &g.series[0];
    let total: f64 = s.values.iter().flatten().map(|v| v.abs()).sum();
    if total <= 0.0 {
        return;
    }
    let radius = ((r - l).min(b - t) / 2.0 - 4.0).max(4.0);
    let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
    let mut at = -std::f64::consts::FRAC_PI_2;
    let point = |a: f64, k: f64| (cx + radius * k * a.cos(), cy + radius * k * a.sin());
    for (i, v) in s.values.iter().enumerate() {
        let Some(v) = v.map(f64::abs).filter(|v| *v > 0.0) else {
            continue;
        };
        let sweep = v / total * std::f64::consts::TAU;
        let steps = ((sweep / 0.05).ceil() as usize).clamp(2, 400);
        let mut pts = Vec::with_capacity(steps * 2 + 2);
        for j in 0..=steps {
            pts.push(point(at + sweep * j as f64 / steps as f64, 1.0));
        }
        if hole > 0.0 {
            for j in (0..=steps).rev() {
                pts.push(point(at + sweep * j as f64 / steps as f64, hole));
            }
        } else {
            pts.push((cx, cy));
        }
        let c = s
            .points
            .iter()
            .find(|p| p.0 == i)
            .map(|p| p.1)
            .or(if g.vary { None } else { s.fill })
            .unwrap_or(palette(i));
        e.polygon(&pts, Some(c), Some(([255; 3], 0.75)));
        if g.labels {
            let mid = at + sweep / 2.0;
            let (x, y) = point(mid, if hole > 0.0 { (1.0 + hole) / 2.0 } else { 0.65 });
            e.text(
                x,
                y,
                &number(v, "General"),
                size * 0.9,
                false,
                [255; 3],
                1,
                font,
            );
        }
        at += sweep;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(body: &str) -> Node {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:plotArea>{body}</c:plotArea><c:legend><c:legendPos val="r"/></c:legend></c:chart></c:chartSpace>"#
        );
        crate::xml::parse(xml.as_bytes()).unwrap()
    }

    fn series(name: &str, values: &[f64]) -> String {
        let pts: String = values
            .iter()
            .enumerate()
            .map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#))
            .collect();
        let cats: String = (0..values.len())
            .map(|i| format!(r#"<c:pt idx="{i}"><c:v>Q{}</c:v></c:pt>"#, i + 1))
            .collect();
        format!(
            r#"<c:ser><c:tx><c:strRef><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{name}</c:v></c:pt></c:strCache></c:strRef></c:tx><c:cat><c:strRef><c:strCache><c:ptCount val="{n}"/>{cats}</c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache><c:ptCount val="{n}"/>{pts}</c:numCache></c:numRef></c:val></c:ser>"#,
            n = values.len()
        )
    }

    fn words(emf: &[u8]) -> String {
        let d = crate::metafile::read(emf).expect("the chart's EMF reads back");
        let mut out = String::new();
        for s in &d.shapes {
            if let crate::metafile::Shape::Text(t) = s {
                out.extend(t.text.iter());
                out.push(' ');
            }
        }
        out
    }

    #[test]
    fn draws_each_kind_with_its_labels() {
        let axes = r#"<c:catAx><c:axId val="1"/><c:delete val="0"/></c:catAx><c:valAx><c:axId val="2"/><c:delete val="0"/><c:majorGridlines/></c:valAx>"#;
        let two = format!(
            "{}{}",
            series("North", &[3.0, 7.5, 2.0]),
            series("South", &[5.0, 1.0, 9.0])
        );
        for kind in [
            format!(r#"<c:barChart><c:barDir val="col"/>{two}</c:barChart>{axes}"#),
            format!(
                r#"<c:barChart><c:barDir val="bar"/><c:grouping val="stacked"/>{two}</c:barChart>{axes}"#
            ),
            format!(r#"<c:lineChart><c:marker val="1"/>{two}</c:lineChart>{axes}"#),
            format!(r#"<c:areaChart><c:grouping val="percentStacked"/>{two}</c:areaChart>{axes}"#),
        ] {
            let d = draw(&chart(&kind), 300.0, 200.0).unwrap_or_else(|e| panic!("{e}"));
            let w = words(&d.emf);
            for want in ["North", "South", "Q1", "Q3"] {
                assert!(w.contains(want), "{want} missing in {w}");
            }
        }
        let pie = format!(
            r#"<c:pieChart>{}</c:pieChart>"#,
            series("Share", &[1.0, 2.0, 3.0])
        );
        let d = draw(&chart(&pie), 300.0, 200.0).unwrap();
        let w = words(&d.emf);
        assert!(w.contains("Q1") && w.contains("Q3"), "{w}");
    }

    #[test]
    fn values_axis_reads_as_people_expect() {
        assert_eq!(ticks(0.0, 9.65, (None, None, None)), (0.0, 12.0, 2.0));
        assert_eq!(number(1234567.0, "#,##0"), "1,234,567");
        assert_eq!(number(0.25, "0%"), "25%");
        assert_eq!(number(2.5, "General"), "2.5");
        assert_eq!(number(3.0, "0.00"), "3.00");
    }

    #[test]
    fn unknown_or_empty_charts_are_refused() {
        assert!(draw(&chart("<c:surfaceChart/>"), 300.0, 200.0).is_err());
        assert!(draw(&chart("<c:barChart/>"), 300.0, 200.0).is_err());
        let huge = format!(
            r#"<c:barChart>{}</c:barChart>"#,
            series("x", &[f64::MAX, -f64::MAX, 1e300])
        );
        let _ = draw(&chart(&huge), 300.0, 200.0);
    }
}
