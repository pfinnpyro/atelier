//! Reads OpenDocument text (.odt).

use std::collections::HashMap;
use std::rc::Rc;

use crate::model::*;
use crate::xml::{Kid, Node};
use crate::zip::Zip;

struct Reader<'a> {
    zip: &'a Zip<'a>,
    /// Styles by family and name.
    styles: HashMap<(String, String), &'a Node>,
    defaults: HashMap<String, &'a Node>,
    lists: HashMap<String, &'a Node>,
    fonts: HashMap<String, String>,
    masters: HashMap<String, &'a Node>,
    layouts: HashMap<String, &'a Node>,
    counts: HashMap<String, Vec<usize>>,
    images: HashMap<String, Option<Rc<[u8]>>>,
    doc: Doc,
    after: Vec<Block>,
    ends: Vec<Block>,
    marks: (usize, usize),
    mark: Option<String>,
    sections: Vec<Section>,
    master: String,
    depth: usize,
    top: bool,
    /// Table cells made so far: repeat counts multiply, and a few bytes can
    /// ask for millions of them.
    cells: usize,
}

/// More table cells than this in one document are left out.
const MAX_CELLS: usize = 100_000;

fn length(s: &str) -> Option<f64> {
    let s = s.trim();
    for (unit, k) in [
        ("cm", 72.0 / 2.54),
        ("mm", 7.2 / 2.54),
        ("in", 72.0),
        ("pt", 1.0),
        ("pc", 12.0),
        ("px", 0.75),
    ] {
        if let Some(v) = s.strip_suffix(unit) {
            return v
                .trim()
                .parse::<f64>()
                .ok()
                .map(|v| v * k)
                .filter(|v| v.abs() < 1e5);
        }
    }
    None
}

fn size(n: &Node, attr: &str) -> Option<f64> {
    n.attr(attr).and_then(length)
}

fn border(s: &str) -> Option<Border> {
    if s == "none" || s == "hidden" {
        return None;
    }
    let mut b = Border {
        style: BorderStyle::Solid,
        width: 0.5,
        color: [0; 3],
        space: 0.0,
    };
    for part in s.split_whitespace() {
        if let Some(w) = length(part) {
            b.width = w.clamp(0.1, 20.0);
        } else if let Some(c) = rgb(part) {
            b.color = c;
        }
    }
    Some(b)
}

fn borders(p: &Node, to: &mut Borders) {
    if let Some(b) = p.attr("border") {
        *to = [border(b); 4];
    }
    for (i, k) in ["border-top", "border-left", "border-bottom", "border-right"]
        .into_iter()
        .enumerate()
    {
        if let Some(b) = p.attr(k) {
            to[i] = border(b);
        }
    }
}

fn four(p: &Node, name: &str, to: &mut [f64; 4]) {
    if let Some(v) = size(p, name) {
        *to = [v; 4];
    }
    for (i, side) in ["top", "left", "bottom", "right"].into_iter().enumerate() {
        if let Some(v) = size(p, &format!("{name}-{side}")) {
            to[i] = v;
        }
    }
}

impl<'a> Reader<'a> {
    fn chain(&self, family: &str, name: Option<&str>) -> Vec<&'a Node> {
        let mut out = Vec::new();
        let mut name = name.map(str::to_owned);
        while let Some(n) = name
            .take()
            .and_then(|n| self.styles.get(&(family.to_owned(), n)))
        {
            out.push(*n);
            if out.len() > 32 {
                break;
            }
            name = n.attr("parent-style-name").map(str::to_owned);
        }
        out.extend(self.defaults.get(family));
        out.reverse();
        out
    }

    fn apply_char(&self, p: &Node, c: &mut Char) {
        if let Some(f) = p.attr("font-name") {
            c.font = self.fonts.get(f).cloned().unwrap_or_else(|| f.to_owned());
        } else if let Some(f) = p.attr("font-family") {
            c.font = f
                .split(',')
                .next()
                .unwrap_or(f)
                .trim()
                .trim_matches(['"', '\''])
                .to_owned();
        }
        if let Some(s) = p.attr("font-size") {
            match s.strip_suffix('%').and_then(|v| v.parse::<f64>().ok()) {
                Some(v) => c.size = (c.size * v / 100.0).clamp(1.0, 1000.0),
                None => c.size = length(s).unwrap_or(c.size).clamp(1.0, 1000.0),
            }
        }
        if let Some(w) = p.attr("font-weight") {
            c.bold = w == "bold" || w.parse::<u32>().is_ok_and(|w| w >= 600);
        }
        if let Some(s) = p.attr("font-style") {
            c.italic = s != "normal";
        }
        if let Some(u) = p.attr("text-underline-style") {
            c.underline = u != "none";
        }
        if let Some(u) = p
            .attr("text-line-through-style")
            .or_else(|| p.attr("text-line-through-type"))
        {
            c.strike = u != "none";
        }
        if p.attr("use-window-font-color") == Some("true") {
            c.color = None;
        }
        if let Some(v) = p.attr("color") {
            c.color = rgb(v);
        }
        if let Some(v) = p.attr("background-color") {
            c.back = rgb(v);
        }
        if let Some(v) = p.attr("text-position") {
            c.rise = match v.split_whitespace().next().unwrap_or("") {
                "super" => 1,
                "sub" => -1,
                v => match v.trim_end_matches('%').parse::<f64>() {
                    Ok(v) if v > 0.0 => 1,
                    Ok(v) if v < 0.0 => -1,
                    _ => 0,
                },
            };
        }
        if let Some(v) = p.attr("text-transform") {
            c.caps = v == "uppercase";
        }
        if let Some(v) = p.attr("font-variant") {
            c.small_caps = v == "small-caps";
        }
        if let Some(v) = p.attr("display") {
            c.hidden = v == "none";
        }
        if let Some(v) = p.attr("letter-spacing") {
            c.spacing = length(v).unwrap_or(0.0);
        }
    }

    fn apply_para(&self, p: &Node, to: &mut Para) {
        if let Some(a) = p.attr("text-align") {
            to.align = match a {
                "center" => Align::Center,
                "end" | "right" => Align::Right,
                "justify" => Align::Justify,
                _ => Align::Left,
            };
        }
        let mut m = [to.before, to.left, to.after, to.right];
        four(p, "margin", &mut m);
        [to.before, to.left, to.after, to.right] = m;
        if let Some(v) = size(p, "text-indent") {
            to.first = v;
        }
        if let Some(l) = p.attr("line-height") {
            if let Some(v) = l.strip_suffix('%').and_then(|v| v.parse::<f64>().ok()) {
                to.leading = Leading::Multiple((v / 100.0).clamp(0.06, 132.0));
            } else if let Some(v) = length(l) {
                to.leading = Leading::Exact(v.max(0.5));
            } else {
                to.leading = Leading::Multiple(1.0);
            }
        }
        if let Some(v) = size(p, "line-height-at-least") {
            to.leading = Leading::AtLeast(v);
        }
        if let Some(v) = p.attr("keep-with-next") {
            to.keep_next = v == "always";
        }
        if let Some(v) = p.attr("keep-together") {
            to.keep_lines = v == "always";
        }
        if let Some(v) = p.attr("break-before") {
            to.page_break = v == "page";
        }
        if let Some(v) = p.attr("widows").and_then(|v| v.parse::<u32>().ok()) {
            to.widow = v > 1;
        }
        if let Some(v) = p.attr("contextual-spacing") {
            to.contextual = v == "true";
        }
        borders(p, &mut to.borders);
        let mut pad = [0.0; 4];
        four(p, "padding", &mut pad);
        for (b, s) in to.borders.iter_mut().zip(pad) {
            if let Some(b) = b {
                b.space = b.space.max(s);
            }
        }
        if let Some(v) = p.attr("background-color") {
            to.shade = rgb(v);
        }
        if let Some(t) = p.child("tab-stops") {
            to.tabs = t
                .els()
                .filter_map(|t| {
                    Some(Tab {
                        at: size(t, "position")?,
                        kind: match t.attr("type") {
                            Some("center") => TabKind::Center,
                            Some("right") => TabKind::Right,
                            Some("char") => TabKind::Decimal,
                            _ => TabKind::Left,
                        },
                        leader: match t.attr("leader-style") {
                            None | Some("none") => None,
                            Some("dotted") => Some('.'),
                            Some("dash") => Some('-'),
                            Some(_) => Some('_'),
                        },
                    })
                })
                .collect();
        }
    }

    fn image(&mut self, href: &str) -> Option<Rc<[u8]>> {
        let name = href.trim_start_matches("./").to_owned();
        if name.contains("://") || name.starts_with("../") || name.starts_with('/') {
            self.doc
                .warn("A picture linked from outside the document was not loaded.");
            return None;
        }
        if let Some(hit) = self.images.get(&name) {
            return hit.clone();
        }
        let data = self.zip.get(&name).ok().flatten().map(Rc::from);
        self.images.insert(name, data.clone());
        data
    }

    fn frame(&mut self, n: &'a Node, out: &mut Vec<Inline>) -> Result<(), String> {
        let width = size(n, "width").unwrap_or(72.0);
        let height = size(n, "height").unwrap_or(72.0);
        for e in n.els() {
            match e.name.as_str() {
                "image" => {
                    if let Some(data) = e.attr("href").and_then(|h| self.image(h)) {
                        let anchor = n.attr("anchor-type").unwrap_or("as-char");
                        if anchor != "as-char" {
                            self.doc.warn(
                                "Text does not wrap around floating pictures; they are set in the text.",
                            );
                        }
                        out.push(Inline::Image(Image {
                            data,
                            width,
                            height,
                            place: None,
                        }));
                    }
                    // The images after the first are the same one again.
                    return Ok(());
                }
                "text-box" => {
                    self.doc.warn(
                        "Text boxes are set in the text, after the paragraph they belong to.",
                    );
                    let b = self.inner(e)?;
                    self.after.extend(b);
                    return Ok(());
                }
                "object" | "object-ole" => self
                    .doc
                    .warn("An embedded object is shown by its picture, if it has one."),
                _ => {}
            }
        }
        Ok(())
    }

    /// Blocks away from the main text: cells, notes, boxes, headers.
    fn inner(&mut self, n: &'a Node) -> Result<Vec<Block>, String> {
        let top = std::mem::replace(&mut self.top, false);
        let after = std::mem::take(&mut self.after);
        let mut out = Vec::new();
        self.blocks(n, &mut out)?;
        self.after = after;
        self.top = top;
        Ok(out)
    }

    fn inlines(&mut self, n: &'a Node, c: &Char, out: &mut Vec<Inline>) -> Result<(), String> {
        self.depth += 1;
        if self.depth > 150 {
            return Err("the document is nested too deeply".into());
        }
        let rc = Rc::new(c.clone());
        for k in &n.kids {
            let e = match k {
                Kid::Text(t) => {
                    // Runs of white space are one space.
                    let mut s = String::with_capacity(t.len());
                    let mut space = matches!(
                        out.last(),
                        Some(Inline::Text(p, _)) if p.ends_with(' ')
                    ) || out.is_empty();
                    for ch in t.chars() {
                        let white = matches!(ch, ' ' | '\t' | '\n' | '\r');
                        if white && space {
                            continue;
                        }
                        space = white;
                        s.push(if white { ' ' } else { ch });
                    }
                    if !s.is_empty() {
                        out.push(Inline::Text(s, rc.clone()));
                    }
                    continue;
                }
                Kid::El(e) => e,
            };
            match e.name.as_str() {
                "span" => {
                    let mut c = c.clone();
                    for s in self.chain("text", e.attr("style-name")) {
                        if let Some(p) = s.child("text-properties") {
                            self.apply_char(p, &mut c);
                        }
                    }
                    self.inlines(e, &c, out)?;
                }
                "a" => {
                    let mut c = c.clone();
                    c.link = e.attr("href").filter(|h| !h.starts_with('#')).map(Rc::from);
                    for s in self.chain("text", e.attr("style-name")) {
                        if let Some(p) = s.child("text-properties") {
                            self.apply_char(p, &mut c);
                        }
                    }
                    self.inlines(e, &c, out)?;
                }
                "s" => {
                    let n = e.attr("c").and_then(|v| v.parse().ok()).unwrap_or(1usize);
                    out.push(Inline::Text(" ".repeat(n.min(1000)), rc.clone()));
                }
                "tab" => out.push(Inline::Tab(rc.clone())),
                "line-break" => out.push(Inline::Break(Break::Line)),
                "page-number" => out.push(Inline::Field(Field::Page, rc.clone())),
                "page-count" => out.push(Inline::Field(Field::Pages, rc.clone())),
                "frame" => self.frame(e, out)?,
                "note" => {
                    let end = e.attr("note-class") == Some("endnote");
                    let mark = e
                        .child("note-citation")
                        .map(Node::text)
                        .filter(|t| !t.is_empty());
                    let count = if end {
                        &mut self.marks.1
                    } else {
                        &mut self.marks.0
                    };
                    *count += 1;
                    let mark = mark.unwrap_or_else(|| count.to_string());
                    if let Some(b) = e.child("note-body") {
                        let was = self.mark.replace(mark.clone());
                        let blocks = self.inner(b)?;
                        self.mark = was;
                        if end {
                            self.ends.extend(blocks);
                            let mut s = c.clone();
                            s.rise = 1;
                            out.push(Inline::Text(mark, Rc::new(s)));
                        } else {
                            let i = self.doc.notes.len();
                            self.doc.notes.push(blocks);
                            out.push(Inline::Note(mark, i, rc.clone()));
                        }
                    }
                }
                "annotation"
                | "annotation-end"
                | "tracked-changes"
                | "bookmark"
                | "bookmark-start"
                | "bookmark-end"
                | "soft-page-break"
                | "change"
                | "change-start"
                | "change-end"
                | "toc-mark"
                | "alphabetical-index-mark"
                | "script"
                | "ruby-text" => {}
                "custom-shape" | "line" | "rect" | "ellipse" | "g" | "polyline" | "path" => {
                    self.doc
                        .warn("Drawn shapes were left out; the text in them is kept in line.");
                    let b = self.inner(e)?;
                    self.after.extend(b);
                }
                // Fields show the text saved in them.
                _ => self.inlines(e, c, out)?,
            }
        }
        self.depth -= 1;
        Ok(())
    }

    fn para(&mut self, n: &'a Node, list: Option<&(String, usize, bool)>) -> Result<Para, String> {
        let mut p = Para {
            style: n.attr("style-name").unwrap_or("").to_owned(),
            ..Para::default()
        };
        let mut c = Char::default();
        let chain = self.chain("paragraph", n.attr("style-name"));
        if let Some(d) = chain
            .iter()
            .rev()
            .find(|s| s.attr("parent-style-name").is_some())
            .and_then(|s| s.attr("parent-style-name"))
        {
            if n.attr("style-name").is_some_and(|s| s.starts_with('P')) {
                p.style = d.to_owned();
            }
        }
        // The list level's indents stand under the paragraph's own.
        let level = list.and_then(|(name, depth, _)| self.level(name, *depth));
        let (mut tab, mut lc) = (true, None);
        for s in &chain {
            if let Some(x) = s.child("text-properties") {
                self.apply_char(x, &mut c);
            }
        }
        for s in &chain {
            if let Some(x) = s.child("paragraph-properties") {
                self.apply_para(x, &mut p);
            }
        }
        if let Some(l) = level {
            if let Some(x) = l
                .child("list-level-properties")
                .and_then(|x| x.child("list-level-label-alignment").or(Some(x)))
            {
                tab = !matches!(x.attr("label-followed-by"), Some("space" | "nothing"));
                let own = n
                    .attr("style-name")
                    .and_then(|s| self.styles.get(&("paragraph".to_owned(), s.to_owned())))
                    .and_then(|s| s.child("paragraph-properties"));
                let has = |k: &str| own.is_some_and(|o| o.attr(k).is_some());
                if !has("margin-left") {
                    if let Some(v) = size(x, "margin-left").or_else(|| {
                        Some(
                            size(x, "space-before").unwrap_or(0.0)
                                + size(x, "min-label-width").unwrap_or(0.0),
                        )
                    }) {
                        p.left = v;
                    }
                }
                if !has("text-indent") {
                    if let Some(v) =
                        size(x, "text-indent").or_else(|| size(x, "min-label-width").map(|v| -v))
                    {
                        p.first = v;
                    }
                }
            }
            let mut k = c.clone();
            if let Some(x) = l.child("text-properties") {
                self.apply_char(x, &mut k);
            }
            for s in self.chain("text", l.attr("style-name")) {
                if let Some(x) = s.child("text-properties") {
                    self.apply_char(x, &mut k);
                }
            }
            k.underline = false;
            lc = Some(Rc::new(k));
        }
        if let (Some((name, depth, true)), Some(char)) = (list, lc) {
            let text = self.label(name, *depth);
            if !text.is_empty() {
                p.label = Some(Label { text, char, tab });
            }
        }
        p.mark = Rc::new(Char {
            hidden: false,
            ..c.clone()
        });
        let mut runs = Vec::new();
        if let Some(m) = self.mark.take() {
            let mut s = c.clone();
            s.rise = 1;
            runs.push(Inline::Text(format!("{m} "), Rc::new(s)));
        }
        self.inlines(n, &c, &mut runs)?;
        p.runs = runs;
        Ok(p)
    }

    fn level(&self, name: &str, depth: usize) -> Option<&'a Node> {
        let want = depth.to_string();
        self.lists
            .get(name)?
            .els()
            .find(|l| l.attr("level") == Some(&want))
    }

    fn label(&mut self, name: &str, depth: usize) -> String {
        let Some(l) = self.level(name, depth) else {
            return String::new();
        };
        if l.name != "list-level-style-number" {
            return l.attr("bullet-char").unwrap_or("").to_owned();
        }
        let start = |r: &Self, d: usize| {
            r.level(name, d)
                .and_then(|l| l.attr("start-value"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(1usize)
        };
        let mut counts = self.counts.remove(name).unwrap_or_default();
        while counts.len() < depth {
            let d = counts.len() + 1;
            counts.push(start(self, d) - usize::from(start(self, d) > 0));
        }
        counts.truncate(depth);
        counts[depth - 1] += 1;
        let show = l
            .attr("display-levels")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1usize)
            .clamp(1, depth);
        let parts: Vec<String> = (depth - show + 1..=depth)
            .filter_map(|d| {
                let f = self.level(name, d)?.attr("num-format").unwrap_or("1");
                let n = counts[d - 1].max(usize::from(d < depth));
                Some(match f {
                    "I" => number(n, 1),
                    "i" => number(n, 2),
                    "A" => number(n, 3),
                    "a" => number(n, 4),
                    "" => return None,
                    _ => n.to_string(),
                })
            })
            .collect();
        self.counts.insert(name.to_owned(), counts);
        if parts.is_empty() {
            return String::new();
        }
        format!(
            "{}{}{}",
            l.attr("num-prefix").unwrap_or(""),
            parts.join("."),
            l.attr("num-suffix").unwrap_or("")
        )
    }

    fn list(
        &mut self,
        n: &'a Node,
        outer: Option<&str>,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<(), String> {
        if depth > 150 {
            return Err("the document's lists are nested too deeply".into());
        }
        // List styles have ten levels; deeper items are drawn at the tenth,
        // as LibreOffice draws them.
        let level = depth.min(10);
        let name = n.attr("style-name").or(outer).unwrap_or("").to_owned();
        let goes_on =
            n.attr("continue-numbering") == Some("true") || n.attr("continue-list").is_some();
        if depth == 1 && !goes_on {
            self.counts.remove(&name);
        }
        for item in n.els() {
            if item.name != "list-item" && item.name != "list-header" {
                continue;
            }
            if let Some(v) = item
                .attr("start-value")
                .and_then(|v| v.parse::<usize>().ok())
            {
                let counts = self.counts.entry(name.clone()).or_default();
                counts.resize(level, 0);
                counts[level - 1] = v.saturating_sub(1);
            }
            let mut first = item.name == "list-item";
            for e in item.els() {
                match e.name.as_str() {
                    "p" | "h" => {
                        let p = self.para(e, Some(&(name.clone(), level, first)))?;
                        first = false;
                        out.push(Block::Para(p));
                        out.append(&mut self.after);
                    }
                    "list" => self.list(e, Some(&name), depth + 1, out)?,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// A paragraph whose style names a master page starts a new section.
    fn turn(&mut self, n: &'a Node, out: &mut Vec<Block>) -> Result<(), String> {
        if !self.top {
            return Ok(());
        }
        let family = if n.name == "table" {
            "table"
        } else {
            "paragraph"
        };
        let name = n
            .attr("style-name")
            .and_then(|s| self.styles.get(&(family.to_owned(), s.to_owned())))
            .and_then(|s| s.attr("master-page-name"))
            .filter(|m| !m.is_empty());
        if let Some(m) = name {
            if out.is_empty() && self.sections.is_empty() {
                self.master = m.to_owned();
            } else {
                let blocks = std::mem::take(out);
                let s = self.section(blocks)?;
                self.sections.push(s);
                self.master = m.to_owned();
            }
        }
        Ok(())
    }

    fn blocks(&mut self, n: &'a Node, out: &mut Vec<Block>) -> Result<(), String> {
        self.depth += 1;
        if self.depth > 150 {
            return Err("the document is nested too deeply".into());
        }
        for e in n.els() {
            match e.name.as_str() {
                "p" | "h" => {
                    self.turn(e, out)?;
                    let outline = (e.name == "h")
                        .then(|| {
                            let d = e
                                .attr("outline-level")
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(1usize);
                            (String::from("\u{1}outline"), d.clamp(1, 10), true)
                        })
                        .filter(|(n, d, _)| {
                            self.level(n, *d).is_some_and(|l| {
                                l.attr("num-format").is_some_and(|f| !f.is_empty())
                            })
                        });
                    let p = self.para(e, outline.as_ref())?;
                    out.push(Block::Para(p));
                    out.append(&mut self.after);
                    let broke = self
                        .chain("paragraph", e.attr("style-name"))
                        .iter()
                        .filter_map(|s| s.child("paragraph-properties"))
                        .filter_map(|p| p.attr("break-after"))
                        .next_back()
                        == Some("page");
                    if broke {
                        out.push(Block::Para(Para {
                            runs: vec![Inline::Break(Break::Page)],
                            ..Para::default()
                        }));
                    }
                }
                "list" => {
                    self.list(e, None, 1, out)?;
                }
                "table" => {
                    self.turn(e, out)?;
                    let t = self.table(e)?;
                    out.push(Block::Table(t));
                    out.append(&mut self.after);
                }
                "section" | "index-body" | "index-title" | "table-of-content"
                | "illustration-index" | "table-index" | "alphabetical-index" | "bibliography"
                | "user-index" | "object-index" => {
                    if e.attr("display") != Some("none") {
                        let columns = self
                            .chain("section", e.attr("style-name"))
                            .iter()
                            .filter_map(|s| s.child("section-properties"))
                            .filter_map(|p| p.child("columns"))
                            .filter_map(|c| c.attr("column-count"))
                            .any(|c| c != "1" && c != "0");
                        if columns {
                            self.doc
                                .warn("Columns within a page are set as one column.");
                        }
                        self.blocks(e, out)?;
                    }
                }
                "frame" => {
                    let mut runs = Vec::new();
                    self.frame(e, &mut runs)?;
                    if !runs.is_empty() {
                        out.push(Block::Para(Para {
                            runs,
                            ..Para::default()
                        }));
                    }
                    out.append(&mut self.after);
                }
                _ => {}
            }
        }
        self.depth -= 1;
        Ok(())
    }

    fn table(&mut self, n: &'a Node) -> Result<Table, String> {
        let mut t = Table::default();
        let mut width = None;
        for s in self.chain("table", n.attr("style-name")) {
            if let Some(p) = s.child("table-properties") {
                width = size(p, "width").or(width);
                if let Some(v) = size(p, "margin-left") {
                    t.indent = v;
                }
                match p.attr("align") {
                    Some("center") => t.align = Align::Center,
                    Some("right") => t.align = Align::Right,
                    _ => {}
                }
            }
        }
        self.columns(n, &mut t.grid);
        let known: f64 = t.grid.iter().filter(|w| **w > 0.0).sum();
        let blank = t.grid.iter().filter(|w| **w <= 0.0).count();
        if blank > 0 {
            match width {
                Some(w) if w > known => {
                    let each = (w - known) / blank as f64;
                    t.grid
                        .iter_mut()
                        .filter(|w| **w <= 0.0)
                        .for_each(|w| *w = each);
                }
                _ => t.grid.clear(),
            }
        }
        // The cells a tall cell covers: by column, the rows left.
        let mut open: HashMap<usize, usize> = HashMap::new();
        self.rows(n, &mut t, &mut open, false)?;
        Ok(t)
    }

    fn columns(&self, n: &Node, grid: &mut Vec<f64>) {
        for e in n.els() {
            match e.name.as_str() {
                "table-column" => {
                    let w = self
                        .chain("table-column", e.attr("style-name"))
                        .iter()
                        .filter_map(|s| s.child("table-column-properties"))
                        .filter_map(|p| size(p, "column-width"))
                        .next_back()
                        .unwrap_or(0.0);
                    let k = e
                        .attr("number-columns-repeated")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1usize);
                    for _ in 0..k.min(1024usize.saturating_sub(grid.len())) {
                        grid.push(w);
                    }
                }
                "table-columns" | "table-header-columns" | "table-column-group" => {
                    self.columns(e, grid);
                }
                _ => {}
            }
        }
    }

    fn rows(
        &mut self,
        n: &'a Node,
        t: &mut Table,
        open: &mut HashMap<usize, usize>,
        header: bool,
    ) -> Result<(), String> {
        for e in n.els() {
            match e.name.as_str() {
                "table-header-rows" => self.rows(e, t, open, true)?,
                "table-rows" | "table-row-group" => self.rows(e, t, open, header)?,
                "table-row" => {
                    let again = e
                        .attr("number-rows-repeated")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1usize);
                    for _ in 0..again.clamp(1, 1000) {
                        if self.cells >= MAX_CELLS {
                            self.doc
                                .warn("A table was cut short: the document has too many cells.");
                            break;
                        }
                        let row = self.row(e, open, header)?;
                        self.cells += row.cells.len().max(1);
                        t.rows.push(row);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn row(
        &mut self,
        e: &'a Node,
        open: &mut HashMap<usize, usize>,
        header: bool,
    ) -> Result<Row, String> {
        let mut row = Row {
            header,
            ..Row::default()
        };
        for s in self.chain("table-row", e.attr("style-name")) {
            if let Some(p) = s.child("table-row-properties") {
                if let Some(v) = size(p, "row-height") {
                    row.height = v;
                    row.exact = true;
                }
                if let Some(v) = size(p, "min-row-height") {
                    row.height = v;
                    row.exact = false;
                }
                row.whole |= p.attr("keep-together") == Some("always");
            }
        }
        let mut col = 0;
        for c in e.els() {
            let covered = c.name == "covered-table-cell";
            if !covered && c.name != "table-cell" {
                continue;
            }
            let num = |k: &str| c.attr(k).and_then(|v| v.parse().ok()).unwrap_or(1usize);
            let again = num("number-columns-repeated").clamp(1, 1024);
            for _ in 0..again {
                if col >= 1024 {
                    break;
                }
                let mut cell = Cell {
                    span: 1,
                    ..Cell::default()
                };
                if covered {
                    match open.get_mut(&col) {
                        Some(left) if *left > 0 => {
                            *left -= 1;
                            cell.merge = Merge::Continue;
                        }
                        // Covered from the left: the cell there spans it.
                        _ => {
                            col += 1;
                            continue;
                        }
                    }
                } else {
                    cell.span = num("number-columns-spanned").clamp(1, 1024);
                    let tall = num("number-rows-spanned").clamp(1, 10_000);
                    open.remove(&col);
                    if tall > 1 {
                        cell.merge = Merge::Start;
                        open.insert(col, tall - 1);
                    }
                    for s in self.chain("table-cell", c.attr("style-name")) {
                        if let Some(p) = s.child("table-cell-properties") {
                            borders(p, &mut cell.borders);
                            four(p, "padding", &mut cell.pad);
                            if let Some(v) = p.attr("background-color") {
                                cell.shade = rgb(v);
                            }
                            match p.attr("vertical-align") {
                                Some("middle") => cell.valign = VAlign::Middle,
                                Some("bottom") => cell.valign = VAlign::Bottom,
                                _ => {}
                            }
                        }
                    }
                    cell.blocks = self.inner(c)?;
                }
                row.cells.push(cell);
                col += 1;
            }
        }
        Ok(row)
    }

    fn banner(&mut self, n: Option<&'a Node>) -> Result<Option<Banner>, String> {
        match n {
            Some(n) if n.attr("display") != Some("false") => Ok(Some(Banner {
                blocks: self.inner(n)?,
            })),
            _ => Ok(None),
        }
    }

    fn section(&mut self, blocks: Vec<Block>) -> Result<Section, String> {
        let mut s = Section {
            width: 595.3,
            height: 841.9,
            margin: [56.7; 4],
            blocks,
            ..Section::default()
        };
        let Some(m) = self.masters.get(&self.master).copied() else {
            return Ok(s);
        };
        let layout = m
            .attr("page-layout-name")
            .and_then(|n| self.layouts.get(n))
            .copied();
        if let Some(l) = layout {
            if let Some(p) = l.child("page-layout-properties") {
                s.width = size(p, "page-width")
                    .unwrap_or(s.width)
                    .clamp(36.0, 14_400.0);
                s.height = size(p, "page-height")
                    .unwrap_or(s.height)
                    .clamp(36.0, 14_400.0);
                four(p, "margin", &mut s.margin);
                if let Some(c) = p.child("columns") {
                    s.columns = c
                        .attr("column-count")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1usize)
                        .clamp(1, 45);
                    s.column_gap = size(c, "column-gap").unwrap_or(0.0);
                }
                s.first_number = p.attr("first-page-number").and_then(|v| v.parse().ok());
            }
            // Headers and footers are inside the page margins here.
            let part = |k: &str| {
                l.child(k)
                    .and_then(|h| h.child("header-footer-properties"))
                    .map(|p| {
                        size(p, "min-height")
                            .or_else(|| size(p, "height"))
                            .unwrap_or(14.0)
                    })
            };
            s.header_at = s.margin[0];
            s.footer_at = s.margin[2];
            if m.child("header").is_some() {
                s.margin[0] += part("header-style").unwrap_or(0.0);
            }
            if m.child("footer").is_some() {
                s.margin[2] += part("footer-style").unwrap_or(0.0);
            }
        }
        s.headers[0] = self.banner(m.child("header"))?;
        s.footers[0] = self.banner(m.child("footer"))?;
        let (h, f) = (m.child("header-left"), m.child("footer-left"));
        self.doc.even_odd |= h.is_some() || f.is_some();
        s.headers[2] = match h {
            Some(_) => self.banner(h)?,
            None => s.headers[0].clone(),
        };
        s.footers[2] = match f {
            Some(_) => self.banner(f)?,
            None => s.footers[0].clone(),
        };
        let (h, f) = (m.child("header-first"), m.child("footer-first"));
        s.title_page = h.is_some() || f.is_some();
        s.headers[1] = self.banner(h)?;
        s.footers[1] = self.banner(f)?;
        // A master for one page only, such as a title page, names the next.
        if let Some(next) = m.attr("next-style-name") {
            if next != self.master && self.masters.contains_key(next) {
                self.doc
                    .warn("A page style that should change after one page is kept.");
            }
        }
        Ok(s)
    }
}

pub fn read(zip: &Zip) -> Result<Doc, String> {
    if let Some(m) = zip.xml("META-INF/manifest.xml")? {
        if m.find("encryption-data").is_some() {
            return Err("the document is protected with a password".into());
        }
    }
    let content = zip
        .xml("content.xml")?
        .ok_or("the document has no content")?;
    let styles = zip.xml("styles.xml")?.unwrap_or_default();
    let text = content
        .child("body")
        .and_then(|b| b.child("text"))
        .ok_or("it is an OpenDocument file, but not a text document")?;
    let mut r = Reader {
        zip,
        styles: HashMap::new(),
        defaults: HashMap::new(),
        lists: HashMap::new(),
        fonts: HashMap::new(),
        masters: HashMap::new(),
        layouts: HashMap::new(),
        counts: HashMap::new(),
        images: HashMap::new(),
        doc: Doc {
            default_tab: 35.4,
            add_space: true,
            ..Doc::default()
        },
        after: Vec::new(),
        ends: Vec::new(),
        marks: (0, 0),
        mark: None,
        sections: Vec::new(),
        master: "Standard".into(),
        depth: 0,
        top: true,
        cells: 0,
    };
    for root in [&styles, &content] {
        for f in root
            .child("font-face-decls")
            .into_iter()
            .flat_map(Node::els)
        {
            if let (Some(n), Some(f)) = (f.attr("name"), f.attr("font-family")) {
                let f = f.trim_matches(['"', '\'']).to_owned();
                r.fonts.insert(n.to_owned(), f);
            }
        }
        for group in ["styles", "automatic-styles", "master-styles"] {
            for s in root.child(group).into_iter().flat_map(Node::els) {
                let name = s.attr("name").unwrap_or("").to_owned();
                match s.name.as_str() {
                    "style" => {
                        let family = s.attr("family").unwrap_or("").to_owned();
                        r.styles.insert((family, name), s);
                    }
                    "default-style" => {
                        if let Some(f) = s.attr("family") {
                            r.defaults.insert(f.to_owned(), s);
                        }
                        let step = s
                            .child("paragraph-properties")
                            .and_then(|p| size(p, "tab-stop-distance"));
                        if let Some(v) = step.filter(|v| *v > 1.0) {
                            r.doc.default_tab = v;
                        }
                    }
                    "list-style" => {
                        r.lists.insert(name, s);
                    }
                    "outline-style" => {
                        r.lists.insert("\u{1}outline".into(), s);
                    }
                    "master-page" => {
                        if r.masters.is_empty() {
                            r.master = name.clone();
                        }
                        r.masters.insert(name, s);
                    }
                    "page-layout" => {
                        r.layouts.insert(name, s);
                    }
                    _ => {}
                }
            }
        }
    }
    if r.masters.contains_key("Standard") {
        r.master = "Standard".into();
    }
    if let Some(m) = zip.xml("meta.xml")? {
        r.doc.title = m.find("title").map(Node::text).unwrap_or_default();
    }
    if text.find("tracked-changes").is_some() {
        r.doc
            .warn("Tracked changes are shown as if they were accepted.");
    }
    let mut blocks = Vec::new();
    r.blocks(text, &mut blocks)?;
    blocks.append(&mut r.ends);
    let s = r.section(blocks)?;
    r.sections.push(s);
    let mut doc = r.doc;
    doc.sections = r.sections;
    Ok(doc)
}
