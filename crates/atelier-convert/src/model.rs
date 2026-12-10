//! What every reader produces and the layout consumes. Lengths are points.

use std::collections::BTreeMap;
use std::rc::Rc;

pub type Rgb = [u8; 3];

#[derive(Clone, Debug, PartialEq)]
pub struct Char {
    pub font: String,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<Rgb>,
    pub back: Option<Rgb>,
    /// 1 superscript, -1 subscript.
    pub rise: i8,
    pub caps: bool,
    pub small_caps: bool,
    pub hidden: bool,
    pub spacing: f64,
    pub link: Option<Rc<str>>,
}

impl Default for Char {
    fn default() -> Self {
        Char {
            font: "Times New Roman".into(),
            size: 10.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            color: None,
            back: None,
            rise: 0,
            caps: false,
            small_caps: false,
            hidden: false,
            spacing: 0.0,
            link: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leading {
    Multiple(f64),
    Exact(f64),
    AtLeast(f64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BorderStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub style: BorderStyle,
    pub width: f64,
    pub color: Rgb,
    pub space: f64,
}

/// Top, left, bottom, right.
pub type Borders = [Option<Border>; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabKind {
    Left,
    Center,
    Right,
    Decimal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tab {
    pub at: f64,
    pub kind: TabKind,
    pub leader: Option<char>,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub data: Rc<[u8]>,
    pub width: f64,
    pub height: f64,
    /// Where a floating picture that text does not wrap around goes, from
    /// the top left of the page (or of the paragraph's line).
    pub place: Option<Place>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub from_page_x: bool,
    pub from_page_y: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Break {
    Line,
    Page,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Page,
    Pages,
}

#[derive(Clone, Debug)]
pub enum Inline {
    Text(String, Rc<Char>),
    Tab(Rc<Char>),
    Break(Break),
    Image(Image),
    Field(Field, Rc<Char>),
    /// The number of the page a named anchor lands on.
    PageRef(Rc<str>, Rc<Char>),
    /// A vector drawing laid out like an inline image at its own size.
    Drawing(Rc<crate::metafile::Drawing>),
    /// A footnote: its mark, and its index in [`Doc::notes`].
    Note(String, usize, Rc<Char>),
}

#[derive(Clone, Debug)]
pub struct Label {
    pub text: String,
    pub char: Rc<Char>,
    /// Whether a tab follows (otherwise a space does).
    pub tab: bool,
}

#[derive(Clone, Debug)]
pub struct SignatureArea {
    pub name: Option<Rc<str>>,
    pub width: f64,
    pub height: f64,
    pub image: Option<Image>,
}

#[derive(Clone, Debug)]
pub struct Checkbox {
    pub name: Rc<str>,
    pub tooltip: Option<Rc<str>>,
    pub size: f64,
    pub checked: bool,
}

#[derive(Clone, Debug)]
pub enum FormControl {
    Signature,
    Checkbox {
        checked: bool,
        tooltip: Option<Rc<str>>,
    },
}

#[derive(Clone, Debug)]
pub struct Para {
    pub align: Align,
    pub left: f64,
    pub right: f64,
    pub first: f64,
    pub before: f64,
    pub after: f64,
    pub leading: Leading,
    pub keep_next: bool,
    pub keep_lines: bool,
    pub page_break: bool,
    pub widow: bool,
    pub contextual: bool,
    pub style: String,
    pub borders: Borders,
    pub shade: Option<Rgb>,
    pub tabs: Vec<Tab>,
    pub label: Option<Label>,
    pub gutter_label: Option<(Label, f64)>,
    pub signature: Option<SignatureArea>,
    pub checkbox: Option<Checkbox>,
    pub origin: Option<String>,
    pub runs: Vec<Inline>,
    /// A name page references can point at: the page of the paragraph's first line.
    pub anchor: Option<Rc<str>>,
    /// The paragraph mark, which gives an empty paragraph its height.
    pub mark: Rc<Char>,
}

impl Default for Para {
    fn default() -> Self {
        Para {
            anchor: None,
            align: Align::Left,
            left: 0.0,
            right: 0.0,
            first: 0.0,
            before: 0.0,
            after: 0.0,
            leading: Leading::Multiple(1.0),
            keep_next: false,
            keep_lines: false,
            page_break: false,
            widow: true,
            contextual: false,
            style: String::new(),
            borders: [None; 4],
            shade: None,
            tabs: Vec::new(),
            label: None,
            gutter_label: None,
            signature: None,
            checkbox: None,
            origin: None,
            runs: Vec::new(),
            mark: Rc::new(Char::default()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Merge {
    #[default]
    None,
    Start,
    Continue,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum VAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub blocks: Vec<Block>,
    pub span: usize,
    pub merge: Merge,
    pub borders: Borders,
    pub shade: Option<Rgb>,
    /// Top, left, bottom, right.
    pub pad: [f64; 4],
    pub valign: VAlign,
    /// Lines from top left to bottom right, and from bottom left to top right.
    pub diagonals: [Option<Border>; 2],
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// Grid columns skipped before the first cell.
    pub skip: usize,
    pub height: f64,
    pub exact: bool,
    pub header: bool,
    pub whole: bool,
    /// Keep this row on the same page as this many following rows.
    pub keep_with: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    /// Column widths; empty when the file leaves them to the program.
    pub grid: Vec<f64>,
    pub rows: Vec<Row>,
    pub indent: f64,
    pub align: Align,
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Block {
    Para(Para),
    Table(Table),
}

/// Which pages of a section a frame is drawn on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FramePages {
    #[default]
    All,
    First,
    Later,
}

/// Content placed at a fixed spot on the page, behind the body.
#[derive(Clone, Debug)]
pub struct Frame {
    pub pages: FramePages,
    /// Top-left corner and size in points, from the page's top left.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub blocks: Vec<Block>,
    pub fill: Option<Rgb>,
    pub border: Option<Border>,
}

#[derive(Clone, Debug, Default)]
pub struct Banner {
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub width: f64,
    pub height: f64,
    /// Top, left, bottom, right.
    pub margin: [f64; 4],
    pub header_at: f64,
    pub footer_at: f64,
    pub columns: usize,
    pub column_gap: f64,
    /// Starts on the current page rather than a new one.
    pub continuous: bool,
    pub title_page: bool,
    pub first_number: Option<usize>,
    /// Default, first page, even pages.
    /// Positioned frames, drawn after the header and footer and before the body.
    pub frames: Vec<Frame>,
    pub headers: [Option<Banner>; 3],
    pub footers: [Option<Banner>; 3],
    pub blocks: Vec<Block>,
}

impl Default for Section {
    fn default() -> Self {
        Section {
            width: 612.0,
            height: 792.0,
            margin: [72.0; 4],
            header_at: 36.0,
            footer_at: 36.0,
            columns: 1,
            column_gap: 36.0,
            continuous: false,
            title_page: false,
            first_number: None,
            frames: Vec::new(),
            headers: [None, None, None],
            footers: [None, None, None],
            blocks: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub title: String,
    pub info: BTreeMap<String, String>,
    /// Fail instead of substituting fonts or dropping characters.
    pub strict_fonts: bool,
    pub sections: Vec<Section>,
    pub notes: Vec<Vec<Block>>,
    pub even_odd: bool,
    /// Report invalid generated layout instead of clipping it.
    pub strict_layout: bool,
    /// Space after one paragraph and before the next add up, where otherwise
    /// the larger of them is used.
    pub add_space: bool,
    pub default_tab: f64,
    /// What could not be carried over, in words for the person.
    pub warnings: Vec<String>,
}

impl Doc {
    pub fn warn(&mut self, text: &str) {
        if !self.warnings.iter().any(|w| w == text) {
            self.warnings.push(text.to_owned());
        }
    }
}

/// `#RRGGBB` or `RRGGBB`.
pub fn rgb(text: &str) -> Option<Rgb> {
    let t = text.trim().trim_start_matches('#');
    if t.len() != 6 || !t.is_ascii() {
        return None;
    }
    let n = u32::from_str_radix(t, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// A list number in a format: 0 decimal, 1 upper roman, 2 lower roman,
/// 3 upper letter, 4 lower letter.
pub fn number(n: usize, format: u8) -> String {
    match format {
        1 | 2 if n > 0 && n < 4000 => {
            let mut n = n;
            let mut s = String::new();
            for (v, t) in [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ] {
                while n >= v {
                    s.push_str(t);
                    n -= v;
                }
            }
            if format == 1 { s.to_uppercase() } else { s }
        }
        3 | 4 if n > 0 && n < 2000 => {
            let base = if format == 3 { b'A' } else { b'a' };
            let c = char::from(base + ((n - 1) % 26) as u8);
            std::iter::repeat_n(c, (n - 1) / 26 + 1).collect()
        }
        _ => n.to_string(),
    }
}

/// Word's own limits, in points: the largest type, and the widest page,
/// indent or space it allows.
const MAX_TYPE: f64 = 1638.0;
const MAX_LENGTH: f64 = 1584.0;

/// A number from the file made finite and held within bounds; what is not a
/// number at all becomes `or`.
fn bound(v: f64, low: f64, high: f64, or: f64) -> f64 {
    if v.is_finite() {
        v.clamp(low, high)
    } else {
        or
    }
}

/// Makes every number in a document finite and within what Word allows,
/// whichever reader made it, so that the layout never meets a length that
/// is not a number or is too large to lay out.
pub fn sanitize(doc: &mut Doc) {
    let mut fixed = std::collections::HashMap::new();
    let mut s = Sanitizer { fixed: &mut fixed };
    doc.default_tab = bound(doc.default_tab, 0.0, MAX_LENGTH, 36.0);
    for section in &mut doc.sections {
        s.section(section);
    }
    for note in &mut doc.notes {
        s.blocks(note, 0);
    }
}

struct Sanitizer<'a> {
    /// Styles already put right, by where the original is.
    fixed: &'a mut std::collections::HashMap<*const Char, Rc<Char>>,
}

impl Sanitizer<'_> {
    fn char(&mut self, c: &mut Rc<Char>) {
        let ok = |c: &Char| {
            c.size.is_finite()
                && (0.5..=MAX_TYPE).contains(&c.size)
                && c.spacing.is_finite()
                && c.spacing.abs() <= MAX_LENGTH
        };
        if ok(c) {
            return;
        }
        let key = Rc::as_ptr(c);
        let made = self
            .fixed
            .entry(key)
            .or_insert_with(|| {
                let mut n = (**c).clone();
                n.size = bound(n.size, 0.5, MAX_TYPE, 10.0);
                n.spacing = bound(n.spacing, -MAX_LENGTH, MAX_LENGTH, 0.0);
                Rc::new(n)
            })
            .clone();
        *c = made;
    }

    fn borders(b: &mut Borders) {
        for b in b.iter_mut().flatten() {
            b.width = bound(b.width, 0.0, 12.0, 0.5);
            b.space = bound(b.space, 0.0, 31.0, 0.0);
        }
    }

    fn section(&mut self, s: &mut Section) {
        s.width = bound(s.width, 36.0, MAX_LENGTH, 612.0);
        s.height = bound(s.height, 36.0, MAX_LENGTH, 792.0);
        for m in &mut s.margin {
            *m = bound(*m, 0.0, MAX_LENGTH, 72.0);
        }
        // Margins that leave no room are shrunk to leave some.
        for (size, a, b) in [(s.width, 1, 3), (s.height, 0, 2)] {
            let room = size - 36.0;
            let taken = s.margin[a] + s.margin[b];
            if taken > room {
                let k = room.max(0.0) / taken;
                s.margin[a] *= k;
                s.margin[b] *= k;
            }
        }
        s.header_at = bound(s.header_at, 0.0, s.height / 2.0, 36.0);
        s.footer_at = bound(s.footer_at, 0.0, s.height / 2.0, 36.0);
        s.columns = s.columns.clamp(1, 45);
        s.column_gap = bound(s.column_gap, 0.0, MAX_LENGTH, 36.0);
        for b in s.headers.iter_mut().chain(&mut s.footers).flatten() {
            self.blocks(&mut b.blocks, 0);
        }
        self.blocks(&mut s.blocks, 0);
    }

    fn blocks(&mut self, blocks: &mut [Block], depth: usize) {
        // Deeper than the layout goes, which refuses it.
        if depth > 64 {
            return;
        }
        for b in blocks {
            match b {
                Block::Para(p) => self.para(p),
                Block::Table(t) => {
                    for g in &mut t.grid {
                        *g = bound(*g, 0.0, MAX_LENGTH, 0.0);
                    }
                    t.indent = bound(t.indent, -MAX_LENGTH, MAX_LENGTH, 0.0);
                    for r in &mut t.rows {
                        r.height = bound(r.height, 0.0, MAX_LENGTH, 0.0);
                        for c in &mut r.cells {
                            for p in &mut c.pad {
                                *p = bound(*p, 0.0, MAX_LENGTH, 0.0);
                            }
                            Self::borders(&mut c.borders);
                            self.blocks(&mut c.blocks, depth + 1);
                        }
                    }
                }
            }
        }
    }

    fn para(&mut self, p: &mut Para) {
        for v in [&mut p.left, &mut p.right, &mut p.first] {
            *v = bound(*v, -MAX_LENGTH, MAX_LENGTH, 0.0);
        }
        p.before = bound(p.before, 0.0, MAX_LENGTH, 0.0);
        p.after = bound(p.after, 0.0, MAX_LENGTH, 0.0);
        p.leading = match p.leading {
            Leading::Multiple(m) => Leading::Multiple(bound(m, 0.06, 132.0, 1.0)),
            Leading::Exact(h) => Leading::Exact(bound(h, 0.0, MAX_LENGTH, 12.0)),
            Leading::AtLeast(h) => Leading::AtLeast(bound(h, 0.0, MAX_LENGTH, 0.0)),
        };
        Self::borders(&mut p.borders);
        p.tabs.retain(|t| t.at.is_finite());
        p.tabs.truncate(64);
        for t in &mut p.tabs {
            t.at = t.at.clamp(-MAX_LENGTH, MAX_LENGTH * 2.0);
        }
        self.char(&mut p.mark);
        if let Some(l) = &mut p.label {
            self.char(&mut l.char);
        }
        for r in &mut p.runs {
            match r {
                Inline::Text(_, c)
                | Inline::Tab(c)
                | Inline::Field(_, c)
                | Inline::PageRef(_, c)
                | Inline::Note(_, _, c) => self.char(c),
                Inline::Image(im) => {
                    im.width = bound(im.width, 0.0, MAX_LENGTH * 4.0, 72.0);
                    im.height = bound(im.height, 0.0, MAX_LENGTH * 4.0, 72.0);
                    if let Some(at) = &mut im.place {
                        at.x = bound(at.x, -MAX_LENGTH, MAX_LENGTH * 2.0, 0.0);
                        at.y = bound(at.y, -MAX_LENGTH, MAX_LENGTH * 2.0, 0.0);
                    }
                }
                Inline::Break(_) | Inline::Drawing(_) => {}
            }
        }
    }
}
