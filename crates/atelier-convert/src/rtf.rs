//! Reads Rich Text Format.

use std::collections::HashMap;
use std::rc::Rc;

use crate::model::*;

const MAX_GROUPS: usize = 1000;

/// Windows code pages as their upper halves.
pub fn decode(byte: u8, page: u32) -> char {
    if byte < 0x80 {
        return char::from(byte);
    }
    const W1252: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    const W1251: &str =
        "ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—\u{98}™љ›њќћџ\u{a0}ЎўЈ¤Ґ¦§Ё©Є«¬\u{ad}®Ї°±Ііґµ¶·ё№є»јЅѕї";
    const W1250: &str = "€\u{81}‚\u{83}„…†‡\u{88}‰Š‹ŚŤŽŹ\u{90}‘’“”•–—\u{98}™š›śťžź\u{a0}ˇ˘Ł¤Ą¦§¨©Ş«¬\u{ad}®Ż°±˛ł´µ¶·¸ąş»Ľ˝ľżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";
    let i = usize::from(byte - 0x80);
    match page {
        1251 if byte >= 0xc0 => char::from_u32(0x410 + u32::from(byte - 0xc0)),
        1251 => W1251.chars().nth(i),
        1250 => W1250.chars().nth(i),
        _ if i < 32 => W1252.chars().nth(i),
        _ => Some(char::from(byte)),
    }
    .unwrap_or('\u{fffd}')
}

#[derive(Clone, Copy, PartialEq)]
enum Dest {
    Text,
    Skip,
    /// The information group: passed over, but for the title in it.
    Info,
    Fonts,
    Colors,
    Title,
    Picture,
    Instruction,
    ListText,
}

#[derive(Clone)]
struct State {
    c: Char,
    p: Para,
    dest: Dest,
    /// Bytes skipped after a \u.
    uc: usize,
    in_table: bool,
    nested: usize,
    font: i64,
    page: u32,
    tab: TabKind,
    leader: Option<char>,
    side: Option<usize>,
    line: (f64, bool),
}

#[derive(Clone, Default)]
pub struct CellDef {
    pub right: f64,
    pub borders: Borders,
    pub shade: Option<Rgb>,
    pub merge: Merge,
    pub joined: bool,
    pub valign: VAlign,
    pub pad: [Option<f64>; 4],
}

#[derive(Clone, Default)]
pub struct RowDef {
    pub left: f64,
    pub gap: f64,
    pub height: f64,
    pub header: bool,
    pub whole: bool,
    pub align: Align,
    pub borders: [Option<Border>; 6],
    pub cells: Vec<CellDef>,
    pub next: CellDef,
    pub side: Option<(bool, usize)>,
}

/// A place blocks collect: the body, a header, a note, a nested table.
#[derive(Default)]
pub struct Level {
    pub blocks: Vec<Block>,
    pub cells: Vec<Vec<Block>>,
    pub rows: Vec<(RowDef, Vec<Vec<Block>>)>,
}

#[derive(Default)]
pub struct Flow {
    pub done: Vec<Block>,
    pub levels: Vec<Level>,
    pub runs: Vec<Inline>,
    pub label: Option<Vec<Inline>>,
}

struct FieldState {
    depth: usize,
    code: String,
    link: Option<Rc<str>>,
    live: Option<Field>,
}

#[derive(Default)]
struct Pic {
    hex: Vec<u8>,
    half: Option<u8>,
    width: f64,
    height: f64,
    scale: (f64, f64),
    raster: bool,
    dib: bool,
}

enum Return {
    Header(bool, usize),
    Note(usize),
    Shape,
}

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
    state: State,
    stack: Vec<State>,
    fonts: HashMap<i64, (String, u32)>,
    colors: Vec<Option<Rgb>>,
    rgb: (Rgb, bool),
    flow: Flow,
    flows: Vec<(usize, Flow, Return)>,
    row: RowDef,
    fields: Vec<FieldState>,
    pic: Option<(usize, Pic)>,
    skip: usize,
    pending: Option<u16>,
    doc: Doc,
    section: Section,
    star: bool,
    page: u32,
    notes: usize,
}

fn fresh() -> Char {
    Char {
        size: 12.0,
        ..Char::default()
    }
}

fn table(level: &mut Level) -> Option<Block> {
    if level.rows.is_empty() {
        return None;
    }
    let rows = std::mem::take(&mut level.rows);
    // All the edges of all the rows make the grid.
    let left = rows.iter().map(|r| r.0.left).fold(f64::MAX, f64::min);
    let mut edges = vec![left];
    for (r, _) in &rows {
        edges.push(r.left);
        edges.extend(r.cells.iter().map(|c| c.right));
    }
    edges.sort_by(f64::total_cmp);
    edges.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    let at = |x: f64| edges.iter().position(|e| (*e - x).abs() < 1.0).unwrap_or(0);
    let mut t = Table {
        grid: edges.windows(2).map(|w| w[1] - w[0]).collect(),
        indent: left,
        align: rows[0].0.align,
        rows: Vec::new(),
    };
    let total = rows.len();
    for (ri, (def, cells)) in rows.into_iter().enumerate() {
        let mut row = Row {
            skip: at(def.left),
            height: def.height.abs(),
            exact: def.height < 0.0,
            header: def.header,
            whole: def.whole,
            cells: Vec::new(),
        };
        let mut from = row.skip;
        let mut cells = cells.into_iter();
        let n = def.cells.len();
        for (ci, c) in def.cells.iter().enumerate() {
            let blocks = cells.next().unwrap_or_default();
            let to = at(c.right).max(from);
            if c.joined {
                if let Some(l) = row.cells.last_mut() {
                    let l: &mut Cell = l;
                    l.span += to - from;
                    l.borders[3] = c.borders[3].or(l.borders[3]);
                    from = to;
                    continue;
                }
            }
            if to == from {
                // No width of its own: what is in it is kept.
                if let Some(l) = row.cells.last_mut() {
                    let l: &mut Cell = l;
                    l.blocks.extend(blocks);
                }
                continue;
            }
            let outer = [
                def.borders[if ri == 0 { 0 } else { 4 }],
                def.borders[if ci == 0 { 1 } else { 5 }],
                def.borders[if ri + 1 == total { 2 } else { 4 }],
                def.borders[if ci + 1 == n { 3 } else { 5 }],
            ];
            let pad = [0.0, def.gap, 0.0, def.gap];
            row.cells.push(Cell {
                blocks,
                span: to - from,
                merge: c.merge,
                borders: std::array::from_fn(|i| c.borders[i].or(outer[i])),
                shade: c.shade,
                pad: std::array::from_fn(|i| c.pad[i].unwrap_or(pad[i])),
                valign: c.valign,
            });
            from = to;
        }
        t.rows.push(row);
    }
    Some(Block::Table(t))
}

impl Flow {
    /// Ends the tables deeper than a level, putting each in the one around.
    pub fn close(&mut self, depth: usize) {
        while self.levels.len() > depth {
            let Some(mut l) = self.levels.pop() else {
                return;
            };
            let mut blocks: Vec<Block> = table(&mut l).into_iter().collect();
            blocks.extend(l.cells.into_iter().flatten());
            blocks.append(&mut l.blocks);
            match self.levels.last_mut() {
                Some(up) => up.blocks.extend(blocks),
                None => self.done.extend(blocks),
            }
        }
    }

    fn open(&mut self, depth: usize) {
        while self.levels.len() < depth.min(12) {
            self.levels.push(Level::default());
        }
    }
}

impl Flow {
    pub fn add(&mut self, depth: usize, b: Block) {
        self.close(depth);
        self.open(depth);
        match self.levels.last_mut() {
            Some(l) => l.blocks.push(b),
            None => self.done.push(b),
        }
    }

    pub fn end_cell(&mut self) {
        if let Some(l) = self.levels.last_mut() {
            let b = std::mem::take(&mut l.blocks);
            l.cells.push(b);
        }
    }

    pub fn end_row(&mut self, depth: usize, row: RowDef) {
        self.close(depth);
        if let Some(l) = self.levels.last_mut() {
            let mut cells = std::mem::take(&mut l.cells);
            if row.cells.is_empty() {
                l.blocks.extend(cells.into_iter().flatten());
            } else {
                // More cells than were defined: the rest go in the last.
                while cells.len() > row.cells.len() {
                    let extra = cells.pop().unwrap_or_default();
                    if let Some(c) = cells.last_mut() {
                        c.extend(extra);
                    }
                }
                l.rows.push((row, cells));
            }
        }
    }
}

impl Reader<'_> {
    fn finish_para(&mut self) {
        let mut p = self.state.p.clone();
        p.leading = match self.state.line {
            (0.0, _) => Leading::Multiple(1.0),
            (v, true) => Leading::Multiple((v.abs() / 12.0).clamp(0.06, 132.0)),
            (v, false) if v < 0.0 => Leading::Exact(-v),
            (v, false) => Leading::AtLeast(v),
        };
        p.tabs.sort_by(|a, b| a.at.total_cmp(&b.at));
        p.runs = std::mem::take(&mut self.flow.runs);
        p.mark = Rc::new(Char {
            hidden: false,
            link: None,
            ..self.state.c.clone()
        });
        if let Some(mut l) = self.flow.label.take() {
            let tab = matches!(l.last(), Some(Inline::Tab(_)));
            if tab {
                l.pop();
            }
            let mut text = String::new();
            let mut char = None;
            for i in l {
                if let Inline::Text(t, c) = i {
                    text.push_str(&t);
                    char.get_or_insert(c);
                }
            }
            if let Some(char) = char {
                p.label = Some(Label { text, char, tab });
            }
        }
        let depth = if self.state.in_table {
            self.state.nested.max(1)
        } else {
            0
        };
        self.flow.add(depth, Block::Para(p));
    }

    fn end_cell(&mut self) {
        self.state.in_table = true;
        self.finish_para();
        self.flow.end_cell();
    }

    fn end_row(&mut self) {
        let depth = if self.state.in_table {
            self.state.nested.max(1)
        } else {
            1
        };
        self.flow.end_row(depth, self.row.clone());
    }

    fn flush(&mut self) -> Vec<Block> {
        if !self.flow.runs.is_empty() {
            self.finish_para();
        }
        self.flow.close(0);
        std::mem::take(&mut self.flow.done)
    }

    fn end_section(&mut self) {
        let blocks = self.flush();
        let mut s = self.section.clone();
        s.blocks = blocks;
        self.doc.sections.push(s);
        self.section.first_number = None;
    }

    fn style(&self) -> Rc<Char> {
        let mut c = self.state.c.clone();
        if let Some((name, _)) = self.fonts.get(&self.state.font) {
            c.font = name.clone();
        }
        c.link = self.fields.iter().rev().find_map(|f| f.link.clone());
        Rc::new(c)
    }

    fn push(&mut self, i: Inline) {
        if self.fields.iter().any(|f| f.live.is_some()) {
            return;
        }
        match self.state.dest {
            Dest::Text => self.flow.runs.push(i),
            Dest::ListText => self.flow.label.get_or_insert_with(Vec::new).push(i),
            _ => {}
        }
    }

    fn char(&mut self, c: char) {
        match self.state.dest {
            Dest::Text | Dest::ListText => {
                let style = self.style();
                let list = if self.state.dest == Dest::Text {
                    &mut self.flow.runs
                } else {
                    self.flow.label.get_or_insert_with(Vec::new)
                };
                if self.fields.iter().any(|f| f.live.is_some()) {
                    return;
                }
                if let Some(Inline::Text(t, s)) = list.last_mut() {
                    if *s == style {
                        t.push(c);
                        return;
                    }
                }
                list.push(Inline::Text(c.to_string(), style));
            }
            Dest::Fonts => {
                let f = self.fonts.entry(self.state.font).or_default();
                if c != ';' {
                    f.0.push(c);
                }
            }
            Dest::Colors => {
                if c == ';' {
                    let (v, set) = self.rgb;
                    self.colors.push(set.then_some(v));
                    self.rgb = ([0; 3], false);
                }
            }
            Dest::Title => self.doc.title.push(c),
            Dest::Instruction => {
                if let Some(f) = self.fields.last_mut() {
                    if f.code.len() < 8192 {
                        f.code.push(c);
                    }
                }
            }
            Dest::Picture => {
                if let (Some((_, p)), Some(v)) = (&mut self.pic, c.to_digit(16)) {
                    match p.half.take() {
                        Some(h) => p.hex.push(h << 4 | v as u8),
                        None => p.half = Some(v as u8),
                    }
                }
            }
            Dest::Skip | Dest::Info => {}
        }
    }

    fn byte(&mut self, b: u8) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        let page = match self.state.page {
            0 => self.page,
            p => p,
        };
        if !matches!(page, 0 | 1250 | 1251 | 1252 | 2)
            && b >= 0x80
            && matches!(self.state.dest, Dest::Text | Dest::ListText)
        {
            self.doc
                .warn("Some text is in a code page that is not supported and may be wrong.");
        }
        self.char(if page == 2 {
            // Symbol fonts keep their characters in the private area.
            char::from_u32(0xf000 + u32::from(b)).unwrap_or(' ')
        } else {
            decode(b, page)
        });
    }

    fn begin(&mut self, flow: Return) {
        let old = std::mem::take(&mut self.flow);
        self.flows.push((self.stack.len(), old, flow));
        self.state.dest = Dest::Text;
        self.state.c = fresh();
        self.state.p = Para::default();
        self.state.in_table = false;
        self.state.nested = 0;
    }

    fn close_group(&mut self) {
        let depth = self.stack.len();
        if self.pic.as_ref().is_some_and(|p| p.0 == depth) {
            if let Some((_, p)) = self.pic.take() {
                self.picture(p);
            }
        }
        if self.state.dest == Dest::Instruction
            && self
                .stack
                .last()
                .is_some_and(|s| s.dest != Dest::Instruction)
        {
            if let Some(f) = self.fields.last_mut() {
                let word = f
                    .code
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_uppercase();
                match word.as_str() {
                    "PAGE" => f.live = Some(Field::Page),
                    "NUMPAGES" => f.live = Some(Field::Pages),
                    "HYPERLINK" if !f.code.contains("\\l") => {
                        f.link = f.code.split('"').nth(1).map(Rc::from);
                    }
                    _ => {}
                }
            }
        }
        if self.fields.last().is_some_and(|f| f.depth == depth) {
            if let Some(f) = self.fields.pop() {
                if let Some(l) = f.live {
                    let s = self.style();
                    self.push(Inline::Field(l, s));
                }
            }
        }
        if self.flows.last().is_some_and(|f| f.0 == depth) {
            let blocks = self.flush();
            if let Some((_, old, why)) = self.flows.pop() {
                self.flow = old;
                match why {
                    Return::Header(head, i) => {
                        let b = Some(Banner { blocks });
                        if head {
                            self.section.headers[i] = b;
                        } else {
                            self.section.footers[i] = b;
                        }
                    }
                    Return::Note(i) => self.doc.notes[i] = blocks,
                    Return::Shape => {
                        let to = match self.flow.levels.last_mut() {
                            Some(l) => &mut l.blocks,
                            None => &mut self.flow.done,
                        };
                        to.extend(blocks);
                    }
                }
            }
        }
        if let Some(s) = self.stack.pop() {
            self.state = s;
        }
        self.skip = 0;
        self.pending = None;
    }

    fn picture(&mut self, p: Pic) {
        if !p.raster {
            self.doc
                .warn("A picture (EMF or WMF) could not be drawn and was left out.");
            return;
        }
        let mut data = p.hex;
        if p.dib {
            // A bitmap without its file header: it is given one.
            let head = crate::zip::u32le(&data, 0).unwrap_or(40) as usize;
            let bits = crate::zip::u16le(&data, 14).unwrap_or(24);
            let used = crate::zip::u32le(&data, 32).unwrap_or(0) as usize;
            let colors = match (used, bits) {
                (0, 1 | 4 | 8) => 1usize << bits,
                (n, _) => n.min(256),
            };
            let mut file = b"BM\0\0\0\0\0\0\0\0".to_vec();
            file.extend(((14 + head + colors * 4) as u32).to_le_bytes());
            file.append(&mut data);
            data = file;
        }
        let size = |v: f64, k: f64| if v > 0.0 { v * k } else { 72.0 };
        self.push(Inline::Image(Image {
            data: data.into(),
            width: size(p.width, p.scale.0),
            height: size(p.height, p.scale.1),
            place: None,
        }));
    }

    fn border(&mut self) -> Option<&mut Option<Border>> {
        if let Some((cell, i)) = self.row.side {
            return if cell {
                self.row.next.borders.get_mut(i)
            } else {
                self.row.borders.get_mut(i)
            };
        }
        let i = self.state.side?;
        self.state.p.borders.get_mut(i)
    }

    fn color(&self, n: i64) -> Option<Rgb> {
        usize::try_from(n)
            .ok()
            .and_then(|n| self.colors.get(n).copied().flatten())
    }

    fn word(&mut self, w: &str, n: Option<i64>) {
        let star = std::mem::take(&mut self.star);
        let on = n != Some(0);
        let v = n.unwrap_or(0).clamp(-1_000_000, 1_000_000);
        let tw = v as f64 / 20.0;
        if self.skip > 0 && w != "u" && w != "uc" {
            // A control word counts as one skipped character.
            self.skip -= 1;
            return;
        }
        if self.state.dest == Dest::Skip && !matches!(w, "u" | "uc" | "bin") {
            return;
        }
        let in_text = matches!(self.state.dest, Dest::Text | Dest::ListText);
        let st = &mut self.state;
        match w {
            // Destinations.
            "fonttbl" => st.dest = Dest::Fonts,
            "colortbl" => {
                st.dest = Dest::Colors;
                self.colors.clear();
            }
            "title" if st.dest != Dest::Fonts => st.dest = Dest::Title,
            "info" => st.dest = Dest::Info,
            "pict" => {
                st.dest = Dest::Picture;
                self.pic = Some((
                    self.stack.len(),
                    Pic {
                        scale: (1.0, 1.0),
                        ..Pic::default()
                    },
                ));
            }
            "shppict" => {}
            "nonshppict" | "stylesheet" | "listtable" | "listoverridetable" | "rsidtbl"
            | "generator" | "pntext" | "datastore" | "themedata" | "colorschememapping"
            | "latentstyles" | "xmlnstbl" | "sp" | "objdata" | "filetbl" | "revtbl"
            | "annotation" | "atnid" | "atnauthor" | "bkmkstart" | "bkmkend" | "xe" | "tc"
            | "falt" | "panose" | "blipuid" | "picprop" | "ftnsep" | "ftnsepc" | "ftncn"
            | "aftnsep" | "aftnsepc" | "aftncn" | "pgdsctbl" | "pnseclvl" | "docvar"
            | "userprops" | "wgrffmtfilter" | "mmathPr" | "defchp" | "defpap" => {
                if w == "pntext" {
                    st.dest = Dest::ListText;
                } else {
                    st.dest = Dest::Skip;
                }
            }
            "listtext" => st.dest = Dest::ListText,
            "nesttableprops" => {}
            "nonesttables" => st.dest = Dest::Skip,
            "field" => self.fields.push(FieldState {
                depth: self.stack.len(),
                code: String::new(),
                link: None,
                live: None,
            }),
            "fldinst" => {
                if self.fields.is_empty() {
                    st.dest = Dest::Skip;
                } else {
                    st.dest = Dest::Instruction;
                }
            }
            "fldrslt" => st.dest = Dest::Text,
            "header" | "headerr" => self.begin(Return::Header(true, 0)),
            "headerl" => self.begin(Return::Header(true, 2)),
            "headerf" => self.begin(Return::Header(true, 1)),
            "footer" | "footerr" => self.begin(Return::Header(false, 0)),
            "footerl" => self.begin(Return::Header(false, 2)),
            "footerf" => self.begin(Return::Header(false, 1)),
            "footnote" => {
                let i = self.doc.notes.len();
                self.doc.notes.push(Vec::new());
                let s = self.style();
                self.notes += 1;
                let mark = self.notes.to_string();
                self.push(Inline::Note(mark, i, s));
                self.begin(Return::Note(i));
            }
            "shptxt" => {
                self.doc
                    .warn("Text boxes are set in the text, near where they belong.");
                self.begin(Return::Shape);
            }
            "shp" | "shpinst" | "do" | "object" | "result" => {}
            "chftn" => {
                if matches!(self.flows.last(), Some((_, _, Return::Note(_)))) {
                    let mut s = (*self.style()).clone();
                    s.rise = 1;
                    let t = self.notes.to_string();
                    self.push(Inline::Text(t, Rc::new(s)));
                }
            }
            _ if star => st.dest = Dest::Skip,

            // The document.
            "ansicpg" => self.page = v as u32,
            "mac" | "pc" | "pca" => self
                .doc
                .warn("Some text is in a code page that is not supported and may be wrong."),
            "deftab" => self.doc.default_tab = tw.max(1.0),
            "htmautsp" => self.doc.add_space = false,
            "facingp" => self.doc.even_odd = true,
            "paperw" | "pgwsxn" => self.section.width = tw.clamp(36.0, 14_400.0),
            "paperh" | "pghsxn" => self.section.height = tw.clamp(36.0, 14_400.0),
            "margt" | "margtsxn" => self.section.margin[0] = tw.abs(),
            "margl" | "marglsxn" => self.section.margin[1] = tw,
            "margb" | "margbsxn" => self.section.margin[2] = tw.abs(),
            "margr" | "margrsxn" => self.section.margin[3] = tw,
            "headery" => self.section.header_at = tw,
            "footery" => self.section.footer_at = tw,
            "titlepg" => self.section.title_page = true,
            "pgnstarts" => self.section.first_number = Some(v.max(0) as usize),
            "cols" => self.section.columns = v.clamp(1, 45) as usize,
            "colsx" => self.section.column_gap = tw.max(0.0),
            "sbknone" => self.section.continuous = true,
            "sbkpage" => {
                self.section.continuous = false;
                self.section.parity = Parity::Any;
            }
            "sbkodd" => {
                self.section.continuous = false;
                self.section.parity = Parity::Odd;
            }
            "sbkeven" => {
                self.section.continuous = false;
                self.section.parity = Parity::Even;
            }
            "sectd" => {
                self.section.columns = 1;
                self.section.continuous = false;
                self.section.parity = Parity::Any;
                self.section.title_page = false;
            }
            "sect" => self.end_section(),

            // Fonts and colors.
            "f" => {
                st.font = v;
                if st.dest != Dest::Fonts {
                    st.page = self.fonts.get(&v).map_or(0, |f| f.1);
                } else {
                    self.fonts.insert(v, (String::new(), 0));
                }
            }
            "deff" => st.font = v,
            "fcharset" => {
                let page = match v {
                    0 => 1252,
                    1 => 0,
                    2 => 2,
                    204 => 1251,
                    238 => 1250,
                    n => 10_000 + n as u32,
                };
                st.page = page;
                if let Some(f) = self.fonts.get_mut(&st.font) {
                    f.1 = page;
                }
            }
            "red" => self.rgb = ([v as u8, self.rgb.0[1], self.rgb.0[2]], true),
            "green" => self.rgb = ([self.rgb.0[0], v as u8, self.rgb.0[2]], true),
            "blue" => self.rgb = ([self.rgb.0[0], self.rgb.0[1], v as u8], true),

            // Characters.
            "plain" => {
                st.c = fresh();
                st.page = 0;
            }
            "fs" => st.c.size = (v as f64 / 2.0).clamp(1.0, 1638.0),
            "b" => st.c.bold = on,
            "i" => st.c.italic = on,
            "ul" | "uld" | "uldb" | "ulw" | "uldash" | "ulth" | "ulwave" => st.c.underline = on,
            "ulnone" => st.c.underline = false,
            "strike" | "striked" => st.c.strike = on,
            "caps" => st.c.caps = on,
            "scaps" => st.c.small_caps = on,
            "v" | "deleted" => st.c.hidden = on,
            "super" => st.c.rise = i8::from(on),
            "sub" => st.c.rise = -i8::from(on),
            "nosupersub" => st.c.rise = 0,
            "expndtw" => st.c.spacing = tw,
            "cf" => self.state.c.color = self.color(v),
            "highlight" | "cb" | "chcbpat" => {
                let c = self.color(v);
                self.state.c.back = c;
            }

            // Paragraphs.
            "pard" => {
                st.p = Para {
                    widow: true,
                    ..Para::default()
                };
                st.in_table = false;
                st.nested = 0;
                st.line = (0.0, true);
                st.tab = TabKind::Left;
                st.leader = None;
                st.side = None;
                self.row.side = None;
                if !self.stack.is_empty() {
                    self.flow.label = None;
                }
            }
            "ql" => st.p.align = Align::Left,
            "qc" => st.p.align = Align::Center,
            "qr" => st.p.align = Align::Right,
            "qj" | "qd" => st.p.align = Align::Justify,
            "li" | "lin" => st.p.left = tw,
            "ri" | "rin" => st.p.right = tw,
            "fi" => st.p.first = tw,
            "sb" => st.p.before = tw.max(0.0),
            "sa" => st.p.after = tw.max(0.0),
            "sbauto" if on => st.p.before = 14.0,
            "saauto" if on => st.p.after = 14.0,
            "sl" => st.line.0 = tw,
            "slmult" => st.line.1 = v == 1,
            "keep" => st.p.keep_lines = true,
            "keepn" => st.p.keep_next = true,
            "pagebb" => st.p.page_break = true,
            "nowidctlpar" => st.p.widow = false,
            "contextualspace" => st.p.contextual = true,
            "s" => st.p.style = v.to_string(),
            "cbpat" => self.state.p.shade = self.color(v),
            "tx" => {
                let t = Tab {
                    at: tw,
                    kind: st.tab,
                    leader: st.leader.take(),
                };
                st.p.tabs.push(t);
                st.tab = TabKind::Left;
            }
            "tqc" => st.tab = TabKind::Center,
            "tqr" => st.tab = TabKind::Right,
            "tqdec" => st.tab = TabKind::Decimal,
            "tldot" | "tlmdot" => st.leader = Some('.'),
            "tlhyph" => st.leader = Some('-'),
            "tlul" => st.leader = Some('_'),
            "intbl" => st.in_table = true,
            "itap" => {
                st.nested = v.clamp(0, 12) as usize;
                st.in_table = v > 0;
            }
            "box" => {
                self.row.side = None;
                st.side = None;
                let b = Some(Border {
                    width: 0.5,
                    color: [0; 3],
                    space: 1.0,
                });
                st.p.borders = [b; 4];
            }
            "brdrt" | "brdrl" | "brdrb" | "brdrr" => {
                self.row.side = None;
                st.side = ["brdrt", "brdrl", "brdrb", "brdrr"]
                    .iter()
                    .position(|k| *k == w);
            }
            "clbrdrt" | "clbrdrl" | "clbrdrb" | "clbrdrr" => {
                self.row.side = ["clbrdrt", "clbrdrl", "clbrdrb", "clbrdrr"]
                    .iter()
                    .position(|k| *k == w)
                    .map(|i| (true, i));
            }
            "trbrdrt" | "trbrdrl" | "trbrdrb" | "trbrdrr" | "trbrdrh" | "trbrdrv" => {
                self.row.side = [
                    "trbrdrt", "trbrdrl", "trbrdrb", "trbrdrr", "trbrdrh", "trbrdrv",
                ]
                .iter()
                .position(|k| *k == w)
                .map(|i| (false, i));
            }
            "brdrs" | "brdrth" | "brdrdb" | "brdrdot" | "brdrdash" | "brdrhair" => {
                if let Some(b) = self.border() {
                    *b = Some(Border {
                        width: if w == "brdrth" { 1.0 } else { 0.5 },
                        color: [0; 3],
                        space: 0.0,
                    });
                }
            }
            "brdrnone" | "brdrnil" | "brdrtbl" => {
                if let Some(b) = self.border() {
                    *b = None;
                }
            }
            "brdrw" => {
                if let Some(Some(b)) = self.border() {
                    b.width = tw.clamp(0.25, 12.0);
                }
            }
            "brdrcf" => {
                let c = self.color(v).unwrap_or_default();
                if let Some(Some(b)) = self.border() {
                    b.color = c;
                }
            }
            "brsp" => {
                if let Some(Some(b)) = self.border() {
                    b.space = tw.clamp(0.0, 31.0);
                }
            }

            // Tables.
            "trowd" => {
                self.row = RowDef::default();
            }
            "trleft" => self.row.left = tw,
            "trgaph" => self.row.gap = tw,
            "trpaddl" => self.row.gap = tw,
            "trrh" => self.row.height = tw,
            "trhdr" => self.row.header = true,
            "trkeep" => self.row.whole = true,
            "trqc" => self.row.align = Align::Center,
            "trqr" => self.row.align = Align::Right,
            "clvmgf" => self.row.next.merge = Merge::Start,
            "clvmrg" => self.row.next.merge = Merge::Continue,
            "clmrg" => self.row.next.joined = true,
            "clvertalc" => self.row.next.valign = VAlign::Middle,
            "clvertalb" => self.row.next.valign = VAlign::Bottom,
            "clcbpat" => self.row.next.shade = self.color(v),
            // Word writes left and top padding the wrong way round.
            "clpadl" => self.row.next.pad[0] = Some(tw),
            "clpadt" => self.row.next.pad[1] = Some(tw),
            "clpadb" => self.row.next.pad[2] = Some(tw),
            "clpadr" => self.row.next.pad[3] = Some(tw),
            "cellx" => {
                let mut c = std::mem::take(&mut self.row.next);
                c.right = tw;
                self.row.side = None;
                if self.row.cells.len() < 256 {
                    self.row.cells.push(c);
                }
            }
            "cell" | "nestcell" if in_text => {
                if w == "cell" {
                    self.state.nested = 1;
                } else {
                    self.state.nested = self.state.nested.max(2);
                }
                self.end_cell();
            }
            "row" | "nestrow" => {
                if w == "row" {
                    self.state.nested = 1;
                    self.state.in_table = true;
                }
                self.end_row();
            }

            // Text.
            "par" if in_text => self.finish_para(),
            "line" if in_text => self.push(Inline::Break(Break::Line)),
            "page" if in_text => self.push(Inline::Break(Break::Page)),
            "column" if in_text => self.push(Inline::Break(Break::Column)),
            "tab" if in_text => {
                let s = self.style();
                self.push(Inline::Tab(s));
            }
            "chpgn" if in_text => {
                let s = self.style();
                self.push(Inline::Field(Field::Page, s));
            }
            "emdash" => self.char('\u{2014}'),
            "endash" => self.char('\u{2013}'),
            "lquote" => self.char('\u{2018}'),
            "rquote" => self.char('\u{2019}'),
            "ldblquote" => self.char('\u{201c}'),
            "rdblquote" => self.char('\u{201d}'),
            "bullet" => self.char('\u{2022}'),
            "emspace" => self.char('\u{2003}'),
            "enspace" => self.char('\u{2002}'),
            "uc" => st.uc = v.clamp(0, 64) as usize,
            "u" => {
                let unit = v as i32 as u16;
                let c = match (self.pending.take(), unit) {
                    (_, 0xd800..=0xdbff) => {
                        self.pending = Some(unit);
                        None
                    }
                    (Some(h), l) => char::decode_utf16([h, l]).next().and_then(Result::ok),
                    (None, u) => char::from_u32(u32::from(u)),
                };
                if let Some(c) = c {
                    self.char(c);
                }
                self.skip = self.state.uc;
            }

            // Pictures.
            "pngblip" | "jpegblip" | "dibitmap" => {
                if let Some((_, p)) = &mut self.pic {
                    p.raster = true;
                    p.dib = w == "dibitmap";
                }
            }
            "picwgoal" | "pichgoal" | "picscalex" | "picscaley" => {
                if let Some((_, p)) = &mut self.pic {
                    match w {
                        "picwgoal" => p.width = tw,
                        "pichgoal" => p.height = tw,
                        "picscalex" => p.scale.0 = (v as f64 / 100.0).clamp(0.01, 100.0),
                        _ => p.scale.1 = (v as f64 / 100.0).clamp(0.01, 100.0),
                    }
                }
            }
            _ => {}
        }
    }

    fn run(&mut self) -> Result<(), String> {
        while let Some(&b) = self.d.get(self.at) {
            self.at += 1;
            match b {
                b'{' => {
                    if self.stack.len() >= MAX_GROUPS {
                        return Err("the document is nested too deeply".into());
                    }
                    self.skip = 0;
                    self.stack.push(self.state.clone());
                }
                b'}' => {
                    if self.stack.is_empty() {
                        break;
                    }
                    self.close_group();
                }
                b'\\' => self.control()?,
                b'\r' | b'\n' | 0 => {}
                b'\t' => {
                    let s = self.style();
                    self.push(Inline::Tab(s));
                }
                b => self.byte(b),
            }
        }
        Ok(())
    }

    fn control(&mut self) -> Result<(), String> {
        let Some(&b) = self.d.get(self.at) else {
            return Ok(());
        };
        if !b.is_ascii_alphabetic() {
            self.at += 1;
            match b {
                b'\'' => {
                    let hex = self
                        .d
                        .get(self.at..self.at + 2)
                        .and_then(|h| std::str::from_utf8(h).ok())
                        .and_then(|h| u8::from_str_radix(h, 16).ok());
                    self.at += 2;
                    if let Some(v) = hex {
                        self.byte(v);
                    }
                }
                b'*' => self.star = true,
                b'~' => self.char('\u{a0}'),
                b'_' => self.char('\u{2011}'),
                b'-' => {}
                b'\r' | b'\n' => self.word("par", None),
                b'\\' | b'{' | b'}' => self.byte(b),
                _ => {}
            }
            return Ok(());
        }
        let from = self.at;
        while self.d.get(self.at).is_some_and(u8::is_ascii_alphabetic) {
            self.at += 1;
        }
        let word = String::from_utf8_lossy(&self.d[from..self.at]).into_owned();
        let digits = self.at;
        if self.d.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        while self.d.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        let n = std::str::from_utf8(&self.d[digits..self.at])
            .ok()
            .and_then(|s| s.parse::<i64>().ok());
        if self.d.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        if word == "bin" {
            let len = usize::try_from(n.unwrap_or(0)).unwrap_or(0);
            let to = self.at.saturating_add(len).min(self.d.len());
            if let (Dest::Picture, Some((_, p))) = (self.state.dest, &mut self.pic) {
                p.hex.extend_from_slice(&self.d[self.at..to]);
            }
            self.at = to;
            return Ok(());
        }
        self.word(&word, n);
        Ok(())
    }
}

pub fn read(d: &[u8]) -> Result<Doc, String> {
    let state = State {
        c: fresh(),
        p: Para::default(),
        dest: Dest::Text,
        uc: 1,
        in_table: false,
        nested: 0,
        font: 0,
        page: 0,
        tab: TabKind::Left,
        leader: None,
        side: None,
        line: (0.0, true),
    };
    let mut r = Reader {
        d,
        at: 0,
        state,
        stack: Vec::new(),
        fonts: HashMap::new(),
        colors: Vec::new(),
        rgb: ([0; 3], false),
        flow: Flow::default(),
        flows: Vec::new(),
        row: RowDef::default(),
        fields: Vec::new(),
        pic: None,
        skip: 0,
        pending: None,
        doc: Doc {
            default_tab: 36.0,
            add_space: true,
            ..Doc::default()
        },
        section: Section {
            margin: [72.0, 90.0, 72.0, 90.0],
            ..Section::default()
        },
        star: false,
        page: 1252,
        notes: 0,
    };
    r.run()?;
    // A file cut short: what its open groups held is kept.
    while !r.stack.is_empty() {
        r.close_group();
    }
    r.end_section();
    let mut doc = r.doc;
    if doc.sections.len() > 1 && doc.sections.last().is_some_and(|s| s.blocks.is_empty()) {
        doc.sections.pop();
    }
    Ok(doc)
}
