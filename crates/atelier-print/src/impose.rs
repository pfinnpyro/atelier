//! Where pages go on the sheets: one page or several to a side, the
//! order the sides come out in for two-sided printing and copies, and
//! printers' marks around a page. The spooler prints from this plan and
//! the Print dialog previews the same plan, so what is shown is what
//! comes out.

use crate::{Duplex, Options, Orientation, Paper, Placement, Sizing, Source, landscape, place};

/// The order pages fill the places on a side when several share it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Left to right, then down.
    Across,
    /// Right to left, then down.
    AcrossBack,
    /// Top to bottom, then right.
    Down,
    /// Top to bottom, then left.
    DownBack,
}

/// How many pages can share a side.
pub const PER_SHEET: [usize; 6] = [1, 2, 4, 6, 9, 16];

/// Printers' marks drawn around a page printed one to a side.
#[derive(Debug, Clone, PartialEq)]
pub struct Marks {
    /// Where the paper is cut: at the corners of the trim box.
    pub crop: bool,
    /// How far the artwork runs past the cut: at the bleed box.
    pub bleed: bool,
    /// Targets to line colour plates up by, at the middle of each side.
    pub registration: bool,
    /// Ink and grey patches to check the colour by.
    pub color_bars: bool,
    /// The job's name, the date and the page, under the page.
    pub info: bool,
    /// Line width, in points.
    pub weight: f64,
    /// Space between the bleed edge and the marks, in points.
    pub offset: f64,
}

impl Default for Marks {
    fn default() -> Self {
        Marks {
            crop: false,
            bleed: false,
            registration: false,
            color_bars: false,
            info: false,
            weight: 0.25,
            offset: 6.0,
        }
    }
}

impl Marks {
    pub fn any(&self) -> bool {
        self.crop || self.bleed || self.registration || self.color_bars || self.info
    }
}

/// How long a crop mark is, in points.
pub const MARK_LENGTH: f64 = 18.0;

/// The choices on the Advanced tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Advanced {
    /// Arrange pages as printer's spreads for a folded booklet.
    pub booklet: bool,
    /// Fill N-up cells with copies of each page instead of distinct pages.
    pub copies_per_page: bool,
    /// Reduce raster ink density for draft/toner-saving output.
    pub toner_saver: bool,
    /// Use ordered halftone dots in the native raster print path.
    pub halftone: bool,
    /// Pages to a side: one of [`PER_SHEET`].
    pub per_sheet: usize,
    pub order: Order,
    /// A thin frame around each page when several share a side.
    pub borders: bool,
    /// Space between pages that share a side, in points.
    pub gutter: f64,
    /// Marks around each placed page; colour bars are emitted once per sheet.
    pub marks: Marks,
    /// The last sheet first, for printers that stack face up.
    pub reverse: bool,
    /// The most dots per inch pages are drawn at.
    pub dpi: f64,
    /// The job as the page information mark names it, such as its file
    /// name and the time.
    pub label: String,
}

impl Default for Advanced {
    fn default() -> Self {
        Advanced {
            booklet: false,
            copies_per_page: false,
            toner_saver: false,
            halftone: false,
            per_sheet: 1,
            order: Order::Across,
            borders: false,
            gutter: 9.0,
            marks: Marks::default(),
            reverse: false,
            dpi: 300.0,
            label: String::new(),
        }
    }
}

/// A page's trim and bleed boxes, in points from the top left of the page
/// as shown: left, top, right, bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Boxes {
    pub trim: (f64, f64, f64, f64),
    pub bleed: (f64, f64, f64, f64),
}

/// One page on a side.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub page: usize,
    /// The space the page takes on the paper, in points from its top left
    /// (after turning).
    pub at: Placement,
    /// Turned a quarter anticlockwise, its top to the left, to fit.
    pub turned: bool,
    /// Only this part of the page prints: its bleed box, when there are
    /// marks to leave room for.
    pub clip: Option<Placement>,
}

/// Something drawn on the paper besides the pages, in points from the top
/// left of the paper.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    Line {
        from: (f64, f64),
        to: (f64, f64),
        width: f64,
    },
    /// A registration target: a circle with a cross through it.
    Target {
        at: (f64, f64),
        radius: f64,
        width: f64,
    },
    Fill {
        at: Placement,
        rgb: [u8; 3],
    },
    Frame {
        at: Placement,
        width: f64,
    },
    /// Text with its top left at `at`.
    Text {
        at: (f64, f64),
        size: f64,
        text: String,
    },
}

/// One side of one sheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Side {
    /// The paper is turned on its side.
    pub landscape: bool,
    pub slots: Vec<Slot>,
    pub marks: Vec<Mark>,
}

impl Side {
    /// Left blank: the back of a copy's last sheet, so the next copy
    /// starts on a sheet of its own.
    pub fn is_blank(&self) -> bool {
        self.slots.is_empty()
    }
}

/// Columns and rows for `n` pages on a sheet that is wide or tall.
pub fn grid(n: usize, wide: bool) -> (usize, usize) {
    let (major, minor) = match n {
        0 | 1 => (1, 1),
        2 => (2, 1),
        4 => (2, 2),
        6 => (3, 2),
        9 => (3, 3),
        16 => (4, 4),
        n => {
            let c = (n as f64).sqrt().ceil() as usize;
            (c, n.div_ceil(c))
        }
    };
    if wide { (major, minor) } else { (minor, major) }
}

/// The printable area with this much more kept clear on every side.
fn inset(paper: &Paper, by: f64) -> Paper {
    let (l, t, r, b) = paper.printable;
    let (w, h) = paper.size;
    let by_x = by.min(w / 4.0);
    let by_y = by.min(h / 4.0);
    Paper {
        size: paper.size,
        printable: (l + by_x, t + by_y, r - by_x, b - by_y),
    }
}

/// The room marks take beside a page.
fn reserve(marks: &Marks) -> f64 {
    marks.offset.max(0.0) + MARK_LENGTH + 2.0
}

/// The places on a side for `n` pages.
fn cells(paper: &Paper, n: usize, gutter: f64) -> Vec<Paper> {
    let (l, t, r, b) = paper.printable;
    let (cols, rows) = grid(n, paper.size.0 > paper.size.1);
    let g = gutter.max(0.0);
    let cw = ((r - l - g * (cols as f64 - 1.0)) / cols as f64).max(1.0);
    let ch = ((b - t - g * (rows as f64 - 1.0)) / rows as f64).max(1.0);
    let mut out = Vec::with_capacity(cols * rows);
    for row in 0..rows {
        for col in 0..cols {
            let x = l + col as f64 * (cw + g);
            let y = t + row as f64 * (ch + g);
            out.push(Paper {
                size: paper.size,
                printable: (x, y, x + cw, y + ch),
            });
        }
    }
    out
}

/// Which cell (row by row) the `i`th page of a side goes in.
fn cell_index(i: usize, n: usize, wide: bool, order: Order) -> usize {
    let (cols, rows) = grid(n, wide);
    let (col, row) = match order {
        Order::Across => (i % cols, i / cols),
        Order::AcrossBack => (cols - 1 - i % cols, i / cols),
        Order::Down => (i / rows, i % rows),
        Order::DownBack => (cols - 1 - (i / rows).min(cols - 1), i % rows),
    };
    row * cols + col
}

/// How big a page of `size` prints in a cell, and whether turning it
/// makes it bigger.
fn fit_in(size: (f64, f64), cell: &Paper) -> (f64, bool) {
    let (l, t, r, b) = cell.printable;
    let (aw, ah) = (r - l, b - t);
    let (w, h) = (size.0.max(1.0), size.1.max(1.0));
    let upright = (aw / w).min(ah / h);
    let turned = (aw / h).min(ah / w);
    if turned > upright * 1.01 {
        (turned, true)
    } else {
        (upright, false)
    }
}

/// Plans every side of the job, in the order they go to the printer:
/// copies, blank backs and the reverse order included.
pub fn plan(options: &Options, paper: &Paper, source: &dyn Source) -> Vec<Side> {
    let a = &options.advanced;
    let n = if a.booklet { 2 } else { a.per_sheet.max(1) };
    let duplex = a.booklet || !matches!(options.duplex, Duplex::Off);
    let mut booklet_pages = if a.booklet {
        booklet_order(&options.pages)
    } else {
        options.pages.clone()
    };
    let copies = if a.copies_per_page {
        let count = options.copies.max(1) as usize;
        booklet_pages = booklet_pages
            .into_iter()
            .flat_map(|page| std::iter::repeat_n(page, count))
            .collect();
        1
    } else {
        options.copies.max(1) as usize
    };
    // The way round the paper stays for the whole job, where it must: the
    // two sides of a sheet cannot be turned separately, and a driver asked
    // to turn the paper between pages may start a new sheet for it.
    let fixed = match options.orientation {
        Orientation::Portrait => Some(false),
        Orientation::Landscape => Some(true),
        Orientation::Auto if n > 1 => {
            let first = options
                .pages
                .first()
                .map_or((612.0, 792.0), |&p| source.page_size(p));
            let score = |wide: bool| {
                let sheet = if wide { paper.turned() } else { *paper };
                fit_in(first, &cells(&sheet, n, a.gutter)[0])
            };
            let ((tall, tall_turned), (broad, broad_turned)) = (score(false), score(true));
            // As big either way: the way that leaves the pages upright.
            Some(if (broad - tall).abs() <= tall * 0.01 {
                tall_turned && !broad_turned
            } else {
                broad > tall
            })
        }
        Orientation::Auto if duplex => {
            let wide = options
                .pages
                .iter()
                .filter(|&&p| landscape(source.page_size(p), Orientation::Auto))
                .count();
            Some(wide * 2 > options.pages.len())
        }
        Orientation::Auto => None,
    };
    let sides: Vec<Side> = booklet_pages
        .chunks(n)
        .map(|chunk| side(chunk, options, paper, fixed, source))
        .collect();
    // Sheets of one copy: on both sides, an odd side out gets a blank back
    // so the next copy does not start on it.
    let sheets: Vec<Vec<Side>> = if duplex {
        sides
            .chunks(2)
            .map(|c| {
                let mut v = c.to_vec();
                if v.len() == 1 {
                    v.push(Side {
                        landscape: v[0].landscape,
                        ..Side::default()
                    });
                }

                v
            })
            .collect()
    } else {
        sides.into_iter().map(|s| vec![s]).collect()
    };
    // Uncollated copies repeat each sheet, both its sides, not each page:
    // page 1 twice on one sheet is not two copies of it.
    let mut job: Vec<Vec<Side>> = if options.collate {
        (0..copies).flat_map(|_| sheets.iter().cloned()).collect()
    } else {
        sheets
            .iter()
            .flat_map(|s| std::iter::repeat_n(s.clone(), copies))
            .collect()
    };
    if a.reverse {
        job.reverse();
    }
    let mut out: Vec<Side> = job.into_iter().flatten().collect();
    // Nothing follows the last side, so it need not be sent blank.
    if out.last().is_some_and(Side::is_blank) {
        out.pop();
    }
    out
}

fn booklet_order(pages: &[usize]) -> Vec<usize> {
    let count = pages.len().next_multiple_of(4);
    let mut padded = pages.to_vec();
    padded.resize(count, usize::MAX);
    let mut ordered = Vec::with_capacity(count);
    for signature in padded.chunks(4) {
        ordered.extend([signature[3], signature[0], signature[1], signature[2]]);
    }
    ordered
}

/// One side with these pages on it.
fn side(
    pages: &[usize],
    options: &Options,
    upright: &Paper,
    fixed: Option<bool>,
    source: &dyn Source,
) -> Side {
    let a = &options.advanced;
    let n = if a.booklet { 2 } else { a.per_sheet.max(1) };
    if n == 1 {
        let page = pages[0];
        if page == usize::MAX {
            return Side {
                landscape: fixed.unwrap_or(false),
                ..Side::default()
            };
        }
        let size = source.page_size(page);
        let wide = fixed.unwrap_or_else(|| landscape(size, options.orientation));
        // Turned only where the paper's way round was chosen for it, not
        // when the person asked for portrait or landscape.
        let turned = options.orientation == Orientation::Auto
            && fixed.is_some()
            && landscape(size, Orientation::Auto) != wide;
        let sheet = if wide { upright.turned() } else { *upright };
        let shown = if turned { (size.1, size.0) } else { size };
        let marks = &a.marks;
        let area = if marks.any() {
            inset(&sheet, reserve(marks))
        } else {
            sheet
        };
        let at = place(shown, &area, options.sizing);
        let mut slot = Slot {
            page,
            at,
            turned,
            clip: None,
        };
        let mut drawn = Vec::new();
        if marks.any() {
            let boxes = source.boxes(page).unwrap_or(Boxes {
                trim: (0.0, 0.0, size.0, size.1),
                bleed: (0.0, 0.0, size.0, size.1),
            });
            let trim = on_paper(boxes.trim, size, &slot);
            let bleed = on_paper(boxes.bleed, size, &slot);
            slot.clip = Some(bleed);
            drawn = printers_marks(marks, trim, bleed, &a.label, page);
        }
        return Side {
            landscape: wide,
            slots: vec![slot],
            marks: drawn,
        };
    }
    let wide = fixed.unwrap_or(false);
    let sheet = if wide { upright.turned() } else { *upright };
    let cells = cells(&sheet, n, a.gutter);
    let mut side = Side {
        landscape: wide,
        ..Side::default()
    };
    for (i, &page) in pages.iter().enumerate() {
        let cell = &cells[cell_index(i, n, wide, a.order).min(cells.len() - 1)];
        if page == usize::MAX {
            continue;
        }
        let cell = if a.marks.any() {
            inset(cell, reserve(&a.marks))
        } else {
            *cell
        };
        let size = source.page_size(page);
        let (_, turned) = fit_in(size, &cell);
        let shown = if turned { (size.1, size.0) } else { size };
        let at = place(shown, &cell, Sizing::Fit);
        let mut slot = Slot {
            page,
            at,
            turned,
            clip: None,
        };
        if a.marks.any() {
            let size = source.page_size(page);
            let boxes = source.boxes(page).unwrap_or(Boxes {
                trim: (0.0, 0.0, size.0, size.1),
                bleed: (0.0, 0.0, size.0, size.1),
            });
            let trim = on_paper(boxes.trim, size, &slot);
            let bleed = on_paper(boxes.bleed, size, &slot);
            slot.clip = Some(bleed);
            let page_marks = printers_marks(
                &Marks {
                    color_bars: false,
                    ..a.marks.clone()
                },
                trim,
                bleed,
                &a.label,
                page,
            );
            side.marks.extend(page_marks);
        }
        if a.borders {
            side.marks.push(Mark::Frame {
                at,
                width: a.marks.weight.max(0.1),
            });
        }
        side.slots.push(slot);
    }
    if a.marks.color_bars {
        side.marks.extend(sheet_color_bars(&sheet, &a.marks));
    }
    side
}

fn sheet_color_bars(sheet: &Paper, marks: &Marks) -> Vec<Mark> {
    let patch = 9.0;
    let gap = marks.offset.max(0.0);
    let (left, top, right, _) = sheet.printable;
    let mut x = left + gap;
    let y = top + gap;
    let mut out = Vec::new();
    for rgb in INKS {
        if x + patch > right - gap {
            break;
        }
        out.push(Mark::Fill {
            at: Placement {
                x,
                y,
                w: patch,
                h: patch,
            },
            rgb,
        });
        x += patch;
    }
    for step in 1..=10u32 {
        if x + patch > right - gap {
            break;
        }
        let value = (255 - 255 * step / 10) as u8;
        out.push(Mark::Fill {
            at: Placement {
                x,
                y,
                w: patch,
                h: patch,
            },
            rgb: [value; 3],
        });
        x += patch;
    }
    out
}

/// A box on a page (points from its top left as shown) where it lands on
/// the paper.
pub fn on_paper(b: (f64, f64, f64, f64), size: (f64, f64), slot: &Slot) -> Placement {
    let (w, h) = (size.0.max(1.0), size.1.max(1.0));
    let (l, t, r, bt) = (
        b.0.clamp(0.0, w),
        b.1.clamp(0.0, h),
        b.2.clamp(0.0, w),
        b.3.clamp(0.0, h),
    );
    // Turned anticlockwise, a point (x, y) goes to (y, w - x).
    let (x0, y0, x1, y1) = if slot.turned {
        (t, w - r, bt, w - l)
    } else {
        (l, t, r, bt)
    };
    let (sw, sh) = if slot.turned { (h, w) } else { (w, h) };
    let (kx, ky) = (slot.at.w / sw, slot.at.h / sh);
    let (x0, x1) = (x0.min(x1), x0.max(x1));
    let (y0, y1) = (y0.min(y1), y0.max(y1));
    Placement {
        x: slot.at.x + x0 * kx,
        y: slot.at.y + y0 * ky,
        w: (x1 - x0) * kx,
        h: (y1 - y0) * ky,
    }
}

/// Ink patches for the colour bar: cyan, magenta, yellow, black, then the
/// red, green and blue overprints.
const INKS: [[u8; 3]; 7] = [
    [0, 174, 239],
    [236, 0, 140],
    [255, 242, 0],
    [35, 31, 32],
    [237, 28, 36],
    [0, 166, 81],
    [46, 49, 146],
];

/// The marks around a page whose trim and bleed boxes land here.
fn printers_marks(
    m: &Marks,
    trim: Placement,
    bleed: Placement,
    label: &str,
    page: usize,
) -> Vec<Mark> {
    let mut out = Vec::new();
    let w = m.weight.clamp(0.05, 2.0);
    let len = MARK_LENGTH;
    let (tl, tt, tr, tb) = (trim.x, trim.y, trim.x + trim.w, trim.y + trim.h);
    let (bl, bt, br, bb) = (bleed.x, bleed.y, bleed.x + bleed.w, bleed.y + bleed.h);
    // Marks stay clear of the artwork: past the bleed edge and the offset.
    let off = m.offset.max(0.0);
    let (gl, gt, gr, gb) = (
        (tl - bl).max(0.0) + off,
        (tt - bt).max(0.0) + off,
        (br - tr).max(0.0) + off,
        (bb - tb).max(0.0) + off,
    );
    let line = |out: &mut Vec<Mark>, a: (f64, f64), b: (f64, f64)| {
        out.push(Mark::Line {
            from: a,
            to: b,
            width: w,
        });
    };
    if m.crop {
        for (x, y, dx, dy, gx, gy) in [
            (tl, tt, -1.0, -1.0, gl, gt),
            (tr, tt, 1.0, -1.0, gr, gt),
            (tl, tb, -1.0, 1.0, gl, gb),
            (tr, tb, 1.0, 1.0, gr, gb),
        ] {
            // Across, level with the trim edge, then down along it.
            line(&mut out, (x + dx * gx, y), (x + dx * (gx + len), y));
            line(&mut out, (x, y + dy * gy), (x, y + dy * (gy + len)));
        }
    }
    if m.bleed {
        let short = len / 2.0;
        for (x, y, dx, dy) in [
            (bl, bt, -1.0, -1.0),
            (br, bt, 1.0, -1.0),
            (bl, bb, -1.0, 1.0),
            (br, bb, 1.0, 1.0),
        ] {
            // Corners at the bleed box, out past the offset.
            let (ox, oy) = (x + dx * off, y + dy * off);
            line(&mut out, (ox, oy), (ox + dx * short, oy));
            line(&mut out, (ox, oy), (ox, oy + dy * short));
        }
    }
    let (cx, cy) = (tl + trim.w / 2.0, tt + trim.h / 2.0);
    let radius = len / 3.0;
    if m.registration {
        for at in [
            (cx, tt - gt - len / 2.0),
            (cx, tb + gb + len / 2.0),
            (tl - gl - len / 2.0, cy),
            (tr + gr + len / 2.0, cy),
        ] {
            out.push(Mark::Target {
                at,
                radius,
                width: w,
            });
        }
    }
    if m.color_bars {
        let patch = 9.0;
        let y = tt - gt - patch - (len - patch) / 2.0;
        // Inks from the left, stopping short of the target in the middle.
        let stop = cx - radius - 4.0;
        let mut x = tl + 6.0;
        for rgb in INKS {
            if x + patch > stop {
                break;
            }
            out.push(Mark::Fill {
                at: Placement {
                    x,
                    y,
                    w: patch,
                    h: patch,
                },
                rgb,
            });
            x += patch;
        }
        // Greys from 10 to 100 per cent, ending at the right.
        let start = cx + radius + 4.0;
        let mut x = tr - 6.0 - patch * 10.0;
        for step in 1..=10u32 {
            if x >= start {
                let v = (255 - 255 * step / 10) as u8;
                out.push(Mark::Fill {
                    at: Placement {
                        x,
                        y,
                        w: patch,
                        h: patch,
                    },
                    rgb: [v; 3],
                });
            }
            x += patch;
        }
    }
    if m.info {
        let mut text = format!("Page {}", page + 1);
        if !label.trim().is_empty() {
            text = format!("{}  ·  {text}", label.trim());
        }
        out.push(Mark::Text {
            at: (tl + 6.0, tb + gb + 2.0),
            size: 7.0,
            text,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Picture;

    struct Sizes(Vec<(f64, f64)>);

    impl Source for Sizes {
        fn page_size(&self, page: usize) -> (f64, f64) {
            self.0[page]
        }
        fn draw(&self, _: usize, _: f64) -> Option<Picture> {
            None
        }
        fn pdf(&self) -> &[u8] {
            &[]
        }
    }

    fn options(pages: usize) -> Options {
        Options {
            printer: String::new(),
            copies: 1,
            collate: true,
            orientation: Orientation::Auto,
            color: true,
            sizing: Sizing::Fit,
            duplex: Duplex::Off,
            tray: None,
            finishing: Vec::new(),
            pages: (0..pages).collect(),
            advanced: Advanced::default(),
        }
    }

    fn pages(sides: &[Side]) -> Vec<Option<usize>> {
        sides
            .iter()
            .map(|s| s.slots.first().map(|x| x.page))
            .collect()
    }

    const LETTER: (f64, f64) = (612.0, 792.0);

    #[test]
    fn each_copy_starts_on_a_new_sheet_when_two_sided() {
        let src = Sizes(vec![LETTER; 3]);
        let mut o = options(3);
        o.copies = 2;
        o.duplex = Duplex::LongEdge;
        let s = plan(&o, &Paper::LETTER, &src);
        // 1|2, 3|blank, 1|2, 3 — the second copy does not start on the
        // back of the first one's last sheet.
        assert_eq!(
            pages(&s),
            vec![Some(0), Some(1), Some(2), None, Some(0), Some(1), Some(2)]
        );
        // One-sided, nothing is padded.
        o.duplex = Duplex::Off;
        assert_eq!(pages(&plan(&o, &Paper::LETTER, &src)).len(), 6);
    }

    #[test]
    fn uncollated_two_sided_copies_repeat_sheets() {
        let src = Sizes(vec![LETTER; 3]);
        let mut o = options(3);
        o.copies = 2;
        o.collate = false;
        o.duplex = Duplex::LongEdge;
        let s = plan(&o, &Paper::LETTER, &src);
        assert_eq!(
            pages(&s),
            vec![Some(0), Some(1), Some(0), Some(1), Some(2), None, Some(2)]
        );
        o.duplex = Duplex::Off;
        assert_eq!(
            pages(&plan(&o, &Paper::LETTER, &src)),
            vec![Some(0), Some(0), Some(1), Some(1), Some(2), Some(2)]
        );
    }

    #[test]
    fn reverse_keeps_fronts_and_backs_together() {
        let src = Sizes(vec![LETTER; 3]);
        let mut o = options(3);
        o.duplex = Duplex::LongEdge;
        o.advanced.reverse = true;
        assert_eq!(
            pages(&plan(&o, &Paper::LETTER, &src)),
            vec![Some(2), None, Some(0), Some(1)]
        );
    }

    #[test]
    fn two_sided_keeps_one_paper_way_round() {
        // A landscape section in a portrait document.
        let src = Sizes(vec![LETTER, (792.0, 612.0), LETTER]);
        let mut o = options(3);
        let simplex = plan(&o, &Paper::LETTER, &src);
        assert_eq!(
            simplex.iter().map(|s| s.landscape).collect::<Vec<_>>(),
            [false, true, false]
        );
        o.duplex = Duplex::LongEdge;
        let duplex = plan(&o, &Paper::LETTER, &src);
        assert!(duplex.iter().all(|s| !s.landscape));
        assert!(duplex[1].slots[0].turned);
        assert!(!duplex[0].slots[0].turned);
    }

    #[test]
    fn several_pages_to_a_side() {
        let src = Sizes(vec![LETTER; 5]);
        let mut o = options(5);
        o.advanced.per_sheet = 2;
        let s = plan(&o, &Paper::LETTER, &src);
        assert_eq!(s.len(), 3);
        // Two portrait pages: the paper goes landscape, side by side.
        assert!(s[0].landscape);
        let (a, b) = (&s[0].slots[0].at, &s[0].slots[1].at);
        assert!(a.x < b.x);
        assert!((a.y - b.y).abs() < 1e-9);
        assert_eq!(s[2].slots.len(), 1);
        o.advanced.order = Order::AcrossBack;
        let s = plan(&o, &Paper::LETTER, &src);
        assert!(s[0].slots[0].at.x > s[0].slots[1].at.x);
        // Four to a side, down first: the second page is below the first.
        o.advanced.per_sheet = 4;
        o.advanced.order = Order::Down;
        let s = plan(&o, &Paper::LETTER, &src);
        assert!(!s[0].landscape);
        let (a, b) = (&s[0].slots[0].at, &s[0].slots[1].at);
        assert!((a.x - b.x).abs() < 1e-9 && b.y > a.y);
        assert_eq!(cell_index(0, 6, true, Order::DownBack), 2);
        assert_eq!(cell_index(3, 6, true, Order::DownBack), 4);
    }

    #[test]
    fn booklet_places_outer_pages_on_the_first_side() {
        let src = Sizes(vec![LETTER; 4]);
        let mut o = options(4);
        o.advanced.booklet = true;
        let s = plan(&o, &Paper::LETTER, &src);
        assert_eq!(s.len(), 2);
        assert_eq!(
            s.iter()
                .map(|side| side.slots.iter().map(|slot| slot.page).collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            vec![vec![3, 0], vec![1, 2]]
        );
    }

    #[test]
    fn copies_can_fill_n_up_cells_with_one_page() {
        let src = Sizes(vec![LETTER]);
        let mut o = options(1);
        o.copies = 4;
        o.advanced.per_sheet = 4;
        o.advanced.copies_per_page = true;
        let s = plan(&o, &Paper::LETTER, &src);
        assert_eq!(s.len(), 1);
        assert_eq!(
            s[0].slots.iter().map(|slot| slot.page).collect::<Vec<_>>(),
            vec![0, 0, 0, 0]
        );
    }

    #[test]
    fn marks_sit_outside_the_trim() {
        let src = Sizes(vec![(300.0, 400.0)]);
        let mut o = options(1);
        o.advanced.marks = Marks {
            crop: true,
            bleed: true,
            registration: true,
            color_bars: true,
            info: true,
            ..Marks::default()
        };
        o.advanced.label = "Report.pdf".into();
        let s = &plan(&o, &Paper::LETTER, &src)[0];
        let at = s.slots[0].at;
        // Fit leaves room for the marks inside the printable area.
        let (l, t, r, b) = Paper::LETTER.printable;
        assert!(at.x >= l + MARK_LENGTH && at.x + at.w <= r - MARK_LENGTH);
        assert!(at.y >= t + MARK_LENGTH && at.y + at.h <= b - MARK_LENGTH);
        for m in &s.marks {
            if let Mark::Line { from, to, .. } = m {
                for (x, y) in [from, to] {
                    let inside = *x > at.x + 0.01
                        && *x < at.x + at.w - 0.01
                        && *y > at.y + 0.01
                        && *y < at.y + at.h - 0.01;
                    assert!(!inside, "a mark crosses the page at {x}, {y}");
                }
            }
        }
        assert_eq!(
            s.marks
                .iter()
                .filter(|m| matches!(m, Mark::Target { .. }))
                .count(),
            4
        );
        assert!(s.marks.iter().any(|m| matches!(m, Mark::Fill { .. })));
        assert!(
            s.marks
                .iter()
                .any(|m| matches!(m, Mark::Text { text, .. } if text == "Report.pdf  ·  Page 1"))
        );
        assert_eq!(s.slots[0].clip, Some(at));
    }

    #[test]
    fn n_up_marks_are_per_page_but_colour_bars_are_per_sheet() {
        let src = Sizes(vec![(300.0, 400.0), (300.0, 400.0)]);
        let mut o = options(2);
        o.advanced.per_sheet = 2;
        o.advanced.marks = Marks {
            crop: true,
            bleed: true,
            registration: true,
            color_bars: true,
            info: true,
            ..Marks::default()
        };
        let side = &plan(&o, &Paper::LETTER, &src)[0];
        assert_eq!(side.slots.len(), 2);
        assert_eq!(
            side.slots.iter().filter(|slot| slot.clip.is_some()).count(),
            2
        );
        assert_eq!(
            side.marks
                .iter()
                .filter(|mark| matches!(mark, Mark::Fill { .. }))
                .count(),
            17
        );
    }

    #[test]
    fn boxes_follow_a_turned_page() {
        let slot = Slot {
            page: 0,
            at: Placement {
                x: 10.0,
                y: 20.0,
                w: 400.0,
                h: 200.0,
            },
            turned: true,
            clip: None,
        };
        // The page is 200 wide and 400 tall; its top edge goes to the left.
        let top_strip = on_paper((0.0, 0.0, 200.0, 10.0), (200.0, 400.0), &slot);
        assert_eq!(
            (top_strip.x, top_strip.y, top_strip.w, top_strip.h),
            (10.0, 20.0, 10.0, 200.0)
        );
    }
}
