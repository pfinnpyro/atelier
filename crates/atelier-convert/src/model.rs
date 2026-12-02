//! What every reader produces and the layout consumes. Lengths are points.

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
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
    pub runs: Vec<Inline>,
    /// The paragraph mark, which gives an empty paragraph its height.
    pub mark: Rc<Char>,
}

impl Default for Para {
    fn default() -> Self {
        Para {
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
            headers: [None, None, None],
            footers: [None, None, None],
            blocks: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub title: String,
    pub sections: Vec<Section>,
    pub notes: Vec<Vec<Block>>,
    pub even_odd: bool,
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
