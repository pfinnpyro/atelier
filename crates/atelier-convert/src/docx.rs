//! Reads Office Open XML: .docx, .docm, .dotx and .dotm. Macros are never
//! looked at, and nothing outside the file is ever opened.

use std::collections::HashMap;
use std::rc::Rc;

use crate::model::*;
use crate::xml::Node;
use crate::zip::Zip;

type Rels = HashMap<String, (String, bool)>;

#[derive(Clone)]
struct Style<'a> {
    node: &'a Node,
    based: Option<String>,
}

#[derive(Clone, Default)]
struct Level {
    start: usize,
    format: String,
    text: String,
    suffix: String,
    legal: bool,
    restart: Option<usize>,
}

struct Reader<'a> {
    zip: &'a Zip<'a>,
    styles: HashMap<String, Style<'a>>,
    default_para: Option<String>,
    default_table: Option<String>,
    defaults: Option<&'a Node>,
    /// numId to its abstract definition.
    nums: HashMap<String, &'a Node>,
    abstracts: HashMap<String, &'a Node>,
    counters: HashMap<String, [Option<usize>; 9]>,
    theme_fonts: HashMap<String, String>,
    theme_colors: HashMap<String, Rgb>,
    images: HashMap<String, Option<Rc<[u8]>>>,
    banners: HashMap<String, &'a Node>,
    rels: Rels,
    part: String,
    doc: Doc,
    footnotes: HashMap<String, usize>,
    endnotes: Option<&'a Node>,
    footnote_root: Option<&'a Node>,
    end_blocks: Vec<Block>,
    note_count: usize,
    end_count: usize,
    fields: Vec<FieldState>,
    link: Option<Rc<str>>,
    /// Text boxes met in a paragraph, set after it.
    boxes: Vec<Block>,
    /// Character and paragraph properties tables give what is inside them.
    table_props: Vec<&'a Node>,
    depth: usize,
    mark: Option<String>,
}

#[derive(Default)]
struct FieldState {
    code: String,
    result: bool,
    live: Option<Field>,
    link: Option<Rc<str>>,
}

fn on(n: &Node) -> bool {
    !matches!(n.attr("val"), Some("0" | "false" | "off" | "none"))
}

fn checkbox_drawing(size: f64, checked: bool) -> crate::metafile::Drawing {
    use crate::metafile::{Drawing, Seg, Shape};
    let stroke = |segs, width| Shape::Path {
        segs,
        fill: None,
        even_odd: false,
        stroke: Some(([0; 3], width)),
    };
    let edge = 0.375;
    let far = size - edge;
    let mut shapes = vec![stroke(
        vec![
            Seg::Move((edge, edge)),
            Seg::Line((far, edge)),
            Seg::Line((far, far)),
            Seg::Line((edge, far)),
            Seg::Close,
        ],
        0.75,
    )];
    if checked {
        shapes.push(stroke(
            vec![
                Seg::Move((size * 0.2, size * 0.5)),
                Seg::Line((size * 0.42, size * 0.72)),
                Seg::Line((size * 0.8, size * 0.28)),
            ],
            1.0,
        ));
    }
    Drawing {
        width: size,
        height: size,
        shapes,
        incomplete: false,
    }
}

fn toggle(p: &Node, name: &str, to: &mut bool) {
    if let Some(n) = p.child(name) {
        *to = on(n);
    }
}

/// Twentieths of a point, or a length with its unit (strict files).
fn twips(s: &str) -> Option<f64> {
    for (unit, k) in [
        ("pt", 1.0),
        ("in", 72.0),
        ("cm", 28.346),
        ("mm", 2.8346),
        ("pc", 12.0),
    ] {
        if let Some(v) = s.strip_suffix(unit) {
            return v.parse::<f64>().ok().map(|v| v * k);
        }
    }
    s.parse::<f64>()
        .ok()
        .map(|v| v / 20.0)
        .filter(|v| v.abs() < 1e5)
}

fn length(n: &Node, attr: &str) -> Option<f64> {
    n.attr(attr).and_then(twips)
}

fn highlight(name: &str) -> Option<Rgb> {
    Some(match name {
        "yellow" => [255, 255, 0],
        "green" => [0, 255, 0],
        "cyan" => [0, 255, 255],
        "magenta" => [255, 0, 255],
        "blue" => [0, 0, 255],
        "red" => [255, 0, 0],
        "darkBlue" => [0, 0, 128],
        "darkCyan" => [0, 128, 128],
        "darkGreen" => [0, 128, 0],
        "darkMagenta" => [128, 0, 128],
        "darkRed" => [128, 0, 0],
        "darkYellow" => [128, 128, 0],
        "darkGray" => [128, 128, 128],
        "lightGray" => [192, 192, 192],
        "black" => [0, 0, 0],
        "white" => [255, 255, 255],
        _ => return None,
    })
}

fn join(base: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_owned();
    }
    let mut parts: Vec<&str> = base.split('/').collect();
    parts.pop();
    for p in target.split('/') {
        match p {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn rels(zip: &Zip, part: &str) -> Result<Rels, String> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let slash = if dir.is_empty() { "" } else { "/" };
    let mut out = Rels::new();
    if let Some(r) = zip.xml(&format!("{dir}{slash}_rels/{file}.rels"))? {
        for n in r.els() {
            if let (Some(id), Some(t)) = (n.attr("Id"), n.attr("Target")) {
                let external = n.attr("TargetMode") == Some("External");
                let t = if external {
                    t.to_owned()
                } else {
                    join(part, t)
                };
                out.insert(id.to_owned(), (t, external));
            }
        }
    }
    Ok(out)
}

fn related(zip: &Zip, part: &str, kind: &str) -> Result<Option<String>, String> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let slash = if dir.is_empty() { "" } else { "/" };
    let name = format!("{dir}{slash}_rels/{file}.rels");
    Ok(zip.xml(&name)?.and_then(|r| {
        r.els()
            .find(|n| {
                n.attr("Type")
                    .is_some_and(|t| t.rsplit('/').next() == Some(kind))
            })
            .and_then(|n| n.attr("Target").map(|t| join(part, t)))
    }))
}

fn side(b: Option<&Node>, r: &Reader) -> Option<Option<Border>> {
    let b = b?;
    let kind = b.attr("val").unwrap_or("nil");
    if matches!(kind, "nil" | "none") {
        return Some(None);
    }
    let eighths: f64 = b.attr("sz").and_then(|s| s.parse().ok()).unwrap_or(4.0);
    Some(Some(Border {
        style: BorderStyle::Solid,
        width: (eighths / 8.0).clamp(0.25, 12.0),
        color: r.color(b, "color", "themeColor").unwrap_or_default(),
        space: b
            .attr("space")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0.0f64)
            .clamp(0.0, 31.0),
    }))
}

fn sides(n: &Node, r: &Reader, to: &mut [Option<Option<Border>>; 6]) {
    let names = [
        ["top", "top"],
        ["left", "start"],
        ["bottom", "bottom"],
        ["right", "end"],
        ["insideH", "insideH"],
        ["insideV", "insideV"],
    ];
    for (i, [a, b]) in names.into_iter().enumerate() {
        if let Some(s) = side(n.child(a).or_else(|| n.child(b)), r) {
            to[i] = Some(s);
        }
    }
}

impl<'a> Reader<'a> {
    fn color(&self, n: &Node, attr: &str, theme: &str) -> Option<Rgb> {
        if let Some(t) = n.attr(theme) {
            let key = match t {
                "text1" | "dark1" => "dk1",
                "text2" | "dark2" => "dk2",
                "background1" | "light1" => "lt1",
                "background2" | "light2" => "lt2",
                "hyperlink" => "hlink",
                "followedHyperlink" => "folHlink",
                t => t,
            };
            if let Some(c) = self.theme_colors.get(key) {
                let amount = |suffix: &str| {
                    let name = if theme == "themeFill" {
                        format!("themeFill{suffix}")
                    } else {
                        format!("theme{suffix}")
                    };
                    n.attr(&name)
                        .and_then(|v| u8::from_str_radix(v, 16).ok())
                        .map(|v| f64::from(v) / 255.0)
                };
                let (shade, tint) = (amount("Shade"), amount("Tint"));
                return Some(c.map(|v| {
                    let mut v = f64::from(v);
                    if let Some(s) = shade {
                        v *= s;
                    }
                    if let Some(t) = tint {
                        v = v * t + 255.0 * (1.0 - t);
                    }
                    v.round() as u8
                }));
            }
        }
        n.attr(attr).and_then(rgb)
    }

    fn shade(&self, n: Option<&Node>) -> Option<Option<Rgb>> {
        let n = n?;
        let fill = self.color(n, "fill", "themeFill");
        let ink = self.color(n, "color", "themeColor").unwrap_or_default();
        Some(match n.attr("val") {
            Some("solid") => Some(ink),
            Some(v) if v.starts_with("pct") => {
                let k: f64 = v[3..].parse().unwrap_or(0.0);
                let k = if v == "pct12" || v == "pct37" || v == "pct62" || v == "pct87" {
                    k + 0.5
                } else {
                    k
                };
                let back = fill.unwrap_or([255; 3]);
                Some(std::array::from_fn(|i| {
                    let (f, b) = (f64::from(ink[i]), f64::from(back[i]));
                    (b + (f - b) * k / 100.0).round() as u8
                }))
            }
            _ => fill,
        })
    }

    fn apply_char(&self, p: &Node, c: &mut Char) {
        if let Some(f) = p.child("rFonts") {
            let theme = f.attr("asciiTheme").and_then(|t| {
                self.theme_fonts.get(if t.starts_with("major") {
                    "major"
                } else {
                    "minor"
                })
            });
            if let Some(n) = theme
                .map(String::as_str)
                .or_else(|| f.attr("ascii"))
                .or_else(|| f.attr("hAnsi"))
            {
                c.font = n.to_owned();
            }
        }
        if let Some(s) = p
            .val("sz")
            .and_then(|s| s.parse::<f64>().map(|v| v / 2.0).ok().or_else(|| twips(s)))
        {
            c.size = s.clamp(1.0, 1638.0);
        }
        toggle(p, "b", &mut c.bold);
        toggle(p, "i", &mut c.italic);
        toggle(p, "strike", &mut c.strike);
        toggle(p, "dstrike", &mut c.strike);
        toggle(p, "caps", &mut c.caps);
        toggle(p, "smallCaps", &mut c.small_caps);
        toggle(p, "vanish", &mut c.hidden);
        toggle(p, "u", &mut c.underline);
        if let Some(n) = p.child("color") {
            c.color = self.color(n, "val", "themeColor");
        }
        if let Some(s) = self.shade(p.child("shd")) {
            c.back = s;
        }
        if let Some(h) = p.val("highlight") {
            c.back = highlight(h);
        }
        match p.val("vertAlign") {
            Some("superscript") => c.rise = 1,
            Some("subscript") => c.rise = -1,
            Some(_) => c.rise = 0,
            None => {}
        }
        if let Some(s) = p.val("spacing").and_then(twips) {
            c.spacing = s;
        }
    }

    fn apply_para(&self, p: &Node, to: &mut Para) {
        if let Some(j) = p.val("jc") {
            to.align = match j {
                "center" => Align::Center,
                "right" | "end" => Align::Right,
                "both" | "distribute" => Align::Justify,
                _ => Align::Left,
            };
        }
        if let Some(i) = p.child("ind") {
            let get = |a: &str, b: &str| length(i, a).or_else(|| length(i, b));
            if let Some(v) = get("left", "start") {
                to.left = v;
            }
            if let Some(v) = get("right", "end") {
                to.right = v;
            }
            if let Some(v) = length(i, "firstLine") {
                to.first = v;
            }
            if let Some(v) = length(i, "hanging") {
                to.first = -v;
            }
        }
        if let Some(s) = p.child("spacing") {
            let auto = |a: &str| s.attr(a).map(|v| !matches!(v, "0" | "false" | "off"));
            if let Some(v) = length(s, "before") {
                to.before = v;
            }
            if let Some(v) = length(s, "after") {
                to.after = v;
            }
            if auto("beforeAutospacing") == Some(true) {
                to.before = 14.0;
            }
            if auto("afterAutospacing") == Some(true) {
                to.after = 14.0;
            }
            if let Some(v) = length(s, "line") {
                to.leading = match s.attr("lineRule") {
                    Some("exact") => Leading::Exact(v.max(0.5)),
                    Some("atLeast") => Leading::AtLeast(v),
                    _ => Leading::Multiple((v / 12.0).clamp(0.06, 132.0)),
                };
            }
        }
        toggle(p, "keepNext", &mut to.keep_next);
        toggle(p, "keepLines", &mut to.keep_lines);
        toggle(p, "pageBreakBefore", &mut to.page_break);
        toggle(p, "widowControl", &mut to.widow);
        toggle(p, "contextualSpacing", &mut to.contextual);
        if let Some(b) = p.child("pBdr") {
            let mut all = [None; 6];
            sides(b, self, &mut all);
            for (to, from) in to.borders.iter_mut().zip(all) {
                if let Some(v) = from {
                    *to = v;
                }
            }
        }
        if let Some(s) = self.shade(p.child("shd")) {
            to.shade = s;
        }
        for t in p.child("tabs").into_iter().flat_map(Node::els) {
            let Some(at) = length(t, "pos") else {
                continue;
            };
            to.tabs.retain(|o| (o.at - at).abs() > 0.05);
            let kind = match t.attr("val") {
                Some("clear" | "bar") => continue,
                Some("center") => TabKind::Center,
                Some("right" | "end") => TabKind::Right,
                Some("decimal") => TabKind::Decimal,
                _ => TabKind::Left,
            };
            let leader = match t.attr("leader") {
                Some("dot" | "middleDot") => Some('.'),
                Some("hyphen") => Some('-'),
                Some("underscore" | "heavy") => Some('_'),
                _ => None,
            };
            to.tabs.push(Tab { at, kind, leader });
        }
        to.tabs.sort_by(|a, b| a.at.total_cmp(&b.at));
    }

    /// A style and what it is based on, the base first.
    fn chain(&self, id: Option<&str>) -> Vec<&'a Node> {
        let mut out = Vec::new();
        let mut id = id.map(str::to_owned);
        while let Some(s) = id.as_deref().and_then(|i| self.styles.get(i)) {
            out.push(s.node);
            if out.len() > 32 {
                break;
            }
            id = s.based.clone();
        }
        out.reverse();
        out
    }

    fn base_para(&self) -> (Para, Char) {
        let mut p = Para::default();
        let mut c = Char::default();
        if let Some(d) = self.defaults {
            if let Some(n) = d.child("rPrDefault").and_then(|n| n.child("rPr")) {
                self.apply_char(n, &mut c);
            }
            if let Some(n) = d.child("pPrDefault").and_then(|n| n.child("pPr")) {
                self.apply_para(n, &mut p);
            }
        }
        for t in &self.table_props {
            if let Some(n) = t.child("pPr") {
                self.apply_para(n, &mut p);
            }
            if let Some(n) = t.child("rPr") {
                self.apply_char(n, &mut c);
            }
        }
        (p, c)
    }

    fn level(&self, num: &str, lvl: usize) -> Option<(String, Level, Option<&'a Node>)> {
        let n = *self.nums.get(num)?;
        let wanted = lvl.to_string();
        let at = |n: &'a Node| {
            n.els()
                .find(|l| l.name == "lvl" && l.attr("ilvl") == Some(&wanted))
        };
        let over = n
            .els()
            .find(|o| o.name == "lvlOverride" && o.attr("ilvl") == Some(&wanted));
        let mut id = n.val("abstractNumId")?.to_owned();
        let mut a = *self.abstracts.get(&id)?;
        // A list that only names a numbering style has its levels there.
        if let Some(s) = a.val("numStyleLink") {
            let other = self
                .styles
                .get(s)
                .and_then(|s| s.node.child("pPr"))
                .and_then(|p| p.child("numPr"))
                .and_then(|p| p.val("numId"))
                .and_then(|i| self.nums.get(i))
                .and_then(|n| n.val("abstractNumId"));
            if let Some(o) = other {
                if let Some(n) = self.abstracts.get(o) {
                    id = o.to_owned();
                    a = n;
                }
            }
        }
        let l = over.and_then(at).or_else(|| at(a))?;
        let start = over
            .and_then(|o| o.val("startOverride"))
            .or_else(|| l.val("start"))
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        // Lists that override the start count on their own.
        if over.is_some_and(|o| o.child("startOverride").is_some()) {
            id = format!("{id}/{num}");
        }
        let level = Level {
            start,
            format: l.val("numFmt").unwrap_or("decimal").to_owned(),
            text: l.val("lvlText").unwrap_or("").to_owned(),
            suffix: l.val("suff").unwrap_or("tab").to_owned(),
            legal: l.child("isLgl").is_some_and(on),
            restart: l.val("lvlRestart").and_then(|s| s.parse().ok()),
        };
        Some((id, level, Some(l)))
    }

    fn label(&mut self, num: &str, lvl: usize) -> Option<(String, Level, Option<&'a Node>)> {
        let (id, level, node) = self.level(num, lvl)?;
        let counts = self.counters.entry(id.clone()).or_default();
        counts[lvl] = Some(counts[lvl].map_or(level.start, |n| n + 1));
        for c in counts.iter_mut().skip(lvl + 1) {
            *c = None;
        }
        let counts = *counts;
        let mut text = String::new();
        let mut chars = level.text.chars();
        while let Some(c) = chars.next() {
            let k = if c == '%' {
                chars.clone().next().and_then(|d| d.to_digit(10))
            } else {
                None
            };
            match k {
                Some(k @ 1..=9) => {
                    chars.next();
                    let k = k as usize - 1;
                    let (_, l, _) = self.level(num, k)?;
                    let n = counts[k].unwrap_or(l.start);
                    let format = if level.legal { "decimal" } else { &l.format };
                    text.push_str(&ordinal(n, format));
                }
                _ => text.push(c),
            }
        }
        if level.format == "none" && !level.text.contains('%') && level.text.is_empty() {
            text.clear();
        }
        let _ = level.restart;
        Some((text, level, node))
    }

    fn image(&mut self, id: &str) -> Option<Rc<[u8]>> {
        let (target, external) = self.rels.get(id)?.clone();
        if external {
            self.doc
                .warn("A picture linked from outside the document was not loaded.");
            return None;
        }
        if let Some(hit) = self.images.get(&target) {
            return hit.clone();
        }
        let data = self.zip.get(&target).ok().flatten().map(Rc::from);
        self.images.insert(target, data.clone());
        data
    }

    /// A chart, drawn from the values saved with it.
    fn chart(&mut self, g: &Node, width: f64, height: f64) -> Result<Rc<[u8]>, &'static str> {
        let lost = "A chart could not be read and was left out.";
        let id = g.find("chart").and_then(|c| c.attr("id")).ok_or(lost)?;
        let (part, external) = self.rels.get(id).cloned().ok_or(lost)?;
        if external {
            return Err("A chart linked from outside the document was left out.");
        }
        let space = self.zip.xml(&part).ok().flatten().ok_or(lost)?;
        let drawn = crate::chart::draw(&space, width, height)?;
        for note in drawn.notes {
            self.doc.warn(note);
        }
        Ok(drawn.emf.into())
    }

    fn drawing(&mut self, n: &'a Node, out: &mut Vec<Inline>) -> Result<(), String> {
        for frame in n.els() {
            let anchor = frame.name == "anchor";
            if !anchor && frame.name != "inline" {
                continue;
            }
            let emu = |s: Option<&str>| s.and_then(|s| s.parse::<f64>().ok()).map(|v| v / 12_700.0);
            let ext = frame.child("extent");
            let width = emu(ext.and_then(|e| e.attr("cx"))).unwrap_or(0.0);
            let height = emu(ext.and_then(|e| e.attr("cy"))).unwrap_or(0.0);
            let mut place = None;
            if anchor {
                let pos = |name: &str| {
                    let p = frame.child(name)?;
                    let off = emu(p
                        .child("posOffset")
                        .map(Node::text)
                        .as_deref()
                        .map(str::trim))?;
                    Some((off, p.attr("relativeFrom").unwrap_or("").to_owned()))
                };
                let free = frame.child("wrapNone").is_some();
                if let (true, Some(x), Some(y)) = (free, pos("positionH"), pos("positionV")) {
                    place = Some(Place {
                        x: x.0,
                        y: y.0,
                        from_page_x: x.1 == "page",
                        from_page_y: y.1 == "page",
                    });
                    if x.1 == "margin" || y.1 == "margin" {
                        self.doc
                            .warn("A floating picture's position is approximate.");
                    }
                } else if frame.find("blip").is_some() {
                    self.doc.warn(
                        "Text does not wrap around floating pictures; they are set in the text.",
                    );
                }
            }
            let graphic = frame.find("graphicData");
            let pics = graphic.map_or(0, |g| count(g, "blip"));
            if let (1, Some(b)) = (pics, frame.find("blip")) {
                if let Some(data) = b.attr("embed").and_then(|id| self.image(id)) {
                    if frame
                        .find("srcRect")
                        .is_some_and(|s| s.attrs.iter().any(|(_, v)| v != "0"))
                    {
                        self.doc.warn("A cropped picture is shown whole.");
                    }
                    out.push(Inline::Image(Image {
                        data,
                        width,
                        height,
                        place,
                    }));
                }
            } else if let Some(g) = graphic {
                self.boxes_in(g)?;
                let what = g.attr("uri").unwrap_or("");
                let what = ["chart", "diagram", "wordprocessingShape", "Group", "Canvas"]
                    .into_iter()
                    .find(|k| what.ends_with(k))
                    .unwrap_or("drawing");
                match what {
                    "chart" => match self.chart(g, width, height) {
                        Ok(data) => out.push(Inline::Image(Image {
                            data,
                            width,
                            height,
                            place,
                        })),
                        Err(e) => self.doc.warn(e),
                    },
                    "diagram" => self.doc.warn("A SmartArt diagram was left out."),
                    _ => self
                        .doc
                        .warn("Drawn shapes were left out; the text in them is kept in line."),
                }
            }
        }
        Ok(())
    }

    /// The text in shapes: set as paragraphs after the one it is tied to.
    fn boxes_in(&mut self, n: &'a Node) -> Result<(), String> {
        for e in n.els() {
            match e.name.as_str() {
                "txbxContent" => {
                    let saved = std::mem::take(&mut self.boxes);
                    let fields = std::mem::take(&mut self.fields);
                    let blocks = self.blocks(e)?;
                    self.fields = fields;
                    self.boxes = saved;
                    self.boxes.extend(blocks);
                }
                "Fallback" => {}
                _ => self.boxes_in(e)?,
            }
        }
        Ok(())
    }

    fn pict(&mut self, n: &'a Node, out: &mut Vec<Inline>) -> Result<(), String> {
        let shape = n.find("shape").or_else(|| n.find("rect"));
        if let (Some(s), Some(d)) = (shape, n.find("imagedata")) {
            let style = s.attr("style").unwrap_or("");
            let get = |k: &str| {
                style.split(';').find_map(|p| {
                    let (a, b) = p.split_once(':')?;
                    (a.trim() == k).then(|| twips(b.trim())).flatten()
                })
            };
            let (w, h) = (get("width").unwrap_or(72.0), get("height").unwrap_or(72.0));
            if let Some(data) = d.attr("id").and_then(|id| self.image(id)) {
                out.push(Inline::Image(Image {
                    data,
                    width: w,
                    height: h,
                    place: None,
                }));
            }
        } else {
            self.doc
                .warn("Drawn shapes were left out; the text in them is kept in line.");
            self.boxes_in(n)?;
        }
        Ok(())
    }

    /// Whether what is met now is shown: not in a field's code, and not in
    /// the stored result of one that is worked out here.
    fn showing(&self) -> bool {
        self.fields.iter().all(|f| f.result && f.live.is_none())
    }

    fn field_begin(&mut self) {
        self.fields.push(FieldState::default());
    }

    fn field_separate(&mut self) {
        let Some(f) = self.fields.last_mut() else {
            return;
        };
        f.result = true;
        let mut words = f.code.split_whitespace();
        match words.next().unwrap_or("").to_uppercase().as_str() {
            "PAGE" => f.live = Some(Field::Page),
            "NUMPAGES" | "SECTIONPAGES" => f.live = Some(Field::Pages),
            "HYPERLINK" => {
                f.link = f
                    .code
                    .split('"')
                    .nth(1)
                    .filter(|_| !f.code.contains("\\l"))
                    .map(Rc::from);
            }
            _ => {}
        }
    }

    fn field_end(&mut self, c: &Rc<Char>, out: &mut Vec<Inline>) {
        if self.fields.last().is_some_and(|f| !f.result) {
            self.field_separate();
        }
        let Some(f) = self.fields.pop() else {
            return;
        };
        if let (Some(l), true) = (f.live, self.showing()) {
            out.push(Inline::Field(l, c.clone()));
        }
    }

    fn note(
        &mut self,
        id: &str,
        end: bool,
        c: &Rc<Char>,
        out: &mut Vec<Inline>,
    ) -> Result<(), String> {
        // Notes hold no notes of their own, in Word and here.
        if self.mark.is_some() {
            return Ok(());
        }
        // A note referred to again is the one already read.
        let key = format!("{}{id}", if end { "e" } else { "f" });
        if let Some(&i) = self.footnotes.get(&key) {
            if end {
                let mut s = (**c).clone();
                s.rise = 1;
                out.push(Inline::Text(number(i, 2), Rc::new(s)));
            } else {
                self.note_count += 1;
                out.push(Inline::Note(self.note_count.to_string(), i, c.clone()));
            }
            return Ok(());
        }
        let root = if end {
            self.endnotes
        } else {
            self.footnote_root
        };
        let Some(n) = root.and_then(|r| r.els().find(|n| n.attr("id") == Some(id))) else {
            return Ok(());
        };
        let mark = if end {
            self.end_count += 1;
            number(self.end_count, 2)
        } else {
            self.note_count += 1;
            self.note_count.to_string()
        };
        let part = if end {
            "word/endnotes.xml"
        } else {
            "word/footnotes.xml"
        };
        let saved = std::mem::replace(&mut self.rels, rels(self.zip, part)?);
        let props = std::mem::take(&mut self.table_props);
        let fields = std::mem::take(&mut self.fields);
        let boxes = std::mem::take(&mut self.boxes);
        let was = self.mark.replace(mark.clone());
        let blocks = self.blocks(n)?;
        self.mark = was;
        self.boxes = boxes;
        self.fields = fields;
        self.table_props = props;
        self.rels = saved;
        if end {
            self.footnotes.insert(key, self.end_count);
            self.end_blocks.extend(blocks);
            let mut s = (**c).clone();
            s.rise = 1;
            out.push(Inline::Text(mark, Rc::new(s)));
        } else {
            let i = self.doc.notes.len();
            self.doc.notes.push(blocks);
            self.footnotes.insert(key, i);
            out.push(Inline::Note(mark, i, c.clone()));
        }
        Ok(())
    }

    fn run(&mut self, n: &'a Node, base: &Char, out: &mut Vec<Inline>) -> Result<(), String> {
        let mut c = base.clone();
        if let Some(p) = n.child("rPr") {
            for s in self.chain(p.val("rStyle")) {
                if let Some(p) = s.child("rPr") {
                    self.apply_char(p, &mut c);
                }
            }
            self.apply_char(p, &mut c);
        }
        c.link = self
            .link
            .clone()
            .or_else(|| self.fields.iter().rev().find_map(|f| f.link.clone()));
        let c = Rc::new(c);
        self.run_kids(n, &c, out)
    }

    fn run_kids(&mut self, n: &'a Node, c: &Rc<Char>, out: &mut Vec<Inline>) -> Result<(), String> {
        for e in n.els() {
            let show = self.showing();
            match e.name.as_str() {
                "t" if show => {
                    out.push(Inline::Text(e.text().replace(['\n', '\r'], " "), c.clone()))
                }
                "instrText" => {
                    if let Some(f) = self.fields.last_mut() {
                        if !f.result {
                            f.code.push_str(&e.text());
                        }
                    }
                }
                "fldChar" => match e.attr("fldCharType") {
                    Some("begin") => self.field_begin(),
                    Some("separate") => self.field_separate(),
                    Some("end") => self.field_end(c, out),
                    _ => {}
                },
                _ if !show => {}
                "tab" | "ptab" => out.push(Inline::Tab(c.clone())),
                "br" => out.push(Inline::Break(match e.attr("type") {
                    Some("page") => Break::Page,
                    Some("column") => Break::Column,
                    _ => Break::Line,
                })),
                "cr" => out.push(Inline::Break(Break::Line)),
                "noBreakHyphen" => out.push(Inline::Text("\u{2011}".into(), c.clone())),
                "sym" => {
                    let code = e.attr("char").and_then(|h| u32::from_str_radix(h, 16).ok());
                    if let Some(ch) = code.and_then(char::from_u32) {
                        let mut s = (**c).clone();
                        s.font = e.attr("font").unwrap_or("Symbol").to_owned();
                        out.push(Inline::Text(ch.to_string(), Rc::new(s)));
                    }
                }
                "pgNum" => out.push(Inline::Field(Field::Page, c.clone())),
                "drawing" => self.drawing(e, out)?,
                "pict" | "object" => self.pict(e, out)?,
                "footnoteReference" | "endnoteReference" => {
                    if let Some(id) = e.attr("id") {
                        self.note(id, e.name.starts_with('e'), c, out)?;
                    }
                }
                "footnoteRef" | "endnoteRef" => {
                    if let Some(m) = self.mark.clone() {
                        let mut s = (**c).clone();
                        s.rise = 1;
                        out.push(Inline::Text(m, Rc::new(s)));
                    }
                }
                "AlternateContent" => {
                    if let Some(k) = e.child("Choice").or_else(|| e.child("Fallback")) {
                        self.run_kids(k, c, out)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn inlines(&mut self, n: &'a Node, base: &Char, out: &mut Vec<Inline>) -> Result<(), String> {
        for e in n.els() {
            match e.name.as_str() {
                "r" => self.run(e, base, out)?,
                "hyperlink" => {
                    let url = e
                        .attr("id")
                        .and_then(|id| self.rels.get(id))
                        .filter(|r| r.1)
                        .map(|r| Rc::from(r.0.as_str()));
                    let was = std::mem::replace(&mut self.link, url);
                    self.inlines(e, base, out)?;
                    self.link = was;
                }
                "fldSimple" => {
                    self.field_begin();
                    if let Some(f) = self.fields.last_mut() {
                        f.code = e.attr("instr").unwrap_or("").to_owned();
                    }
                    self.field_separate();
                    self.inlines(e, base, out)?;
                    let mut c = base.clone();
                    if let Some(p) = e.child("r").and_then(|r| r.child("rPr")) {
                        self.apply_char(p, &mut c);
                    }
                    self.field_end(&Rc::new(c), out);
                }
                // Accepted as if all tracked changes were.
                "ins" | "moveTo" | "smartTag" | "customXml" | "dir" | "bdo" | "sdtContent" => {
                    self.inlines(e, base, out)?;
                }
                "sdt" => {
                    if let Some(checkbox) =
                        e.child("sdtPr").and_then(|props| props.child("checkbox"))
                    {
                        let checked = checkbox.child("checked").is_some_and(on);
                        let size = e
                            .child("sdtContent")
                            .and_then(|content| content.child("r"))
                            .and_then(|run| run.child("rPr"))
                            .and_then(|props| props.child("sz"))
                            .and_then(|size| size.attr("val"))
                            .and_then(|size| size.parse::<f64>().ok())
                            .map(|size| size / 2.0)
                            .filter(|size| (4.0..=48.0).contains(size))
                            .unwrap_or(base.size.clamp(4.0, 48.0));
                        out.push(Inline::Drawing(Rc::new(checkbox_drawing(size, checked))));
                        self.doc.warn("Word checkbox content controls retain their checked state as printed marks.");
                    } else if let Some(c) = e.child("sdtContent") {
                        self.inlines(c, base, out)?;
                    }
                }
                "AlternateContent" => {
                    if let Some(k) = e.child("Choice").or_else(|| e.child("Fallback")) {
                        self.inlines(k, base, out)?;
                    }
                }
                "oMath" | "oMathPara" => {
                    self.doc
                        .warn("Equations are shown as plain text, without their layout.");
                    let mut c = base.clone();
                    c.font = "Cambria Math".into();
                    let mut text = String::new();
                    math(e, &mut text);
                    out.push(Inline::Text(text, Rc::new(c)));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn para(&mut self, n: &'a Node) -> Result<Para, String> {
        let (mut p, mut c) = self.base_para();
        let props = n.child("pPr");
        let id = props
            .and_then(|p| p.val("pStyle"))
            .map(str::to_owned)
            .or_else(|| self.default_para.clone());
        let mut num: Option<(String, usize)> = None;
        let take_num = |pr: &Node, num: &mut Option<(String, usize)>| {
            if let Some(np) = pr.child("numPr") {
                let lvl = np.val("ilvl").and_then(|s| s.parse().ok());
                let old = num.take();
                let id = np
                    .val("numId")
                    .map(str::to_owned)
                    .or_else(|| old.as_ref().map(|o| o.0.clone()));
                let lvl = lvl.or(old.map(|o| o.1)).unwrap_or(0usize);
                *num = id.filter(|i| i != "0").map(|i| (i, lvl.min(8)));
            }
        };
        let chain = self.chain(id.as_deref());
        for s in &chain {
            if let Some(pr) = s.child("pPr") {
                take_num(pr, &mut num);
            }
        }
        // A numbered style's level is the one tied to that style.
        if let (Some((nid, lvl)), Some(id)) = (&mut num, &id) {
            let a = self
                .nums
                .get(nid.as_str())
                .and_then(|n| n.val("abstractNumId"))
                .and_then(|a| self.abstracts.get(a));
            let tied = a.and_then(|a| {
                a.els()
                    .find(|l| l.name == "lvl" && l.val("pStyle") == Some(id))
                    .and_then(|l| l.attr("ilvl"))
                    .and_then(|s| s.parse::<usize>().ok())
            });
            if let Some(t) = tied {
                *lvl = t.min(8);
            }
        }
        let from_style = num.clone();
        if let Some(pr) = props {
            take_num(pr, &mut num);
        }
        let found = num.as_ref().and_then(|(id, lvl)| self.label(id, *lvl));
        let indent = |r: &Self, p: &mut Para| {
            if let Some(pr) = found
                .as_ref()
                .and_then(|f| f.2)
                .and_then(|l| l.child("pPr"))
            {
                r.apply_para(pr, p);
            }
        };
        // The level's indents go under the style's when the style is what
        // numbers the paragraph, and over them otherwise.
        let styled = from_style.is_some() && from_style == num;
        for s in &chain {
            if styled && s.child("pPr").is_some_and(|p| p.child("numPr").is_some()) {
                indent(self, &mut p);
            }
            if let Some(pr) = s.child("pPr") {
                self.apply_para(pr, &mut p);
            }
            if let Some(r) = s.child("rPr") {
                self.apply_char(r, &mut c);
            }
        }
        if !styled {
            indent(self, &mut p);
        }
        if num.is_none() && from_style.is_some() {
            p.left = 0.0;
            p.first = 0.0;
        }
        let mut mark = c.clone();
        if let Some(pr) = props {
            self.apply_para(pr, &mut p);
            if let Some(r) = pr.child("rPr") {
                for s in self.chain(r.val("rStyle")) {
                    if let Some(p) = s.child("rPr") {
                        self.apply_char(p, &mut mark);
                    }
                }
                self.apply_char(r, &mut mark);
            }
        }
        p.style = id.unwrap_or_default();
        if let Some((text, level, node)) = found {
            let mut lc = mark.clone();
            lc.underline = false;
            lc.hidden = false;
            if let Some(r) = node.and_then(|l| l.child("rPr")) {
                self.apply_char(r, &mut lc);
            }
            if !text.is_empty() {
                p.label = Some(Label {
                    text,
                    char: Rc::new(lc),
                    tab: level.suffix != "space" && level.suffix != "nothing",
                });
            }
        }
        p.mark = Rc::new(Char {
            hidden: false,
            ..mark
        });
        let mut runs = Vec::new();
        self.inlines(n, &c, &mut runs)?;
        p.runs = runs;
        Ok(p)
    }

    fn blocks(&mut self, n: &'a Node) -> Result<Vec<Block>, String> {
        let mut out = Vec::new();
        self.blocks_into(n, &mut out, None)?;
        Ok(out)
    }

    fn blocks_into(
        &mut self,
        n: &'a Node,
        out: &mut Vec<Block>,
        mut sections: Option<&mut Vec<Section>>,
    ) -> Result<(), String> {
        self.depth += 1;
        if self.depth > 60 {
            return Err("the document is nested too deeply".into());
        }
        for e in n.els() {
            match e.name.as_str() {
                "p" => {
                    let p = self.para(e)?;
                    let sect = e.child("pPr").and_then(|p| p.child("sectPr"));
                    let vanishes = e
                        .child("pPr")
                        .and_then(|p| p.child("rPr"))
                        .is_some_and(|r| {
                            r.child("vanish").is_some_and(on) || r.child("del").is_some()
                        })
                        && p.runs.is_empty();
                    if !vanishes {
                        out.push(Block::Para(p));
                    }
                    out.append(&mut self.boxes);
                    if let (Some(s), Some(list)) = (sect, sections.as_deref_mut()) {
                        let blocks = std::mem::take(out);
                        let s = self.section(s, blocks, list.last())?;
                        list.push(s);
                    }
                }
                "tbl" => {
                    let t = self.table(e)?;
                    out.push(Block::Table(t));
                    out.append(&mut self.boxes);
                }
                "sdt" => {
                    if let Some(c) = e.child("sdtContent") {
                        self.blocks_into(c, out, sections.as_deref_mut())?;
                    }
                }
                "ins" | "moveTo" | "customXml" | "sdtContent" => {
                    self.blocks_into(e, out, sections.as_deref_mut())?;
                }
                "AlternateContent" => {
                    if let Some(k) = e.child("Choice").or_else(|| e.child("Fallback")) {
                        self.blocks_into(k, out, sections.as_deref_mut())?;
                    }
                }
                "oMathPara" => {
                    let (mut p, c) = self.base_para();
                    self.doc
                        .warn("Equations are shown as plain text, without their layout.");
                    let mut text = String::new();
                    math(e, &mut text);
                    p.runs.push(Inline::Text(text, Rc::new(c)));
                    out.push(Block::Para(p));
                }
                "altChunk" => self
                    .doc
                    .warn("Content embedded from another file was left out."),
                "sectPr" => {
                    if let Some(list) = sections.as_deref_mut() {
                        let blocks = std::mem::take(out);
                        let s = self.section(e, blocks, list.last())?;
                        list.push(s);
                    }
                }
                _ => {}
            }
        }
        self.depth -= 1;
        Ok(())
    }

    fn table(&mut self, n: &'a Node) -> Result<Table, String> {
        let pr = n.child("tblPr");
        let id = pr
            .and_then(|p| p.val("tblStyle"))
            .map(str::to_owned)
            .or_else(|| self.default_table.clone());
        let chain = self.chain(id.as_deref());
        let mut t = Table {
            grid: n
                .child("tblGrid")
                .into_iter()
                .flat_map(Node::els)
                .filter(|g| g.name == "gridCol")
                .map(|g| length(g, "w").unwrap_or(0.0))
                .collect(),
            ..Table::default()
        };
        let mut borders = [None; 6];
        let mut pad = [0.0, 5.4, 0.0, 5.4];
        let margins = |m: Option<&Node>, pad: &mut [f64; 4]| {
            let Some(m) = m else {
                return;
            };
            for (i, [a, b]) in [
                ["top", "top"],
                ["left", "start"],
                ["bottom", "bottom"],
                ["right", "end"],
            ]
            .into_iter()
            .enumerate()
            {
                let side = m.child(a).or_else(|| m.child(b));
                if let Some(v) = side.and_then(|s| length(s, "w")) {
                    pad[i] = v;
                }
            }
        };
        let (mut rows_band, mut cols_band) = (1usize, 1usize);
        let sources = chain.iter().filter_map(|s| s.child("tblPr")).chain(pr);
        for p in sources {
            if let Some(b) = p.child("tblBorders") {
                sides(b, self, &mut borders);
            }
            margins(p.child("tblCellMar"), &mut pad);
            if let Some(i) = p.child("tblInd").and_then(|i| length(i, "w")) {
                t.indent = i;
            }
            match p.val("jc") {
                Some("center") => t.align = Align::Center,
                Some("right" | "end") => t.align = Align::Right,
                Some(_) => t.align = Align::Left,
                None => {}
            }
            let band = |k: &str| p.val(k).and_then(|s| s.parse().ok()).filter(|n| *n > 0);
            rows_band = band("tblStyleRowBandSize").unwrap_or(rows_band);
            cols_band = band("tblStyleColBandSize").unwrap_or(cols_band);
        }
        if pr.is_some_and(|p| p.child("tblpPr").is_some()) {
            self.doc
                .warn("Text does not wrap around floating tables; they are set in the text.");
        }
        // Word lines a table's text, not its border, up with the margin.
        t.indent -= pad[1];
        let look = pr.and_then(|p| p.child("tblLook"));
        let bits = look
            .and_then(|l| l.attr("val"))
            .and_then(|v| u32::from_str_radix(v, 16).ok())
            .unwrap_or(0x04a0);
        let has = |attr: &str, bit: u32| match look.and_then(|l| l.attr(attr)) {
            Some(v) => matches!(v, "1" | "true" | "on"),
            None => bits & bit != 0,
        };
        let (first_row, last_row) = (has("firstRow", 0x20), has("lastRow", 0x40));
        let (first_col, last_col) = (has("firstColumn", 0x80), has("lastColumn", 0x100));
        let (no_h, no_v) = (has("noHBand", 0x200), has("noVBand", 0x400));

        let mut rows = Vec::new();
        gather(n, "tr", &mut rows);
        let total = rows.len();
        for (ri, r) in rows.into_iter().enumerate() {
            let rp = r.child("trPr");
            if rp.is_some_and(|p| p.child("del").is_some()) {
                continue;
            }
            let flag = |k: &str| rp.and_then(|p| p.child(k)).is_some_and(on);
            let h = rp.and_then(|p| p.child("trHeight"));
            let mut row = Row {
                skip: rp
                    .and_then(|p| p.val("gridBefore"))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0usize)
                    .min(64),
                height: h.and_then(|h| length(h, "val")).unwrap_or(0.0),
                exact: h.and_then(|h| h.attr("hRule")) == Some("exact"),
                header: flag("tblHeader"),
                whole: flag("cantSplit"),
                keep_with: 0,
                cells: Vec::new(),
            };
            let mut cells = Vec::new();
            gather(r, "tc", &mut cells);
            let n_cells = cells.len();
            let mut col = row.skip;
            for (ci, c) in cells.into_iter().enumerate() {
                let cp = c.child("tcPr");
                let span = cp
                    .and_then(|p| p.val("gridSpan"))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1usize)
                    .clamp(1, 64);
                // Which parts of the table style apply, weakest first.
                let mut kinds = Vec::new();
                let body_r = ri.saturating_sub(usize::from(first_row));
                let body_c = ci.saturating_sub(usize::from(first_col));
                let (top, foot) = (first_row && ri == 0, last_row && ri + 1 == total);
                let (lead, tail) = (first_col && ci == 0, last_col && ci + 1 == n_cells);
                if !no_v && !lead && !tail {
                    kinds.push(if (body_c / cols_band) % 2 == 0 {
                        "band1Vert"
                    } else {
                        "band2Vert"
                    });
                }
                if !no_h && !top && !foot {
                    kinds.push(if (body_r / rows_band) % 2 == 0 {
                        "band1Horz"
                    } else {
                        "band2Horz"
                    });
                }
                if tail {
                    kinds.push("lastCol");
                }
                if lead {
                    kinds.push("firstCol");
                }
                if foot {
                    kinds.push("lastRow");
                }
                if top {
                    kinds.push("firstRow");
                }
                let parts: Vec<&'a Node> = kinds
                    .iter()
                    .flat_map(|k| {
                        chain.iter().filter_map(move |s| {
                            s.els()
                                .find(|x| x.name == "tblStylePr" && x.attr("type") == Some(k))
                        })
                    })
                    .collect();
                let mut b: Borders = [
                    borders[if ri == 0 { 0 } else { 4 }],
                    borders[if ci == 0 { 1 } else { 5 }],
                    borders[if ri + 1 == total { 2 } else { 4 }],
                    borders[if ci + 1 == n_cells { 3 } else { 5 }],
                ]
                .map(Option::flatten);
                let mut shade = None;
                let mut valign = VAlign::Top;
                let mut cell_pad = pad;
                let mut apply = |r: &Self, p: &Node, inner: bool| {
                    if let Some(x) = p.child("tcBorders") {
                        let mut s = [None; 6];
                        sides(x, r, &mut s);
                        if inner && s[4].is_some() && ri > 0 {
                            s[0] = s[0].or(s[4]);
                        }
                        for (to, from) in b.iter_mut().zip(s) {
                            if let Some(v) = from {
                                *to = v;
                            }
                        }
                    }
                    if let Some(s) = r.shade(p.child("shd")) {
                        shade = s;
                    }
                    match p.val("vAlign") {
                        Some("center") => valign = VAlign::Middle,
                        Some("bottom") => valign = VAlign::Bottom,
                        Some(_) => valign = VAlign::Top,
                        None => {}
                    }
                    margins(p.child("tcMar"), &mut cell_pad);
                };
                for s in &chain {
                    if let Some(p) = s.child("tcPr") {
                        apply(self, p, false);
                    }
                }
                for s in &parts {
                    if let Some(p) = s.child("tcPr") {
                        apply(self, p, true);
                    }
                }
                if let Some(p) = cp {
                    apply(self, p, false);
                }
                let merge = match cp.and_then(|p| p.child("vMerge")) {
                    Some(m) if m.attr("val") == Some("restart") => Merge::Start,
                    Some(_) => Merge::Continue,
                    None => Merge::None,
                };
                if cp.is_some_and(|p| {
                    p.child("textDirection")
                        .is_some_and(|d| !matches!(d.attr("val"), Some("lrTb" | "lr")))
                }) {
                    self.doc
                        .warn("Sideways text in a table cell is set upright.");
                }
                let saved = self.table_props.clone();
                self.table_props.extend(chain.iter());
                self.table_props.extend(parts);
                let blocks = self.blocks(c)?;
                self.table_props = saved;
                row.cells.push(Cell {
                    diagonals: [None, None],
                    blocks,
                    span,
                    merge,
                    borders: b,
                    shade,
                    pad: cell_pad,
                    valign,
                });
                col += span;
            }
            let _ = col;
            t.rows.push(row);
        }
        Ok(t)
    }

    fn banner(&mut self, id: &str) -> Result<Option<Banner>, String> {
        let Some((part, false)) = self.rels.get(id).cloned() else {
            return Ok(None);
        };
        let Some(root) = self.banners.get(&part).copied() else {
            return Ok(None);
        };
        let saved = std::mem::replace(&mut self.rels, rels(self.zip, &part)?);
        let name = std::mem::replace(&mut self.part, part);
        let blocks = self.blocks(root)?;
        self.part = name;
        self.rels = saved;
        Ok(Some(Banner { blocks }))
    }

    fn section(
        &mut self,
        n: &'a Node,
        blocks: Vec<Block>,
        last: Option<&Section>,
    ) -> Result<Section, String> {
        let mut s = Section {
            blocks,
            ..Section::default()
        };
        if let Some(l) = last {
            s.headers = l.headers.clone();
            s.footers = l.footers.clone();
        }
        if let Some(p) = n.child("pgSz") {
            s.width = length(p, "w").unwrap_or(612.0).clamp(36.0, 14_400.0);
            s.height = length(p, "h").unwrap_or(792.0).clamp(36.0, 14_400.0);
        }
        if let Some(m) = n.child("pgMar") {
            let get = |k: &str| length(m, k).unwrap_or(72.0).abs();
            s.margin = [get("top"), get("left"), get("bottom"), get("right")];
            s.margin[1] += length(m, "gutter").unwrap_or(0.0);
            s.header_at = length(m, "header").unwrap_or(36.0);
            s.footer_at = length(m, "footer").unwrap_or(36.0);
            if s.margin[0] + s.margin[2] > s.height - 20.0 {
                s.margin[0] = 36.0f64.min(s.height / 4.0);
                s.margin[2] = s.margin[0];
            }
        }
        if let Some(c) = n.child("cols") {
            s.columns = c
                .attr("num")
                .and_then(|v| v.parse().ok())
                .unwrap_or(1usize)
                .clamp(1, 45);
            s.column_gap = length(c, "space").unwrap_or(36.0);
            if c.attr("equalWidth")
                .is_some_and(|v| v == "0" || v == "false")
                && s.columns > 1
            {
                self.doc.warn("Columns of different widths are made equal.");
            }
        }
        s.continuous = n.val("type") == Some("continuous");
        s.title_page = n.child("titlePg").is_some_and(on);
        s.first_number = n
            .child("pgNumType")
            .and_then(|p| p.attr("start"))
            .and_then(|v| v.parse().ok());
        if n.child("pgBorders").is_some() {
            self.doc.warn("Page borders were left out.");
        }
        for e in n.els() {
            let head = e.name == "headerReference";
            if !head && e.name != "footerReference" {
                continue;
            }
            let i = match e.attr("type") {
                Some("first") => 1,
                Some("even") => 2,
                _ => 0,
            };
            if let Some(id) = e.attr("id") {
                let b = self.banner(id)?;
                if head {
                    s.headers[i] = b;
                } else {
                    s.footers[i] = b;
                }
            }
        }
        Ok(s)
    }
}

fn count(n: &Node, name: &str) -> usize {
    n.els()
        .map(|e| usize::from(e.name == name) + count(e, name))
        .sum()
}

/// Rows or cells, through the wrappers that may come between.
fn gather<'a>(n: &'a Node, name: &str, out: &mut Vec<&'a Node>) {
    for e in n.els() {
        if e.name == name {
            out.push(e);
        } else if matches!(e.name.as_str(), "sdt" | "sdtContent" | "customXml" | "ins") {
            gather(e, name, out);
        }
    }
}

/// The parts that hold the headers and footers.
fn references<'a>(n: &'a Node, out: &mut Vec<&'a str>) {
    for e in n.els() {
        if matches!(e.name.as_str(), "headerReference" | "footerReference") {
            out.extend(e.attr("id"));
        }
        references(e, out);
    }
}

/// An equation in one line: fractions and roots keep their meaning.
fn math(n: &Node, out: &mut String) {
    for e in n.els() {
        let part = |k: &str, out: &mut String| {
            if let Some(c) = e.child(k) {
                math(c, out);
            }
        };
        match e.name.as_str() {
            "t" => out.push_str(&e.text()),
            "f" => {
                out.push('(');
                part("num", out);
                out.push_str(")/(");
                part("den", out);
                out.push(')');
            }
            "rad" => {
                part("deg", out);
                out.push_str("\u{221a}(");
                part("e", out);
                out.push(')');
            }
            "sSup" => {
                part("e", out);
                out.push_str("^(");
                part("sup", out);
                out.push(')');
            }
            "sSub" => {
                part("e", out);
                out.push_str("_(");
                part("sub", out);
                out.push(')');
            }
            "nary" => {
                let sign = e
                    .child("naryPr")
                    .and_then(|p| p.val("chr"))
                    .unwrap_or("\u{222b}");
                out.push_str(sign);
                out.push_str("_(");
                part("sub", out);
                out.push_str(")^(");
                part("sup", out);
                out.push_str(") ");
                part("e", out);
            }
            "d" => {
                let p = e.child("dPr");
                out.push_str(p.and_then(|p| p.val("begChr")).unwrap_or("("));
                math(e, out);
                out.push_str(p.and_then(|p| p.val("endChr")).unwrap_or(")"));
            }
            _ => math(e, out),
        }
    }
}

fn ordinal(n: usize, format: &str) -> String {
    match format {
        "upperRoman" => number(n, 1),
        "lowerRoman" => number(n, 2),
        "upperLetter" => number(n, 3),
        "lowerLetter" => number(n, 4),
        "decimalZero" => format!("{n:02}"),
        "ordinal" => {
            let end = match (n % 10, n % 100) {
                (_, 11..=13) => "th",
                (1, _) => "st",
                (2, _) => "nd",
                (3, _) => "rd",
                _ => "th",
            };
            format!("{n}{end}")
        }
        "none" | "bullet" => String::new(),
        _ => n.to_string(),
    }
}

pub fn read(zip: &Zip) -> Result<Doc, String> {
    let part = related(zip, "", "officeDocument")?.unwrap_or_else(|| "word/document.xml".into());
    let root = zip
        .xml(&part)?
        .ok_or("the document has no text part; it may not be a Word file")?;
    let body = root.child("body").ok_or("the document has no body")?;
    let get = |kind: &str| -> Result<Option<Node>, String> {
        match related(zip, &part, kind)? {
            Some(p) => zip.xml(&p),
            None => Ok(None),
        }
    };
    let styles = get("styles")?.unwrap_or_default();
    let numbering = get("numbering")?.unwrap_or_default();
    let settings = get("settings")?.unwrap_or_default();
    let theme = get("theme")?.unwrap_or_default();
    let footnotes = get("footnotes")?;
    let endnotes = get("endnotes")?;

    let main_rels = rels(zip, &part)?;
    let mut ids = Vec::new();
    references(body, &mut ids);
    let mut banners = HashMap::new();
    for id in ids {
        if let Some((p, false)) = main_rels.get(id) {
            if let Some(n) = zip.xml(p)? {
                banners.insert(p.clone(), n);
            }
        }
    }
    let mut r = Reader {
        zip,
        styles: HashMap::new(),
        default_para: None,
        default_table: None,
        defaults: styles.child("docDefaults"),
        nums: HashMap::new(),
        abstracts: HashMap::new(),
        counters: HashMap::new(),
        theme_fonts: HashMap::new(),
        theme_colors: HashMap::new(),
        images: HashMap::new(),
        banners: banners.iter().map(|(k, v)| (k.clone(), v)).collect(),
        rels: main_rels,
        part: part.clone(),
        doc: Doc {
            default_tab: 36.0,
            ..Doc::default()
        },
        footnotes: HashMap::new(),
        endnotes: endnotes.as_ref(),
        footnote_root: footnotes.as_ref(),
        end_blocks: Vec::new(),
        note_count: 0,
        end_count: 0,
        fields: Vec::new(),
        link: None,
        boxes: Vec::new(),
        table_props: Vec::new(),
        depth: 0,
        mark: None,
    };
    for s in styles.els().filter(|n| n.name == "style") {
        let Some(id) = s.attr("styleId") else {
            continue;
        };
        if matches!(s.attr("default"), Some("1" | "true")) {
            match s.attr("type") {
                Some("paragraph") => r.default_para = Some(id.to_owned()),
                Some("table") => r.default_table = Some(id.to_owned()),
                _ => {}
            }
        }
        r.styles.insert(
            id.to_owned(),
            Style {
                node: s,
                based: s.val("basedOn").map(str::to_owned),
            },
        );
    }
    for n in numbering.els() {
        match n.name.as_str() {
            "num" => {
                if let Some(id) = n.attr("numId") {
                    r.nums.insert(id.to_owned(), n);
                }
            }
            "abstractNum" => {
                if let Some(id) = n.attr("abstractNumId") {
                    r.abstracts.insert(id.to_owned(), n);
                }
            }
            _ => {}
        }
    }
    for (key, tag) in [("major", "majorFont"), ("minor", "minorFont")] {
        if let Some(f) = theme
            .find(tag)
            .and_then(|m| m.child("latin"))
            .and_then(|l| l.attr("typeface"))
            .filter(|f| !f.is_empty())
        {
            r.theme_fonts.insert(key.into(), f.to_owned());
        }
    }
    for c in theme.find("clrScheme").into_iter().flat_map(Node::els) {
        let v = c
            .els()
            .next()
            .and_then(|v| v.attr("lastClr").or_else(|| v.attr("val")))
            .and_then(rgb);
        if let Some(v) = v {
            r.theme_colors.insert(c.name.clone(), v);
        }
    }
    if let Some(t) = settings
        .child("defaultTabStop")
        .and_then(|t| length(t, "val"))
    {
        r.doc.default_tab = t;
    }
    r.doc.add_space = settings
        .child("compat")
        .and_then(|c| c.child("doNotUseHTMLParagraphAutoSpacing"))
        .is_some_and(on);
    r.doc.even_odd = settings.child("evenAndOddHeaders").is_some_and(on);
    if let Some(core) = zip.xml("docProps/core.xml")? {
        r.doc.title = core.child("title").map(Node::text).unwrap_or_default();
        for (source, target) in [
            ("creator", "Author"),
            ("subject", "Subject"),
            ("keywords", "Keywords"),
            ("revision", "Revision"),
        ] {
            if let Some(value) = core.child(source).map(Node::text) {
                r.doc.info.insert(target.into(), value);
            }
        }
    }
    if let Some(custom) = zip.xml("docProps/custom.xml")? {
        for property in custom
            .els()
            .filter(|node| node.name == "property")
            .take(128)
        {
            let Some(name) = property.attr("name") else {
                continue;
            };
            if name.is_empty()
                || name.len() > 127
                || name.trim() != name
                || name.chars().any(char::is_control)
                || matches!(
                    name.to_ascii_lowercase().as_str(),
                    "title"
                        | "producer"
                        | "author"
                        | "subject"
                        | "keywords"
                        | "revision"
                        | "creationdate"
                        | "moddate"
                        | "trapped"
                )
                || r.doc.info.keys().any(|key| key.eq_ignore_ascii_case(name))
            {
                continue;
            }
            if let Some(value) = property
                .els()
                .find(|child| matches!(child.name.as_str(), "lpwstr" | "lpstr" | "i4" | "int"))
            {
                r.doc.info.insert(name.into(), value.text());
            }
        }
    }
    if zip.has("word/vbaProject.bin") {
        r.doc.warn("The document's macros were ignored.");
    }

    let mut sections = Vec::new();
    let mut blocks = Vec::new();
    r.blocks_into(body, &mut blocks, Some(&mut sections))?;
    if !blocks.is_empty() || sections.is_empty() {
        sections.push(Section {
            blocks,
            ..Section::default()
        });
    }
    if let Some(l) = sections.last_mut() {
        l.blocks.append(&mut r.end_blocks);
    }
    let mut doc = r.doc;
    doc.sections = sections;
    Ok(doc)
}
