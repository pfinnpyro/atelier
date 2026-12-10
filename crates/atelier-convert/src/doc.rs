//! Reads the binary Word format, as Word 97 and later write it (.doc, .dot).

use std::collections::HashMap;
use std::rc::Rc;

use crate::model::*;
use crate::rtf::{CellDef, Flow, RowDef, decode};
use crate::zip::{u16le, u32le};

const BAD: &str = "the document is damaged";

fn i16le(d: &[u8], i: usize) -> Option<i16> {
    u16le(d, i).map(|v| v as i16)
}

/// The compound file that holds the document's streams.
struct Compound {
    streams: HashMap<String, Vec<u8>>,
}

impl Compound {
    fn open(d: &[u8]) -> Option<Self> {
        let shift = u32::from(u16le(d, 30)?);
        if !matches!(shift, 9 | 12) {
            return None;
        }
        let size = 1usize << shift;
        let sector = |n: u32| {
            let at = (n as usize).checked_add(1)?.checked_mul(size)?;
            d.get(at..).map(|s| &s[..size.min(s.len())])
        };
        let most = d.len() / size + 1;
        let mut fat_sectors: Vec<u32> = (0..109)
            .filter_map(|i| u32le(d, 76 + i * 4))
            .filter(|s| *s < 0xffff_fffa)
            .collect();
        let mut next = u32le(d, 68)?;
        for _ in 0..most {
            let Some(s) = sector(next).filter(|_| next < 0xffff_fffa) else {
                break;
            };
            let n = size / 4 - 1;
            fat_sectors.extend(
                (0..n)
                    .filter_map(|i| u32le(s, i * 4))
                    .filter(|v| *v < 0xffff_fffa),
            );
            next = u32le(s, n * 4)?;
        }
        fat_sectors.truncate(most);
        let fat: Vec<u32> = fat_sectors
            .iter()
            .filter_map(|s| sector(*s))
            .flat_map(|s| (0..s.len() / 4).filter_map(move |i| u32le(s, i * 4)))
            .collect();
        let chain = |start: u32| {
            let (mut out, mut s) = (Vec::new(), start);
            for _ in 0..most {
                let Some(b) = sector(s).filter(|_| s < 0xffff_fffa) else {
                    break;
                };
                out.extend_from_slice(b);
                s = fat.get(s as usize).copied().unwrap_or(u32::MAX);
            }
            out
        };
        let dir = chain(u32le(d, 48)?);
        let cutoff = u32le(d, 56)?;
        let mini_fat = chain(u32le(d, 60)?);
        let mut root = Vec::new();
        let mut streams = HashMap::new();
        for e in dir.chunks_exact(128) {
            let len = usize::from(u16le(e, 64)?).clamp(2, 64) - 2;
            let units: Vec<u16> = (0..len / 2).filter_map(|i| u16le(e, i * 2)).collect();
            let name = String::from_utf16_lossy(&units);
            let (start, bytes) = (u32le(e, 116)?, u32le(e, 120)?);
            match e[66] {
                5 => root = chain(start),
                2 => {
                    let mut data = if bytes < cutoff {
                        let (mut out, mut s) = (Vec::new(), start as usize);
                        for _ in 0..root.len() / 64 + 1 {
                            let Some(b) = root.get(s.saturating_mul(64)..) else {
                                break;
                            };
                            out.extend_from_slice(&b[..b.len().min(64)]);
                            s = u32le(&mini_fat, s.saturating_mul(4))
                                .map_or(usize::MAX / 64, |v| v as usize);
                        }
                        out
                    } else {
                        chain(start)
                    };
                    data.truncate(bytes as usize);
                    // The document's own streams come before embedded ones'.
                    streams.entry(name).or_insert(data);
                }
                _ => {}
            }
        }
        Some(Compound { streams })
    }
}

/// The property changes in a list, each with its operand.
fn sprms(d: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(op) = u16le(d, at) {
        at += 2;
        let len = match op >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            _ if op == 0xd608 => {
                let n = usize::from(u16le(d, at).unwrap_or(0));
                at += 2;
                n.saturating_sub(1)
            }
            _ => {
                let n = usize::from(d.get(at).copied().unwrap_or(0));
                at += 1;
                if op == 0xc615 && n == 255 {
                    // Too long for its length byte: counted instead.
                    let del = usize::from(d.get(at).copied().unwrap_or(0));
                    let add = d.get(at + 1 + del * 4).copied().unwrap_or(0);
                    2 + del * 4 + usize::from(add) * 3
                } else {
                    n
                }
            }
        };
        let Some(v) = d.get(at..at + len) else {
            break;
        };
        out.push((op, v));
        at += len;
    }
    out
}

const ICO: [Option<Rgb>; 17] = [
    None,
    Some([0, 0, 0]),
    Some([0, 0, 255]),
    Some([0, 255, 255]),
    Some([0, 255, 0]),
    Some([255, 0, 255]),
    Some([255, 0, 0]),
    Some([255, 255, 0]),
    Some([255, 255, 255]),
    Some([0, 0, 128]),
    Some([0, 128, 128]),
    Some([0, 128, 0]),
    Some([128, 0, 128]),
    Some([128, 0, 0]),
    Some([128, 128, 0]),
    Some([128, 128, 128]),
    Some([192, 192, 192]),
];

fn ico(n: u8) -> Option<Rgb> {
    ICO.get(usize::from(n)).copied().flatten()
}

fn colorref(v: &[u8]) -> Option<Rgb> {
    match v {
        [_, _, _, 0xff, ..] => None,
        [r, g, b, ..] => Some([*r, *g, *b]),
        _ => None,
    }
}

/// An old border: width, kind, color, space.
fn brc80(v: &[u8]) -> Option<Option<Border>> {
    let [w, kind, color, space, ..] = *v else {
        return None;
    };
    if kind == 0xff && w == 0xff {
        return Some(None);
    }
    Some((kind != 0).then(|| Border {
        style: BorderStyle::Solid,
        width: (f64::from(w) / 8.0).clamp(0.25, 12.0),
        color: ico(color).unwrap_or_default(),
        space: f64::from(space & 31),
    }))
}

fn brc(v: &[u8]) -> Option<Option<Border>> {
    let (w, kind) = (*v.get(4)?, *v.get(5)?);
    Some((kind != 0 && kind != 0xff).then(|| Border {
        style: BorderStyle::Solid,
        width: (f64::from(w) / 8.0).clamp(0.25, 12.0),
        color: colorref(v).unwrap_or_default(),
        space: f64::from(v.get(6).copied().unwrap_or(0) & 31),
    }))
}

/// New shading: its ink, its ground and how much of each.
fn shd(v: &[u8]) -> Option<Rgb> {
    let back = colorref(v.get(4..8)?);
    match u16le(v, 8)? {
        1 => Some(colorref(v).unwrap_or([0; 3])),
        0xffff => None,
        _ => back,
    }
}

fn shd80(v: u16) -> Option<Rgb> {
    let (fore, back) = ((v & 31) as u8, ((v >> 5) & 31) as u8);
    match v >> 10 {
        1 => Some(ico(fore).unwrap_or([0; 3])),
        0x3f => None,
        _ => ico(back),
    }
}

#[derive(Clone, Default)]
struct Style {
    kind: u8,
    base: u16,
    para: Vec<u8>,
    char: Vec<u8>,
    table: Vec<u8>,
}

#[derive(Clone, Default)]
struct Level {
    start: i32,
    nfc: u8,
    follow: u8,
    legal: bool,
    para: Vec<u8>,
    char: Vec<u8>,
    text: Vec<u16>,
}

#[derive(Default)]
struct List {
    levels: Vec<Level>,
}

struct Piece {
    cp: u32,
    end: u32,
    fc: usize,
    narrow: bool,
    prm: Vec<u8>,
}

/// What a run of characters has beyond how it looks.
#[derive(Clone, Default)]
struct Extra {
    special: bool,
    picture: Option<u32>,
    data: bool,
    symbol: Option<(u16, u16)>,
    deleted: bool,
}

#[derive(Clone, Default)]
struct ParaExtra {
    in_table: bool,
    row_end: bool,
    depth: usize,
    inner_cell: bool,
    inner_row: bool,
    list: u16,
    level: usize,
}

struct FieldState {
    code: String,
    result: bool,
    live: Option<Field>,
    link: Option<Rc<str>>,
}

type Fkp = Vec<(u32, u32, Vec<u8>)>;

struct Reader {
    main: Vec<u8>,
    data: Vec<u8>,
    pieces: Vec<Piece>,
    chpx: Fkp,
    papx: Fkp,
    styles: Vec<Style>,
    fonts: Vec<String>,
    font: u16,
    lists: HashMap<i32, List>,
    /// Each list use: its list, and the starts it overrides.
    uses: Vec<(i32, HashMap<usize, i32>)>,
    counts: HashMap<(i32, usize), [Option<i32>; 9]>,
    notes: HashMap<u32, (u32, u32, bool)>,
    ends: Vec<Block>,
    note_count: usize,
    end_count: usize,
    mark: Option<String>,
    depth: usize,
    drawings: Drawings,
    /// Where the main text and the headers' text end.
    stories: [u32; 3],
    /// The current section's top and left margins, for shapes placed
    /// from them.
    margin: (f64, f64),
    /// Text boxes already set, so a box anchored again is not repeated.
    boxes_done: std::collections::HashSet<u32>,
    /// Text boxes met in a paragraph, set after it.
    boxes: Vec<Block>,
    doc: Doc,
}

impl Reader {
    fn locate(&self, cp: u32) -> Option<&Piece> {
        let i = self.pieces.partition_point(|p| p.end <= cp);
        self.pieces.get(i).filter(|p| p.cp <= cp)
    }

    fn fc(&self, cp: u32) -> Option<u32> {
        let p = self.locate(cp)?;
        let n = (cp - p.cp) as usize * if p.narrow { 1 } else { 2 };
        u32::try_from(p.fc + n).ok()
    }

    fn unit(&self, cp: u32) -> Option<u16> {
        let p = self.locate(cp)?;
        let n = (cp - p.cp) as usize;
        if p.narrow {
            let b = *self.main.get(p.fc + n)?;
            Some(decode(b, 1252) as u32 as u16)
        } else {
            u16le(&self.main, p.fc + n * 2)
        }
    }

    fn props(list: &Fkp, fc: u32) -> &[u8] {
        let i = list.partition_point(|r| r.1 <= fc);
        match list.get(i) {
            Some(r) if r.0 <= fc => &r.2,
            _ => &[],
        }
    }

    fn chain(&self, istd: u16) -> Vec<&Style> {
        let mut out = Vec::new();
        let mut i = istd;
        while let Some(s) = self.styles.get(usize::from(i)) {
            out.push(s);
            if s.base == 0xfff || out.len() > 32 {
                break;
            }
            i = s.base;
        }
        out.reverse();
        out
    }

    fn apply_char(&self, d: &[u8], c: &mut Char, x: &mut Extra, base: &Char) {
        for (op, v) in sprms(d) {
            let b = v.first().copied().unwrap_or(0);
            let w = u16le(v, 0).unwrap_or(0);
            let flag = |style: bool| match b {
                0x80 => style,
                0x81 => !style,
                v => v != 0,
            };
            match op {
                0x0835 => c.bold = flag(base.bold),
                0x0836 => c.italic = flag(base.italic),
                0x0837 | 0x2a53 => c.strike = flag(base.strike),
                0x083a => c.small_caps = flag(base.small_caps),
                0x083b => c.caps = flag(base.caps),
                0x083c => c.hidden = flag(base.hidden),
                0x2a3e => c.underline = b != 0,
                0x4a43 => c.size = (f64::from(w) / 2.0).clamp(1.0, 1638.0),
                0x2a42 => c.color = ico(b),
                0x6870 => c.color = colorref(v),
                0x2a48 => c.rise = [0, 1, -1].get(usize::from(b)).copied().unwrap_or(0),
                0x4a4f => {
                    if let Some(f) = self.fonts.get(usize::from(w)) {
                        c.font = f.clone();
                    }
                }
                0x8840 => c.spacing = f64::from(w as i16) / 20.0,
                0x2a0c => c.back = ico(b),
                0xca71 => c.back = shd(v),
                0x4866 => c.back = shd80(w),
                0x4a30 => {
                    let mut k = c.clone();
                    for s in self.chain(w).into_iter().filter(|s| s.kind == 2) {
                        self.apply_char(&s.char, &mut k, &mut Extra::default(), base);
                    }
                    *c = k;
                }
                0x0855 => x.special = b != 0,
                0x6a03 => x.picture = u32le(v, 0),
                0x0806 => x.data = b != 0,
                0x6a09 => x.symbol = u16le(v, 2).map(|s| (w, s)),
                0x0800 => x.deleted = b != 0,
                _ => {}
            }
        }
    }

    fn apply_para(&self, d: &[u8], p: &mut Para, x: &mut ParaExtra) {
        for (op, v) in sprms(d) {
            let b = v.first().copied().unwrap_or(0);
            let tw = i16le(v, 0).map_or(0.0, |v| f64::from(v) / 20.0);
            match op {
                0x2403 | 0x2461 => {
                    p.align = match b {
                        1 => Align::Center,
                        2 => Align::Right,
                        3..=5 => Align::Justify,
                        _ => Align::Left,
                    }
                }
                0x845e | 0x840f => p.left = tw,
                0x845d | 0x840e => p.right = tw,
                0x8460 | 0x8411 => p.first = tw,
                0xa413 => p.before = tw.max(0.0),
                0xa414 => p.after = tw.max(0.0),
                0x245b if b != 0 => p.before = 14.0,
                0x245c if b != 0 => p.after = 14.0,
                0x6412 => {
                    p.leading = match (tw, i16le(v, 2) == Some(1)) {
                        (l, true) => Leading::Multiple((l / 12.0).clamp(0.06, 132.0)),
                        (l, false) if l < 0.0 => Leading::Exact(-l),
                        (l, false) => Leading::AtLeast(l),
                    }
                }
                0x2405 => p.keep_lines = b != 0,
                0x2406 => p.keep_next = b != 0,
                0x2407 => p.page_break = b != 0,
                0x2431 => p.widow = b != 0,
                0x246d => p.contextual = b != 0,
                0x2416 => x.in_table = b != 0,
                0x2417 => x.row_end = b != 0,
                0x6649 => x.depth = u32le(v, 0).unwrap_or(0).min(12) as usize,
                0x244b => x.inner_cell = b != 0,
                0x244c => x.inner_row = b != 0,
                0x260a => x.level = usize::from(b.min(8)),
                0x460b => x.list = u16le(v, 0).unwrap_or(0),
                0x6424..=0x6427 => {
                    if let Some(n) = brc80(v) {
                        p.borders[usize::from(op - 0x6424)] = n;
                    }
                }
                0xc64e..=0xc651 => {
                    if let Some(n) = brc(v) {
                        p.borders[usize::from(op - 0xc64e)] = n;
                    }
                }
                0xc64d => p.shade = shd(v),
                0x442d => p.shade = u16le(v, 0).and_then(shd80),
                0xc60d | 0xc615 => {
                    let del = usize::from(b);
                    let close = if op == 0xc615 { 4 } else { 2 };
                    for i in 0..del {
                        if let Some(at) = i16le(v, 1 + i * 2) {
                            let at = f64::from(at) / 20.0;
                            p.tabs.retain(|t| (t.at - at).abs() > 1.3);
                        }
                    }
                    let from = 1 + del * close;
                    let add = usize::from(v.get(from).copied().unwrap_or(0));
                    for i in 0..add {
                        let (Some(at), Some(k)) =
                            (i16le(v, from + 1 + i * 2), v.get(from + 1 + add * 2 + i))
                        else {
                            break;
                        };
                        let at = f64::from(at) / 20.0;
                        p.tabs.retain(|t| (t.at - at).abs() > 0.05);
                        let kind = match k & 7 {
                            1 => TabKind::Center,
                            2 => TabKind::Right,
                            3 => TabKind::Decimal,
                            4 => continue,
                            _ => TabKind::Left,
                        };
                        let leader = [None, Some('.'), Some('-'), Some('_'), Some('_'), Some('.')]
                            .get(usize::from(k >> 3 & 7))
                            .copied()
                            .flatten();
                        p.tabs.push(Tab { at, kind, leader });
                    }
                    p.tabs.sort_by(|a, b| a.at.total_cmp(&b.at));
                }
                _ => {}
            }
        }
    }

    fn apply_row(&mut self, d: &[u8], row: &mut RowDef) {
        for (op, v) in sprms(d) {
            let b = v.first().copied().unwrap_or(0);
            let tw = i16le(v, 0).map_or(0.0, |v| f64::from(v) / 20.0);
            match op {
                0x563a => {
                    let list: Vec<Vec<u8>> = self
                        .chain(u16le(v, 0).unwrap_or(0xfff))
                        .into_iter()
                        .filter(|s| s.kind == 3)
                        .map(|s| s.table.clone())
                        .collect();
                    for t in list {
                        self.apply_row(&t, row);
                    }
                }
                0x5400 | 0x548a => {
                    row.align = match b {
                        1 => Align::Center,
                        2 => Align::Right,
                        _ => Align::Left,
                    }
                }
                0x9602 => row.gap = tw,
                0x9407 => row.height = tw,
                0x3404 => row.header = b != 0,
                0x3403 | 0x3466 => row.whole = b != 0,
                0xd605 => {
                    for (i, b) in v.chunks_exact(4).take(6).enumerate() {
                        row.borders[i] = brc80(b).flatten();
                    }
                }
                0xd613 => {
                    for (i, b) in v.chunks_exact(8).take(6).enumerate() {
                        row.borders[i] = brc(b).flatten();
                    }
                }
                0xd608 => {
                    let n = usize::from(b).min(64);
                    let at = |i: usize| i16le(v, 1 + i * 2).map_or(0.0, |v| f64::from(v) / 20.0);
                    row.left = at(0);
                    row.cells = (0..n)
                        .map(|i| {
                            let tc = v.get(1 + (n + 1) * 2 + i * 20..).unwrap_or(&[]);
                            let f = u16le(tc, 0).unwrap_or(0);
                            let mut c = CellDef {
                                right: at(i + 1),
                                joined: f & 3 == 1,
                                merge: match f >> 5 & 3 {
                                    1 => Merge::Continue,
                                    3 => Merge::Start,
                                    _ => Merge::None,
                                },
                                valign: match f >> 7 & 3 {
                                    1 => VAlign::Middle,
                                    2 => VAlign::Bottom,
                                    _ => VAlign::Top,
                                },
                                ..CellDef::default()
                            };
                            for (k, border) in c.borders.iter_mut().enumerate() {
                                let b = tc.get(4 + k * 4..8 + k * 4).unwrap_or(&[]);
                                *border = brc80(b).flatten();
                            }
                            c
                        })
                        .collect();
                }
                0xd612 | 0xd616 | 0xd60c => {
                    let from = match op {
                        0xd612 => 0,
                        0xd616 => 22,
                        _ => 44,
                    };
                    for (c, s) in row.cells.iter_mut().skip(from).zip(v.chunks_exact(10)) {
                        c.shade = shd(s);
                    }
                }
                0xd609 => {
                    for (c, s) in row.cells.iter_mut().zip(v.chunks_exact(2)) {
                        c.shade = c.shade.or(u16le(s, 0).and_then(shd80));
                    }
                }
                0xd634 | 0xd632 => {
                    let [first, last, sides, unit, ..] = *v else {
                        continue;
                    };
                    let w = u16le(v, 4).map_or(0.0, |w| f64::from(w) / 20.0);
                    if unit != 3 {
                        continue;
                    }
                    let some = if op == 0xd634 {
                        0..row.cells.len()
                    } else {
                        usize::from(first)..usize::from(last).min(row.cells.len())
                    };
                    for c in row.cells.get_mut(some).into_iter().flatten() {
                        for (k, pad) in c.pad.iter_mut().enumerate() {
                            if sides & 1 << k != 0 {
                                *pad = Some(w);
                            }
                        }
                    }
                    if op == 0xd634 && sides & 2 != 0 {
                        row.gap = w;
                    }
                }
                0xd62f | 0xd620 => {
                    let [first, last, sides, ..] = *v else {
                        continue;
                    };
                    let rest = v.get(3..).unwrap_or(&[]);
                    let new = if op == 0xd62f { brc(rest) } else { brc80(rest) };
                    let some = usize::from(first)..usize::from(last).min(row.cells.len());
                    for c in row.cells.get_mut(some).into_iter().flatten() {
                        for (k, border) in c.borders.iter_mut().enumerate() {
                            if sides & 1 << k != 0 {
                                *border = new.flatten();
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn picture(&mut self, at: u32) -> Option<Inline> {
        let d = self.data.get(at as usize..)?;
        let len = (u32le(d, 0)? as usize).min(d.len());
        let head = usize::from(u16le(d, 4)?);
        let kind = u16le(d, 6)?;
        let size = |goal: usize, scale: usize| {
            let g = f64::from(i16le(d, goal)?) / 20.0;
            let k = f64::from(u16le(d, scale)?) / 1000.0;
            Some(if k > 0.0 { g * k } else { g })
        };
        let (width, height) = (size(28, 32)?, size(30, 34)?);
        let mut body = d.get(head..len)?;
        if kind == 0x66 {
            body = body.get(1 + usize::from(*body.first()?)..)?;
        }
        // Older pictures are a WMF as it is, named by its mapping mode.
        let found = if (1..=8).contains(&kind) && crate::metafile::is_metafile(body) {
            Some(body.to_vec())
        } else {
            blip(body, 0)
        };
        match found {
            Some(data) => Some(Inline::Image(Image {
                data: data.into(),
                width,
                height,
                place: None,
            })),
            None => {
                self.doc
                    .warn("A picture (EMF, WMF or drawn) could not be read and was left out.");
                None
            }
        }
    }

    fn label(&mut self, lfo: u16, lvl: usize) -> Option<(String, Level)> {
        let i = usize::from(lfo).checked_sub(1)?;
        let (lsid, over) = self.uses.get(i)?.clone();
        let list = self.lists.get(&lsid)?;
        let level = list.levels.get(lvl)?.clone();
        // A use that overrides its start counts on its own.
        let key = (lsid, if over.is_empty() { usize::MAX } else { i });
        let start = |l: usize| {
            over.get(&l)
                .copied()
                .or_else(|| list.levels.get(l).map(|l| l.start))
                .unwrap_or(1)
        };
        let counts = self.counts.entry(key).or_default();
        counts[lvl] = Some(counts[lvl].map_or(start(lvl), |n| n.saturating_add(1)));
        for c in counts.iter_mut().skip(lvl + 1) {
            *c = None;
        }
        let mut text = String::new();
        for u in &level.text {
            match usize::from(*u) {
                k @ 0..=8 => {
                    let n = counts[k].unwrap_or(start(k)).max(0) as usize;
                    let nfc = if level.legal {
                        0
                    } else {
                        list.levels.get(k).map_or(0, |l| l.nfc)
                    };
                    match nfc {
                        0..=4 => text.push_str(&number(n, nfc)),
                        22 => text.push_str(&format!("{n:02}")),
                        23 | 255 => {}
                        _ => text.push_str(&n.to_string()),
                    }
                }
                _ => text.extend(char::from_u32(u32::from(*u))),
            }
        }
        Some((text, level))
    }

    /// The blocks between two positions.
    fn blocks(&mut self, from: u32, to: u32) -> Result<Vec<Block>, String> {
        if self.depth >= 8 {
            return Err(BAD.into());
        }
        self.depth += 1;
        let made = self.blocks_in(from, to);
        self.depth -= 1;
        made
    }

    fn blocks_in(&mut self, from: u32, to: u32) -> Result<Vec<Block>, String> {
        let mut flow = Flow::default();
        let mut fields: Vec<FieldState> = Vec::new();
        let mut cp = from;
        while cp < to {
            // A paragraph ends at its mark, a cell's, or a page break's.
            let mut end = cp;
            let mut stop = 0;
            while end < to {
                let u = self.unit(end).ok_or(BAD)?;
                end += 1;
                if matches!(u, 0x0d | 0x07 | 0x0c) {
                    stop = u;
                    break;
                }
            }
            self.paragraph(cp, end, stop, &mut flow, &mut fields)?;
            cp = end;
        }
        flow.close(0);
        Ok(std::mem::take(&mut flow.done))
    }

    fn paragraph(
        &mut self,
        from: u32,
        end: u32,
        stop: u16,
        flow: &mut Flow,
        fields: &mut Vec<FieldState>,
    ) -> Result<(), String> {
        let fc = self.fc(end - 1).ok_or(BAD)?;
        let papx = Self::props(&self.papx, fc).to_vec();
        let istd = u16le(&papx, 0).unwrap_or(0);
        let own = papx.get(2..).unwrap_or(&[]);
        let mut p = Para {
            widow: false,
            style: istd.to_string(),
            ..Para::default()
        };
        let mut x = ParaExtra::default();
        let mut base = Char {
            font: self
                .fonts
                .get(usize::from(self.font))
                .cloned()
                .unwrap_or_else(|| "Times New Roman".into()),
            ..Char::default()
        };
        let none = Char::default();
        for s in self.chain(istd) {
            let was = (x.list, x.level);
            let mut probe = x.clone();
            self.apply_para(&s.para, &mut Para::default(), &mut probe);
            if probe.list != 0 && (probe.list, probe.level) != was {
                self.list_indent(&probe, &mut p);
            }
            self.apply_para(&s.para, &mut p, &mut x);
            let b = base.clone();
            self.apply_char(
                &s.char,
                &mut base,
                &mut Extra::default(),
                &if s.kind == 1 { none.clone() } else { b },
            );
        }
        let mut probe = x.clone();
        self.apply_para(own, &mut Para::default(), &mut probe);
        if probe.list != 0 && (probe.list, probe.level) != (x.list, x.level) {
            self.list_indent(&probe, &mut p);
        }
        self.apply_para(own, &mut p, &mut x);
        if let Some(piece) = self.locate(end - 1) {
            let prm = piece.prm.clone();
            self.apply_para(&prm, &mut p, &mut x);
        }

        let depth = match (x.in_table, x.depth) {
            (false, 0) => 0,
            (_, d) => d.max(1),
        };
        // The mark that ends a row has the row's shape.
        if (x.row_end && stop == 0x07) || (x.inner_row && x.depth > 1) {
            let mut row = RowDef::default();
            self.apply_row(own, &mut row);
            flow.end_row(depth.max(1), row);
            return Ok(());
        }

        let mut runs: Vec<Inline> = Vec::new();
        let mut cp = from;
        let mut high = None;
        let mut style: (u32, Rc<Char>, Extra) = (0, Rc::new(base.clone()), Extra::default());
        let mut broke = false;
        while cp < end {
            let u = self.unit(cp).ok_or(BAD)?;
            let fc = self.fc(cp).ok_or(BAD)?;
            if fc >= style.0 || cp == from {
                let i = self.chpx.partition_point(|r| r.1 <= fc);
                let (until, props) = match self.chpx.get(i) {
                    Some(r) if r.0 <= fc => (r.1, r.2.clone()),
                    Some(r) => (r.0, Vec::new()),
                    None => (u32::MAX, Vec::new()),
                };
                let piece = self.locate(cp).ok_or(BAD)?;
                let width = if piece.narrow { 1 } else { 2 };
                let last = piece.fc as u32 + (piece.end - piece.cp) * width;
                let prm = piece.prm.clone();
                let (mut c, mut e) = (base.clone(), Extra::default());
                self.apply_char(&props, &mut c, &mut e, &base);
                self.apply_char(&prm, &mut c, &mut e, &base);
                style = (until.min(last), Rc::new(c), e);
            }
            // A new piece may go back in the file.
            if self.locate(cp + 1).map(|p| p.cp) == Some(cp + 1) {
                style.0 = 0;
            }
            cp += 1;
            let (c, e) = (style.1.clone(), style.2.clone());
            if cp == end && stop != 0 {
                if stop == 0x0c && !x.row_end {
                    broke = true;
                }
                break;
            }
            if e.deleted {
                continue;
            }
            let link = fields.iter().rev().find_map(|f| f.link.clone());
            let c = match link {
                Some(l) => Rc::new(Char {
                    link: Some(l),
                    ..(*c).clone()
                }),
                None => c,
            };
            match u {
                0x13 => {
                    fields.push(FieldState {
                        code: String::new(),
                        result: false,
                        live: None,
                        link: None,
                    });
                    continue;
                }
                0x14 | 0x15 => {
                    if let Some(f) = fields.last_mut().filter(|f| !f.result) {
                        f.result = true;
                        let word = f.code.split_whitespace().next().unwrap_or("");
                        match word.to_uppercase().as_str() {
                            "PAGE" => f.live = Some(Field::Page),
                            "NUMPAGES" => f.live = Some(Field::Pages),
                            "HYPERLINK" if !f.code.contains("\\l") => {
                                f.link = f.code.split('"').nth(1).map(Rc::from);
                            }
                            _ => {}
                        }
                    }
                    if u == 0x15 {
                        if let Some(f) = fields.pop() {
                            let shown = fields.iter().all(|f| f.result && f.live.is_none());
                            if let (Some(l), true) = (f.live, shown) {
                                runs.push(Inline::Field(l, c));
                            }
                        }
                    }
                    continue;
                }
                _ => {}
            }
            if let Some(f) = fields.last_mut().filter(|f| !f.result) {
                if f.code.len() < 8192 {
                    f.code.extend(char::from_u32(u32::from(u)));
                }
                continue;
            }
            if fields.iter().any(|f| !f.result || f.live.is_some()) {
                continue;
            }
            if let (Some((font, code)), true) = (e.symbol, e.special && u == 0x28) {
                let s = Char {
                    font: self
                        .fonts
                        .get(usize::from(font))
                        .cloned()
                        .unwrap_or_else(|| "Symbol".into()),
                    ..(*c).clone()
                };
                let ch = char::from_u32(u32::from(code)).unwrap_or(' ');
                runs.push(Inline::Text(ch.to_string(), Rc::new(s)));
                continue;
            }
            match u {
                0x01 if e.special => {
                    if let Some(at) = e.picture.filter(|_| !e.data) {
                        runs.extend(self.picture(at));
                    }
                }
                0x02 if e.special => {
                    // Notes hold no notes of their own.
                    let note = self.notes.get(&(cp - 1)).filter(|_| self.mark.is_none());
                    if let Some((a, b, is_end)) = note.copied() {
                        self.note(a, b, is_end, &c, &mut runs)?;
                    } else if let Some(m) = self.mark.clone() {
                        let mut s = (*c).clone();
                        s.rise = 1;
                        runs.push(Inline::Text(m, Rc::new(s)));
                    }
                }
                0x08 if e.special => self.drawing(cp - 1, &mut runs)?,
                0x09 => runs.push(Inline::Tab(c)),
                0x0b => runs.push(Inline::Break(Break::Line)),
                0x0e => runs.push(Inline::Break(Break::Column)),
                0x1e => push(&mut runs, '\u{2011}', c),
                0xd800..=0xdbff => high = Some(u),
                0xdc00..=0xdfff => {
                    let pair = high.take().map(|h| char::decode_utf16([h, u]).next());
                    if let Some(Some(Ok(ch))) = pair {
                        push(&mut runs, ch, c);
                    }
                }
                0..=0x1f => {}
                u => push(&mut runs, char::from_u32(u32::from(u)).unwrap_or(' '), c),
            }
        }

        if x.list != 0 && x.list != 0x7ff {
            if let Some((text, level)) = self.label(x.list, x.level) {
                let mut c = (*style.1).clone();
                c.underline = false;
                c.hidden = false;
                let b = c.clone();
                self.apply_char(&level.char, &mut c, &mut Extra::default(), &b);
                if !text.is_empty() {
                    p.label = Some(Label {
                        text,
                        char: Rc::new(c),
                        tab: level.follow == 0,
                    });
                }
            }
        }
        p.mark = Rc::new(Char {
            hidden: false,
            ..(*style.1).clone()
        });
        if broke {
            // What ends at a break alone makes no line of its own.
            if runs.is_empty() && p.label.is_none() {
                flow.add(
                    depth,
                    Block::Para(Para {
                        runs: vec![Inline::Break(Break::Page)],
                        ..p
                    }),
                );
                for b in std::mem::take(&mut self.boxes) {
                    flow.add(depth, b);
                }
                return Ok(());
            }
            runs.push(Inline::Break(Break::Page));
        }
        p.runs = runs;
        flow.add(depth, Block::Para(p));
        for b in std::mem::take(&mut self.boxes) {
            flow.add(depth, b);
        }
        if stop == 0x07 || (x.inner_cell && x.depth > 1) {
            flow.end_cell();
        }
        Ok(())
    }

    /// A floating shape anchored at a character: its picture, placed or set
    /// in the text, and the text of a text box, set after the paragraph.
    fn drawing(&mut self, cp: u32, runs: &mut Vec<Inline>) -> Result<(), String> {
        let [text, ftn, hdd] = self.stories;
        let (k, at) = if cp < text {
            (0, cp)
        } else if cp >= text.saturating_add(ftn)
            && cp < text.saturating_add(ftn).saturating_add(hdd)
        {
            (1, cp.saturating_sub(text).saturating_sub(ftn))
        } else {
            return Ok(());
        };
        let Some(spa) = self.drawings.anchors[k].get(&at).copied() else {
            self.doc.warn("Drawn shapes were left out.");
            return Ok(());
        };
        let picture = self.drawings.shapes[k]
            .get(&spa.spid)
            .copied()
            .and_then(|(i, cropped)| Some((self.drawings.blips.get(i)?.clone()?, cropped)));
        // A shape with a picture is that picture: the story it may also
        // have holds the embedded object (a chart) the picture shows.
        if picture.is_none()
            && let Some(&(from, to)) = self.drawings.boxes[k].get(&spa.spid)
        {
            if self.boxes_done.insert(spa.spid) {
                let saved = std::mem::take(&mut self.boxes);
                let blocks = self.blocks(from, to);
                self.boxes = saved;
                match blocks {
                    Ok(blocks) => {
                        self.boxes.extend(blocks);
                        self.doc
                            .warn("Drawn shapes were left out; the text in them is kept in line.");
                    }
                    Err(_) => self
                        .doc
                        .warn("A text box could not be read and was left out."),
                }
            }
            return Ok(());
        }
        let Some((data, cropped)) = picture else {
            self.doc.warn("Drawn shapes were left out.");
            return Ok(());
        };
        if cropped {
            self.doc.warn("A cropped picture is shown whole.");
        }
        let tw = |v: i32| f64::from(v) / 20.0;
        let (width, height) = (
            tw(spa.right.saturating_sub(spa.left)).clamp(1.0, 14_400.0),
            tw(spa.bottom.saturating_sub(spa.top)).clamp(1.0, 14_400.0),
        );
        // Measured from: 0 the margin, 1 the page, 2 the column or paragraph.
        let (bx, by, wrap) = (
            (spa.flags >> 1) & 3,
            (spa.flags >> 3) & 3,
            (spa.flags >> 5) & 15,
        );
        let place = (wrap == 3).then(|| Place {
            x: tw(spa.left) + if bx == 0 { self.margin.1 } else { 0.0 },
            y: tw(spa.top) + if by == 0 { self.margin.0 } else { 0.0 },
            from_page_x: bx != 2,
            from_page_y: by != 2,
        });
        if place.is_none() {
            self.doc
                .warn("Text does not wrap around floating pictures; they are set in the text.");
        }
        runs.push(Inline::Image(Image {
            data,
            width,
            height,
            place,
        }));
        Ok(())
    }

    fn list_indent(&self, x: &ParaExtra, p: &mut Para) {
        let level = usize::from(x.list)
            .checked_sub(1)
            .and_then(|i| self.uses.get(i))
            .and_then(|u| self.lists.get(&u.0))
            .and_then(|l| l.levels.get(x.level));
        if let Some(l) = level {
            self.apply_para(&l.para, p, &mut ParaExtra::default());
        }
    }

    fn note(
        &mut self,
        from: u32,
        to: u32,
        end: bool,
        c: &Rc<Char>,
        runs: &mut Vec<Inline>,
    ) -> Result<(), String> {
        let mark = if end {
            self.end_count += 1;
            number(self.end_count, 2)
        } else {
            self.note_count += 1;
            self.note_count.to_string()
        };
        let was = self.mark.replace(mark.clone());
        let blocks = self.blocks(from, to)?;
        self.mark = was;
        if end {
            self.ends.extend(blocks);
            let mut s = (**c).clone();
            s.rise = 1;
            runs.push(Inline::Text(mark, Rc::new(s)));
        } else {
            let i = self.doc.notes.len();
            self.doc.notes.push(blocks);
            runs.push(Inline::Note(mark, i, c.clone()));
        }
        Ok(())
    }

    fn section(&mut self, sepx: &[u8]) -> Section {
        let mut s = Section {
            margin: [72.0, 90.0, 72.0, 90.0],
            ..Section::default()
        };
        let mut restart = false;
        let mut first = 1;
        for (op, v) in sprms(sepx) {
            let b = v.first().copied().unwrap_or(0);
            let tw = i16le(v, 0).map_or(0.0, |v| f64::from(v) / 20.0);
            match op {
                0xb01f => s.width = tw.clamp(36.0, 14_400.0),
                0xb020 => s.height = tw.clamp(36.0, 14_400.0),
                0xb021 => s.margin[1] = tw,
                0xb022 => s.margin[3] = tw,
                0x9023 => s.margin[0] = tw.abs(),
                0x9024 => s.margin[2] = tw.abs(),
                0xb017 => s.header_at = tw,
                0xb018 => s.footer_at = tw,
                0x300a => s.title_page = b != 0,
                0x3009 => s.continuous = b == 0,
                0x500b => s.columns = usize::from(u16le(v, 0).unwrap_or(0)).min(44) + 1,
                0x900c => s.column_gap = tw.max(0.0),
                0x3011 => restart = b != 0,
                0x501c => first = usize::from(u16le(v, 0).unwrap_or(1)),
                _ => {}
            }
        }
        s.first_number = restart.then_some(first);
        s
    }
}

fn push(runs: &mut Vec<Inline>, ch: char, c: Rc<Char>) {
    if let Some(Inline::Text(t, s)) = runs.last_mut() {
        if Rc::ptr_eq(s, &c) || *s == c {
            t.push(ch);
            return;
        }
    }
    runs.push(Inline::Text(ch.to_string(), c));
}

/// Where a floating shape is anchored: its id, its box in twips, and how
/// that box is measured and wrapped.
#[derive(Clone, Copy)]
struct Spa {
    spid: u32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    flags: u16,
}

/// The floating shapes of the main text and of the headers: their anchors
/// by character position, the picture each shape shows, and the text box
/// stories by shape.
#[derive(Default)]
struct Drawings {
    anchors: [HashMap<u32, Spa>; 2],
    /// For each shape: its picture's place in the store, and whether it
    /// is cropped.
    shapes: [HashMap<u32, (usize, bool)>; 2],
    blips: Vec<Option<Rc<[u8]>>>,
    /// Each text box's story, from and to, by shape.
    boxes: [HashMap<u32, (u32, u32)>; 2],
}

/// The records of an OfficeArt list: each one's version and instance, its
/// kind, and its body.
fn records(d: &[u8]) -> impl Iterator<Item = (u16, u16, &[u8])> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let (head, kind, len) = (u16le(d, at)?, u16le(d, at + 2)?, u32le(d, at + 4)?);
        let body = d.get(at + 8..)?;
        let body = &body[..(len as usize).min(body.len())];
        at = at.checked_add(8)?.checked_add(len as usize)?;
        Some((head, kind, body))
    })
    .take(1 << 16)
}

/// Each shape in a drawing with the picture it shows, looking into groups.
fn shapes(d: &[u8], depth: usize, out: &mut HashMap<u32, (usize, bool)>) {
    if depth > 8 {
        return;
    }
    for (_, kind, body) in records(d) {
        match kind {
            0xf002 | 0xf003 => shapes(body, depth + 1, out),
            0xf004 => {
                let (mut spid, mut pib, mut cropped) = (None, None, false);
                for (head, kind, b) in records(body) {
                    match kind {
                        0xf00a => spid = u32le(b, 0),
                        0xf00b | 0xf122 => {
                            for i in 0..usize::from(head >> 4) {
                                let (Some(id), Some(v)) = (u16le(b, i * 6), u32le(b, i * 6 + 2))
                                else {
                                    break;
                                };
                                match id & 0x3fff {
                                    0x104 => pib = Some(v as usize),
                                    0x100..=0x103 if v != 0 => cropped = true,
                                    _ => {}
                                }
                            }
                        }
                        0xf003 => shapes(b, depth + 1, out),
                        _ => {}
                    }
                }
                if let (Some(s), Some(p)) = (spid, pib.filter(|p| *p > 0)) {
                    out.insert(s, (p - 1, cropped));
                }
            }
            _ => {}
        }
    }
}

impl Drawings {
    fn read<'d>(main: &[u8], part: &dyn Fn(usize) -> &'d [u8], stories: [u32; 2]) -> Self {
        let mut out = Drawings::default();
        // The anchors: positions, then 26 bytes for each.
        for (k, i) in [40, 41].into_iter().enumerate() {
            let plc = part(i);
            let n = plc.len().saturating_sub(4) / 30;
            for j in 0..n {
                let at = (n + 1) * 4 + j * 26;
                let int = |o: usize| u32le(plc, at + o).map(|v| v as i32);
                if let (Some(cp), Some(spid), Some(left), Some(top), Some(right), Some(bottom)) = (
                    u32le(plc, j * 4),
                    u32le(plc, at),
                    int(4),
                    int(8),
                    int(12),
                    int(16),
                ) {
                    let flags = u16le(plc, at + 20).unwrap_or(0);
                    out.anchors[k].insert(
                        cp,
                        Spa {
                            spid,
                            left,
                            top,
                            right,
                            bottom,
                            flags,
                        },
                    );
                }
            }
        }
        // The drawing group with the picture store, then each drawing
        // with a byte saying whose it is.
        let dgg = part(50);
        let mut at = 0usize;
        let mut first = true;
        for _ in 0..64 {
            let Some(len) = u32le(dgg, at + 4) else { break };
            let body = dgg.get(at + 8..).unwrap_or(&[]);
            let body = &body[..(len as usize).min(body.len())];
            if first {
                first = false;
                for (_, kind, b) in records(body) {
                    if kind != 0xf001 {
                        continue;
                    }
                    for (_, kind, bse) in records(b) {
                        if kind != 0xf007 {
                            out.blips.push(None);
                            continue;
                        }
                        let name = usize::from(bse.get(33).copied().unwrap_or(0));
                        let size = u32le(bse, 20).unwrap_or(0) as usize;
                        let found = bse
                            .get(36 + name..)
                            .filter(|b| b.len() >= 8)
                            .and_then(|b| blip(b, 0))
                            .or_else(|| {
                                let at = u32le(bse, 28)? as usize;
                                blip(main.get(at..at.checked_add(size)?)?, 0)
                            });
                        out.blips.push(found.map(Rc::from));
                    }
                }
                at = at.saturating_add(8).saturating_add(len as usize);
            } else {
                let whose = usize::from(dgg.get(at.wrapping_sub(1)).copied().unwrap_or(0).min(1));
                shapes(
                    dgg.get(at..at.saturating_add(8).saturating_add(len as usize))
                        .unwrap_or(&[]),
                    0,
                    &mut out.shapes[whose],
                );
                at = at.saturating_add(8).saturating_add(len as usize);
            }
            // The next drawing's owner byte.
            at = at.saturating_add(1);
            if at >= dgg.len() {
                break;
            }
        }
        // The text box stories: positions, then 22 bytes for each, whose
        // shape id is at 14.
        for (k, i) in [56, 58].into_iter().enumerate() {
            let plc = part(i);
            let n = plc.len().saturating_sub(4) / 26;
            for j in 0..n {
                let (Some(a), Some(b), Some(lid)) = (
                    u32le(plc, j * 4),
                    u32le(plc, j * 4 + 4),
                    u32le(plc, (n + 1) * 4 + j * 22 + 14),
                ) else {
                    break;
                };
                if b > a {
                    let base = stories[k];
                    out.boxes[k].insert(lid, (base.saturating_add(a), base.saturating_add(b)));
                }
            }
        }
        out
    }
}

/// The first picture in a drawing's records.
fn blip(d: &[u8], depth: usize) -> Option<Vec<u8>> {
    let mut at = 0;
    while let (Some(head), Some(kind), Some(len)) =
        (u16le(d, at), u16le(d, at + 2), u32le(d, at + 4))
    {
        let body = d.get(at + 8..)?;
        let body = &body[..(len as usize).min(body.len())];
        let instance = head >> 4;
        let one = |odd: bool| body.get(if odd { 33 } else { 17 }..).map(<[u8]>::to_vec);
        let found = match kind {
            0xf01e => one(instance == 0x6e1),
            // EMF and WMF: a header of their own after the identifiers,
            // and the picture packed unless it says not.
            0xf01a | 0xf01b => {
                let odd = matches!(instance, 0x3d5 | 0x217);
                let head = body.get(if odd { 32 } else { 16 }..)?;
                let size = (u32le(head, 0)? as usize).min(crate::metafile::MAX_BYTES);
                let data = head.get(34..)?;
                match head.get(32)? {
                    0 => atelier_filters::inflate_limited(data.get(2..)?, size).ok(),
                    _ => Some(data.to_vec()),
                }
                .filter(|m| crate::metafile::is_metafile(m))
            }
            0xf01d | 0xf02a => one(matches!(instance, 0x46b | 0x6e3)),
            0xf01f => one(instance == 0x7a9).map(|dib| {
                let h = u32le(&dib, 0).unwrap_or(40) as usize;
                let colors = match (u32le(&dib, 32), u16le(&dib, 14)) {
                    (Some(0), Some(b @ (1 | 4 | 8))) => 1usize << b,
                    (Some(n), _) => (n as usize).min(256),
                    _ => 0,
                };
                let mut f = b"BM\0\0\0\0\0\0\0\0".to_vec();
                f.extend(((14 + h + colors * 4) as u32).to_le_bytes());
                f.extend(dib);
                f
            }),
            0xf007 => {
                let name = usize::from(body.get(33).copied().unwrap_or(0));
                body.get(36 + name..).and_then(|b| blip(b, depth + 1))
            }
            0xf000..=0xf003 if depth < 6 => blip(body, depth + 1),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
        at = at.checked_add(8)?.checked_add(len as usize)?;
    }
    None
}

fn level(d: &[u8], at: &mut usize) -> Option<Level> {
    let h = d.get(*at..*at + 28)?;
    let (chpx, papx) = (usize::from(h[24]), usize::from(h[25]));
    let mut i = *at + 28;
    let para = d.get(i..i + papx)?.to_vec();
    i += papx;
    let char = d.get(i..i + chpx)?.to_vec();
    i += chpx;
    let n = usize::from(u16le(d, i)?);
    let text = (0..n).filter_map(|k| u16le(d, i + 2 + k * 2)).collect();
    *at = i + 2 + n * 2;
    Some(Level {
        start: u32le(h, 0)? as i32,
        nfc: h[4],
        follow: h[15],
        legal: h[5] & 4 != 0,
        para,
        char,
        text,
    })
}

fn styles(d: &[u8]) -> Option<(Vec<Style>, u16)> {
    let head = usize::from(u16le(d, 0)?);
    let count = usize::from(u16le(d, 2)?);
    let fixed = usize::from(u16le(d, 4)?);
    let font = u16le(d, 14).unwrap_or(0);
    let mut at = 2 + head;
    let mut out = Vec::new();
    for _ in 0..count {
        let Some(len) = u16le(d, at).map(usize::from) else {
            break;
        };
        at += 2;
        let s = d.get(at..at + len).unwrap_or(&[]);
        at += len;
        let mut style = Style {
            base: 0xfff,
            ..Style::default()
        };
        if let (Some(a), Some(b)) = (u16le(s, 2), u16le(s, 4)) {
            style.kind = (a & 15) as u8;
            style.base = a >> 4;
            let parts = b & 15;
            let name = usize::from(u16le(s, fixed).unwrap_or(0));
            let mut i = fixed + 2 + name * 2 + 2;
            for k in 0..parts {
                let Some(n) = u16le(s, i).map(usize::from) else {
                    break;
                };
                let part = s.get(i + 2..i + 2 + n).unwrap_or(&[]);
                i += 2 + n + n % 2;
                match (style.kind, k) {
                    (1, 0) | (3, 1) => style.para = part.get(2..).unwrap_or(&[]).to_vec(),
                    (1, 1) | (3, 2) | (2, 0) => style.char = part.to_vec(),
                    (3, 0) => style.table = part.to_vec(),
                    _ => {}
                }
            }
        }
        out.push(style);
    }
    Some((out, font))
}

/// The formatting pages a table names.
fn fkps(main: &[u8], bte: &[u8], para: bool) -> Fkp {
    let n = bte.len().saturating_sub(4) / 8;
    let mut out = Fkp::new();
    for i in 0..n {
        let Some(pn) = u32le(bte, (n + 1) * 4 + i * 4) else {
            break;
        };
        let at = (pn & 0x3f_ffff) as usize * 512;
        let Some(page) = main.get(at..at + 512) else {
            continue;
        };
        let runs = usize::from(page[511]);
        for r in 0..runs {
            let (Some(a), Some(b)) = (u32le(page, r * 4), u32le(page, r * 4 + 4)) else {
                break;
            };
            let slot = (runs + 1) * 4 + r * if para { 13 } else { 1 };
            let off = usize::from(page.get(slot).copied().unwrap_or(0)) * 2;
            let mut data = &[][..];
            if off > 0 {
                let n = usize::from(page[off.min(511)]);
                let (from, len) = match (para, n) {
                    (false, n) => (off + 1, n),
                    (true, 0) => (
                        off + 2,
                        usize::from(page.get(off + 1).copied().unwrap_or(0)) * 2,
                    ),
                    (true, n) => (off + 1, n * 2 - 1),
                };
                data = page.get(from..(from + len).min(511)).unwrap_or(&[]);
            }
            if b > a {
                out.push((a, b, data.to_vec()));
            }
        }
    }
    out.sort_by_key(|r| r.0);
    out
}

pub fn read(d: &[u8]) -> Result<Doc, String> {
    let mut file = Compound::open(d).ok_or(BAD)?;
    if file.streams.contains_key("EncryptedPackage") {
        return Err("the document is protected with a password".into());
    }
    let main = file
        .streams
        .remove("WordDocument")
        .ok_or("it is an Office file, but not a Word document")?;
    if u16le(&main, 0) != Some(0xa5ec) {
        return Err(
            "it is from a version of Word older than Word 97, which is not supported".into(),
        );
    }
    let flags = u16le(&main, 10).ok_or(BAD)?;
    if flags & 0x100 != 0 {
        return Err("the document is protected with a password".into());
    }
    if u16le(&main, 2).is_some_and(|v| v < 0xc1) {
        return Err(
            "it is from a version of Word older than Word 97, which is not supported".into(),
        );
    }
    let name = if flags & 0x200 != 0 {
        "1Table"
    } else {
        "0Table"
    };
    let table = file.streams.remove(name).ok_or(BAD)?;
    let data = file.streams.remove("Data").unwrap_or_default();
    let part = |i: usize| {
        let at = 154 + i * 8;
        let from = u32le(&main, at).unwrap_or(0) as usize;
        let len = u32le(&main, at + 4).unwrap_or(0) as usize;
        from.checked_add(len)
            .and_then(|to| table.get(from..to))
            .unwrap_or(&[])
    };
    let ccp = |i: usize| u32le(&main, 76 + i * 4).unwrap_or(0).min(0x7fff_ffff);

    // The pieces the text is in.
    let clx = part(33);
    let mut prcs: Vec<&[u8]> = Vec::new();
    let mut at = 0;
    let mut pieces = Vec::new();
    while let Some(kind) = clx.get(at) {
        if *kind == 1 {
            let n = usize::from(u16le(clx, at + 1).ok_or(BAD)?);
            prcs.push(clx.get(at + 3..at + 3 + n).ok_or(BAD)?);
            at += 3 + n;
        } else {
            let n = u32le(clx, at + 1).ok_or(BAD)? as usize;
            let plc = clx.get(at + 5..).unwrap_or(&[]);
            let plc = &plc[..n.min(plc.len())];
            let count = plc.len().saturating_sub(4) / 12;
            for i in 0..count {
                let (cp, end) = (
                    u32le(plc, i * 4).ok_or(BAD)?,
                    u32le(plc, i * 4 + 4).ok_or(BAD)?,
                );
                let pcd = (count + 1) * 4 + i * 8;
                let fc = u32le(plc, pcd + 2).ok_or(BAD)?;
                let narrow = fc & 0x4000_0000 != 0;
                let fc = (fc & 0x3fff_ffff) as usize;
                let prm = u16le(plc, pcd + 6).unwrap_or(0);
                let prm = if prm & 1 != 0 {
                    prcs.get(usize::from(prm >> 1)).copied().unwrap_or(&[])
                } else {
                    &[]
                };
                if end > cp {
                    pieces.push(Piece {
                        cp,
                        end,
                        fc: if narrow { fc / 2 } else { fc },
                        narrow,
                        prm: prm.to_vec(),
                    });
                }
            }
            break;
        }
    }
    if pieces.is_empty() || pieces.windows(2).any(|w| w[0].end > w[1].cp) {
        return Err(BAD.into());
    }

    // Fonts: each entry's length, then 39 bytes before its name.
    let ffn = part(15);
    let mut fonts = Vec::new();
    let mut at = 4;
    for _ in 0..u16le(ffn, 0).unwrap_or(0) {
        let Some(n) = ffn.get(at).map(|n| usize::from(*n)) else {
            break;
        };
        let units: Vec<u16> = ffn
            .get(at + 40..at + 1 + n)
            .unwrap_or(&[])
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|u| *u != 0)
            .collect();
        fonts.push(String::from_utf16_lossy(&units));
        at += 1 + n;
    }

    // Lists: their levels follow the table of them.
    let lst = part(73);
    let mut lists = HashMap::new();
    let mut at = u32le(&main, 154 + 73 * 8).unwrap_or(0) as usize + lst.len();
    for i in 0..usize::from(u16le(lst, 0).unwrap_or(0)) {
        let e = 2 + i * 28;
        let (Some(id), Some(f)) = (u32le(lst, e), lst.get(e + 26)) else {
            break;
        };
        let mut list = List::default();
        for _ in 0..if f & 1 != 0 { 1 } else { 9 } {
            match level(&table, &mut at) {
                Some(l) => list.levels.push(l),
                None => break,
            }
        }
        lists.insert(id as i32, list);
    }
    let lfo = part(74);
    let count = u32le(lfo, 0).unwrap_or(0).min(0x7ff) as usize;
    let mut uses = Vec::new();
    let mut at = 4 + count * 16;
    for i in 0..count {
        let Some(id) = u32le(lfo, 4 + i * 16) else {
            break;
        };
        let n = lfo.get(4 + i * 16 + 12).copied().unwrap_or(0);
        let mut over = HashMap::new();
        at += 4;
        for _ in 0..n {
            let (Some(start), Some(f)) = (u32le(lfo, at), u32le(lfo, at + 4)) else {
                break;
            };
            at += 8;
            if f & 0x20 != 0 {
                if level(lfo, &mut at).is_none() {
                    break;
                }
            } else if f & 0x10 != 0 {
                over.insert((f & 15) as usize, start as i32);
            }
        }
        uses.push((id as i32, over));
    }

    // Where the notes' marks are, and the text of each.
    let (text, ftn, hdd) = (ccp(0), ccp(1), ccp(2));
    // Counts from the file are each below 2^31, but their sums need not be.
    let sum = |parts: &[u32]| parts.iter().fold(0u32, |a, b| a.saturating_add(*b));
    let note_start = [text, sum(&[text, ftn, hdd, ccp(3), ccp(4)])];
    let mut notes = HashMap::new();
    for (k, (refs, txt)) in [(2, 3), (46, 47)].into_iter().enumerate() {
        let (refs, txt) = (part(refs), part(txt));
        let n = refs.len().saturating_sub(4) / 6;
        for i in 0..n {
            if let (Some(cp), Some(a), Some(b)) =
                (u32le(refs, i * 4), u32le(txt, i * 4), u32le(txt, i * 4 + 4))
            {
                let at = note_start[k];
                notes.insert(cp, (at.saturating_add(a), at.saturating_add(b), k == 1));
            }
        }
    }
    let (style_list, font) = styles(part(1)).unwrap_or_default();
    let sed = part(6).to_vec();
    let hdds = part(11).to_vec();
    let dop = part(31);
    let even_odd = dop.first().is_some_and(|b| b & 1 != 0);
    let tab = u16le(dop, 10).map_or(36.0, |v| f64::from(v) / 20.0);
    let (chpx, papx) = (fkps(&main, part(12), false), fkps(&main, part(13), true));
    let txbx = sum(&[text, ftn, hdd, ccp(3), ccp(4), ccp(5)]);
    let drawings = Drawings::read(&main, &part, [txbx, txbx.saturating_add(ccp(6))]);
    let mut r = Reader {
        data,
        pieces,
        chpx,
        papx,
        styles: style_list,
        fonts,
        font,
        lists,
        uses,
        counts: HashMap::new(),
        notes,
        ends: Vec::new(),
        note_count: 0,
        end_count: 0,
        mark: None,
        depth: 0,
        drawings,
        stories: [text, ftn, hdd],
        margin: (72.0, 90.0),
        boxes_done: std::collections::HashSet::new(),
        boxes: Vec::new(),
        doc: Doc {
            default_tab: tab,
            even_odd,
            ..Doc::default()
        },
        main,
    };

    let n = sed.len().saturating_sub(4) / 16;
    let mut sections: Vec<Section> = Vec::new();
    for i in 0..n.max(1) {
        let (mut a, mut b) = (0, text);
        let mut sepx: Vec<u8> = Vec::new();
        if n > 0 {
            a = u32le(&sed, i * 4).ok_or(BAD)?.min(text);
            b = u32le(&sed, i * 4 + 4).ok_or(BAD)?.min(text);
            let at = u32le(&sed, (n + 1) * 4 + i * 12 + 2).unwrap_or(u32::MAX) as usize;
            if let Some(len) = u16le(&r.main, at).map(usize::from) {
                sepx = r.main.get(at + 2..at + 2 + len).unwrap_or(&[]).to_vec();
            }
        }
        let mut s = r.section(&sepx);
        r.margin = (s.margin[0], s.margin[1]);
        // The character that ends a section is the break, not a page's.
        let last = i + 1 == n.max(1);
        let cut = !last && b > a && r.unit(b - 1) == Some(0x0c);
        let mut blocks = r.blocks(a, b)?;
        if cut {
            if let Some(Block::Para(p)) = blocks.last_mut() {
                if matches!(p.runs.last(), Some(Inline::Break(Break::Page))) {
                    p.runs.pop();
                    if p.runs.is_empty() && p.label.is_none() {
                        blocks.pop();
                    }
                }
            }
        }
        s.blocks = blocks;
        if let Some(l) = sections.last() {
            s.headers = l.headers.clone();
            s.footers = l.footers.clone();
        }
        // Even, odd and first headers and footers, after six separators.
        for (k, (head, slot)) in [
            (true, 2),
            (true, 0),
            (false, 2),
            (false, 0),
            (true, 1),
            (false, 1),
        ]
        .into_iter()
        .enumerate()
        {
            let at = (6 + i * 6 + k) * 4;
            let (Some(a), Some(b)) = (u32le(&hdds, at), u32le(&hdds, at + 4)) else {
                break;
            };
            let base = text.saturating_add(ftn);
            if b > a && b <= hdd {
                // Each story has a paragraph mark more, as a guard.
                let mut blocks = r.blocks(base.saturating_add(a), base.saturating_add(b))?;
                if blocks.len() > 1 {
                    blocks.pop();
                }
                let b = Some(Banner { blocks });
                if head {
                    s.headers[slot] = b;
                } else {
                    s.footers[slot] = b;
                }
            }
        }
        sections.push(s);
    }
    if let Some(l) = sections.last_mut() {
        l.blocks.append(&mut r.ends);
    }
    let mut doc = r.doc;
    doc.sections = sections;
    Ok(doc)
}
