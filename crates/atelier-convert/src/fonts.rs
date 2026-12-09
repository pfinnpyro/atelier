//! Installed fonts by family name, their metrics, and the subsets that go
//! into the PDF.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use atelier_font::FontProgram;

const MAX_FONT: u64 = 128 << 20;

#[derive(Clone, Debug)]
struct Found {
    path: PathBuf,
    offset: u32,
    bold: bool,
    italic: bool,
}

type Index = HashMap<String, Vec<Found>>;

fn be16(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        d.get(i..i.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn be32(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        d.get(i..i.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn signed(d: &[u8], i: usize) -> Option<f64> {
    be16(d, i).map(|v| f64::from(v as i16))
}

fn dirs() -> Vec<PathBuf> {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let mut out: Vec<PathBuf> = var("ATELIER_FONT_DIR").into_iter().collect();
    if cfg!(windows) {
        out.push(
            var("WINDIR")
                .unwrap_or_else(|| r"C:\Windows".into())
                .join("Fonts"),
        );
        out.extend(var("LOCALAPPDATA").map(|l| l.join(r"Microsoft\Windows\Fonts")));
    } else if cfg!(target_os = "macos") {
        out.extend(["/System/Library/Fonts", "/Library/Fonts"].map(PathBuf::from));
        out.extend(var("HOME").map(|h| h.join("Library/Fonts")));
    } else {
        out.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
        out.extend(var("HOME").map(|h| h.join(".local/share/fonts")));
        out.extend(var("HOME").map(|h| h.join(".fonts")));
    }
    out
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut index = Index::new();
        for d in dirs() {
            scan(&d, 0, &mut index);
        }
        index
    })
}

fn scan(dir: &Path, depth: usize, index: &mut Index) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            if depth < 6 {
                scan(&p, depth + 1, index);
            }
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc") {
            let _ = describe(&p, index);
        }
    }
}

fn read_at(f: &mut File, at: u64, len: usize) -> Option<Vec<u8>> {
    if len > 1 << 20 {
        return None;
    }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0; len];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

/// Reads just the names of a font file's faces.
fn describe(path: &Path, index: &mut Index) -> Option<()> {
    let mut f = File::open(path).ok()?;
    let head = read_at(&mut f, 0, 12)?;
    let offsets: Vec<u32> = if head.starts_with(b"ttcf") {
        let n = be32(&head, 8)?.min(64) as usize;
        let t = read_at(&mut f, 12, n * 4)?;
        (0..n).filter_map(|i| be32(&t, i * 4)).collect()
    } else {
        vec![0]
    };
    for offset in offsets {
        let _ = face(&mut f, path, offset, index);
    }
    Some(())
}

fn face(f: &mut File, path: &Path, offset: u32, index: &mut Index) -> Option<()> {
    let head = read_at(f, u64::from(offset), 12)?;
    let n = usize::from(be16(&head, 4)?);
    let dir = read_at(f, u64::from(offset) + 12, n * 16)?;
    let mut table = |tag: &[u8]| {
        let i = (0..n).find(|i| dir.get(i * 16..i * 16 + 4) == Some(tag))?;
        read_at(
            f,
            u64::from(be32(&dir, i * 16 + 8)?),
            be32(&dir, i * 16 + 12)? as usize,
        )
    };
    let names = table(b"name")?;
    let os2 = table(b"OS/2").unwrap_or_default();
    let selection = be16(&os2, 62).unwrap_or(0);
    let text = usize::from(be16(&names, 4)?);
    let mut found = Vec::new();
    for i in 0..usize::from(be16(&names, 2)?) {
        let at = 6 + i * 12;
        let (Some(platform), Some(id), Some(len), Some(from)) = (
            be16(&names, at),
            be16(&names, at + 6),
            be16(&names, at + 8),
            be16(&names, at + 10),
        ) else {
            break;
        };
        // The family (1), and the full name (4) some files ask for.
        if !matches!(id, 1 | 4) || platform == 1 {
            continue;
        }
        let from = text + usize::from(from);
        let Some(b) = names.get(from..from + usize::from(len)) else {
            continue;
        };
        let units: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        let name = String::from_utf16_lossy(&units).to_lowercase();
        if !found.contains(&name) {
            found.push(name);
        }
    }
    for name in found {
        index.entry(name).or_default().push(Found {
            path: path.to_owned(),
            offset,
            bold: selection & 32 != 0,
            italic: selection & 1 != 0,
        });
    }
    Some(())
}

/// A face picked out of its file as a font of its own.
fn extract(data: &[u8], offset: usize) -> Option<BTreeMap<[u8; 4], Vec<u8>>> {
    let n = usize::from(be16(data, offset + 4)?);
    let mut out = BTreeMap::new();
    for i in 0..n {
        let at = offset + 12 + i * 16;
        let tag: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
        let from = be32(data, at + 8)? as usize;
        let len = be32(data, at + 12)? as usize;
        if let Some(t) = data.get(from..from.checked_add(len)?) {
            out.insert(tag, t.to_vec());
        }
    }
    Some(out)
}

fn assemble(tables: &BTreeMap<[u8; 4], Vec<u8>>, version: [u8; 4]) -> Vec<u8> {
    let n = tables.len();
    let log = n.max(1).ilog2();
    let range = 16usize << log;
    let mut out = version.to_vec();
    for v in [n, range, log as usize, n * 16 - range.min(n * 16)] {
        out.extend((v as u16).to_be_bytes());
    }
    let mut at = 12 + n * 16;
    let mut body = Vec::new();
    for (tag, t) in tables {
        let sum = t.chunks(4).fold(0u32, |a, c| {
            let mut w = [0; 4];
            w[..c.len()].copy_from_slice(c);
            a.wrapping_add(u32::from_be_bytes(w))
        });
        out.extend(tag);
        out.extend(sum.to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((t.len() as u32).to_be_bytes());
        body.extend(t);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        at = 12 + n * 16 + body.len();
    }
    out.extend(body);
    out
}

pub struct Face {
    pub name: String,
    tables: BTreeMap<[u8; 4], Vec<u8>>,
    program: FontProgram,
    pub upem: f64,
    /// Above and below the baseline, and the whole line, per em.
    pub ascent: f64,
    pub descent: f64,
    pub line: f64,
    pub fake_bold: bool,
    pub fake_italic: bool,
    symbol: bool,
    has_symbols: bool,
    pub cff: bool,
    /// The glyphs used, and a character each stands for.
    pub used: BTreeMap<u32, char>,
}

impl Face {
    fn load(found: &Found, want: (bool, bool)) -> Result<Face, &'static str> {
        let bad = "could not be read";
        if std::fs::metadata(&found.path).map_err(|_| bad)?.len() > MAX_FONT {
            return Err(bad);
        }
        let data = std::fs::read(&found.path).map_err(|_| bad)?;
        let tables = extract(&data, found.offset as usize).ok_or(bad)?;
        let get = |t: &[u8; 4]| tables.get(t).map_or(&[][..], |v| v.as_slice());
        let os2 = get(b"OS/2");
        // Restricted licence embedding: the font may not go in the PDF.
        if be16(os2, 8).is_some_and(|f| f & 0xf == 2 || f & 0x200 != 0) {
            return Err("does not allow embedding");
        }
        let cff = tables.contains_key(b"CFF ");
        if cff && cff_is_cid(get(b"CFF ")) {
            return Err(bad);
        }
        let upem = f64::from(be16(get(b"head"), 18).ok_or(bad)?.max(16));
        let hhea = get(b"hhea");
        let (ha, hd, hg) = (
            signed(hhea, 4).unwrap_or(800.0),
            -signed(hhea, 6).unwrap_or(-200.0),
            signed(hhea, 8).unwrap_or(0.0),
        );
        let (mut a, mut d) = (
            be16(os2, 74).map_or(ha, f64::from),
            be16(os2, 76).map_or(hd, f64::from),
        );
        let mut line = a + d + (hg - (a + d - ha - hd)).max(0.0);
        if be16(os2, 62).is_some_and(|s| s & 128 != 0) {
            a = signed(os2, 68).unwrap_or(a);
            d = -signed(os2, 70).unwrap_or(-d);
            line = a + d + signed(os2, 72).unwrap_or(0.0);
        }
        let version = if cff { *b"OTTO" } else { [0, 1, 0, 0] };
        let program = FontProgram::parse(&assemble(&tables, version)).map_err(|_| bad)?;
        let (has_symbols, symbol) = match &program {
            FontProgram::TrueType(t) => (
                t.has_symbol_cmap(),
                t.has_symbol_cmap() && !t.has_unicode_cmap(),
            ),
            _ => (false, false),
        };
        let name: String = postscript_name(get(b"name")).unwrap_or_else(|| "Font".into());
        Ok(Face {
            name,
            program,
            upem,
            ascent: a / upem,
            descent: d / upem,
            line: line / upem,
            fake_bold: want.0 && !found.bold,
            fake_italic: want.1 && !found.italic,
            symbol,
            has_symbols,
            cff,
            tables,
            used: BTreeMap::new(),
        })
    }

    pub fn glyph(&self, c: char) -> Option<u32> {
        let code = c as u32;
        let by_code = |v: u32| self.program.glyph_by_code(v as u8);
        // Only a symbol font's own codes: others would go by the Mac table.
        let g = if self.has_symbols {
            match code {
                0xf000..=0xf0ff => by_code(code & 0xff),
                0..=0xff if self.symbol => by_code(code),
                _ => None,
            }
        } else {
            None
        };
        g.or_else(|| self.program.glyph_by_unicode(c))
            .filter(|g| *g != 0)
    }

    pub fn advance(&self, gid: u32) -> f64 {
        self.program.advance(gid).unwrap_or(0.5)
    }

    pub fn bbox(&self) -> [f64; 4] {
        let h = self.tables.get(b"head").map_or(&[][..], |v| v);
        [36, 38, 40, 42].map(|i| signed(h, i).unwrap_or(0.0) / self.upem * 1000.0)
    }

    /// The font program to embed: the CFF table, or a TrueType font whose
    /// unused glyphs are empty.
    pub fn embed(&self) -> Vec<u8> {
        if self.cff {
            return self.tables.get(b"CFF ").cloned().unwrap_or_default();
        }
        self.subset()
            .unwrap_or_else(|| assemble(&self.tables, [0, 1, 0, 0]))
    }

    fn subset(&self) -> Option<Vec<u8>> {
        let t = |k: &[u8; 4]| self.tables.get(k).map(Vec::as_slice);
        let (glyf, loca, head) = (t(b"glyf")?, t(b"loca")?, t(b"head")?);
        let long = be16(head, 50)? == 1;
        let count = usize::from(be16(t(b"maxp")?, 4)?);
        let span = |g: usize| {
            let at = |i: usize| {
                if long {
                    be32(loca, i * 4).map(|v| v as usize)
                } else {
                    be16(loca, i * 2).map(|v| usize::from(v) * 2)
                }
            };
            let (a, b) = (at(g)?, at(g + 1)?);
            glyf.get(a..b)
        };
        let mut keep = vec![false; count];
        let mut todo: Vec<usize> = self.used.keys().map(|g| *g as usize).collect();
        todo.push(0);
        while let Some(g) = todo.pop() {
            if g >= count || keep[g] {
                continue;
            }
            keep[g] = true;
            let d = span(g).unwrap_or(&[]);
            if be16(d, 0).is_some_and(|n| (n as i16) < 0) {
                let mut at = 10;
                while let (Some(flags), Some(part)) = (be16(d, at), be16(d, at + 2)) {
                    todo.push(usize::from(part));
                    at += if flags & 1 != 0 { 8 } else { 6 };
                    at += match flags {
                        f if f & 8 != 0 => 2,
                        f if f & 0x40 != 0 => 4,
                        f if f & 0x80 != 0 => 8,
                        _ => 0,
                    };
                    if flags & 0x20 == 0 {
                        break;
                    }
                }
            }
        }
        let (mut new_glyf, mut new_loca) = (Vec::new(), Vec::new());
        for (g, kept) in keep.iter().enumerate() {
            new_loca.extend((new_glyf.len() as u32).to_be_bytes());
            if *kept {
                new_glyf.extend(span(g).unwrap_or(&[]));
                while new_glyf.len() % 4 != 0 {
                    new_glyf.push(0);
                }
            }
        }
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        let mut out = BTreeMap::new();
        for k in [b"hhea", b"hmtx", b"maxp", b"cvt ", b"fpgm", b"prep"] {
            if let Some(d) = t(k) {
                out.insert(*k, d.to_vec());
            }
        }
        let mut head = head.to_vec();
        head.get_mut(50..52)?.copy_from_slice(&[0, 1]);
        out.insert(*b"head", head);
        out.insert(*b"glyf", new_glyf);
        out.insert(*b"loca", new_loca);
        Some(assemble(&out, [0, 1, 0, 0]))
    }
}

fn postscript_name(names: &[u8]) -> Option<String> {
    let text = usize::from(be16(names, 4)?);
    (0..usize::from(be16(names, 2)?)).find_map(|i| {
        let at = 6 + i * 12;
        if be16(names, at)? != 3 || be16(names, at + 6)? != 6 {
            return None;
        }
        let from = text + usize::from(be16(names, at + 10)?);
        let b = names.get(from..from + usize::from(be16(names, at + 8)?))?;
        let s: String = b
            .chunks_exact(2)
            .map(|c| c[1] as char)
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        Some(s).filter(|s| !s.is_empty())
    })
}

/// Whether a CFF font is CID-keyed: its Top DICT has the ROS operator.
fn cff_is_cid(d: &[u8]) -> bool {
    let check = || {
        let skip = |at: usize| {
            let n = usize::from(be16(d, at)?);
            if n == 0 {
                return Some((at + 2, at + 2));
            }
            let size = usize::from(*d.get(at + 2)?);
            let off = |i: usize| {
                let from = at + 3 + i * size;
                let b = d.get(from..from + size)?;
                Some(b.iter().fold(0usize, |a, v| a << 8 | usize::from(*v)))
            };
            let base = at + 2 + (n + 1) * size;
            Some((base + off(0)?, base + off(n)?))
        };
        let (_, names_end) = skip(usize::from(*d.get(2)?))?;
        let (from, to) = skip(names_end)?;
        Some(d.get(from..to)?.windows(2).any(|w| w == [12, 30]))
    };
    check().unwrap_or(true)
}

/// Families that stand in for one another, the closest in width first.
const ALIKE: &[&[&str]] = &[
    &["calibri", "carlito"],
    &["cambria", "caladea"],
    &["arial", "helvetica", "liberation sans", "arimo"],
    &["times new roman", "times", "liberation serif", "tinos"],
    &["courier new", "courier", "liberation mono", "cousine"],
    // LibreOffice's bullets and symbols.
    &["opensymbol", "starsymbol", "segoe ui symbol", "dejavu sans"],
];
const FALLBACK: &[&str] = &[
    "arial",
    "liberation sans",
    "dejavu sans",
    "segoe ui",
    "segoe ui symbol",
    "cambria math",
    // Scripts the fonts above leave out: Indic, Thai and Lao, Ethiopic,
    // Cherokee and others, as Windows, the Mac and Linux ship them.
    "nirmala ui",
    "leelawadee ui",
    "ebrima",
    "gadugi",
    "segoe ui historic",
    "segoe ui emoji",
    "mangal",
    "kohinoor devanagari",
    "thonburi",
    "noto sans devanagari",
    "noto sans thai",
    "ms gothic",
    "yu gothic",
    "microsoft yahei",
    "simsun",
    "malgun gothic",
    "arial unicode ms",
    "noto sans",
    "wenquanyi zen hei",
];

#[derive(Default)]
pub struct Fonts {
    pub faces: Vec<Face>,
    by_name: HashMap<(String, bool, bool), Option<usize>>,
    by_char: HashMap<(String, bool, bool, char), (usize, u32)>,
    warnings: Vec<String>,
    /// Characters no installed font has, in the order met.
    missing: Vec<char>,
    /// Refuse instead of substituting: the family asked for must be installed,
    /// and every character must have a glyph. A missing bold or italic face is
    /// simulated from the family's other faces, as PDFsharp does.
    pub strict: bool,
}

impl Fonts {
    /// A font set that refuses substitution when `strict` is set.
    pub fn strict(strict: bool) -> Self {
        Fonts {
            strict,
            ..Default::default()
        }
    }

    /// What could not be done as asked, with the characters no font has
    /// gathered into one note.
    pub fn take_warnings(&mut self) -> Vec<String> {
        let mut out = std::mem::take(&mut self.warnings);
        let missing = std::mem::take(&mut self.missing);
        let named = |c: &char| format!("{c} (U+{:04X})", *c as u32);
        let shown = missing
            .iter()
            .take(12)
            .map(named)
            .collect::<Vec<_>>()
            .join(", ");
        match missing.len() {
            0 => {}
            1 => out.push(format!("No installed font has the character {shown}.")),
            2..=12 => out.push(format!("No installed font has these characters: {shown}.")),
            n => out.push(format!(
                "No installed font has {n} of the characters used, among them {shown}."
            )),
        }
        out
    }

    fn named(&mut self, family: &str, bold: bool, italic: bool) -> Option<usize> {
        let key = (family.to_owned(), bold, italic);
        if let Some(hit) = self.by_name.get(&key) {
            return *hit;
        }
        let mut list: Vec<&Found> = index().get(family).map_or(vec![], |v| v.iter().collect());
        list.sort_by_key(|f| (f.bold != bold, f.italic != italic));
        let mut made = None;
        for f in list {
            match Face::load(f, (bold, italic)) {
                Ok(face) => {
                    made = Some(self.faces.len());
                    self.faces.push(face);
                    break;
                }
                Err(why) if why.contains("embedding") => {
                    self.warn(format!("The font {family} {why}; another was used."));
                }
                Err(_) => {}
            }
        }
        self.by_name.insert(key, made);
        made
    }

    fn warn(&mut self, text: String) {
        if !self.warnings.contains(&text) {
            self.warnings.push(text);
        }
    }

    /// The face for a family, or the closest to it that is installed.
    pub fn face(&mut self, family: &str, bold: bool, italic: bool) -> Result<usize, String> {
        // Some writers give a list to try in turn: "Liberation Sans;Arial".
        let clean = |n: &str| n.trim().trim_matches(['"', '\'']).trim().to_owned();
        let listed: Vec<String> = family
            .split([';', ','])
            .map(clean)
            .filter(|n| !n.is_empty())
            .take(8)
            .collect();
        if self.strict {
            for n in &listed {
                let name = n.to_lowercase();
                if index().contains_key(&name)
                    && let Some(f) = self.named(&name, bold, italic)
                {
                    return Ok(f);
                }
            }
            let style = match (bold, italic) {
                (false, false) => "regular",
                (true, false) => "bold",
                (false, true) => "italic",
                (true, true) => "bold italic",
            };
            return Err(format!(
                "the font {family} ({style}) is not installed or cannot be embedded"
            ));
        }
        for n in &listed {
            if let Some(f) = self.named(&n.to_lowercase(), bold, italic) {
                return Ok(f);
            }
        }
        // Named in notes as the document spells it.
        let shown = listed.first().cloned().unwrap_or_default();
        let family = shown.to_lowercase();
        // Word's name for a font's letters of one region.
        for end in [" ce", " cyr", " greek", " tur", " baltic"] {
            if let Some(f) = family
                .strip_suffix(end)
                .and_then(|n| self.named(n, bold, italic))
            {
                return Ok(f);
            }
        }
        let alike = ALIKE.iter().find(|g| g.contains(&family.as_str()));
        let generic: &[&str] = match family.as_str() {
            f if ["courier", "mono", "consol", "code"]
                .iter()
                .any(|k| f.contains(k)) =>
            {
                ALIKE[4]
            }
            f if [
                "times", "serif", "roman", "georgia", "garamond", "cambria", "book", "palatino",
            ]
            .iter()
            .any(|k| f.contains(k))
                && !f.contains("sans") =>
            {
                ALIKE[3]
            }
            _ => ALIKE[2],
        };
        if alike.is_none() && family.chars().any(char::is_alphanumeric) {
            self.warn(format!(
                "The font {shown} is not installed; a similar one was used."
            ));
        }
        let names: Vec<&str> = alike
            .into_iter()
            .flat_map(|g| g.iter())
            .chain(generic)
            .chain(FALLBACK)
            .copied()
            .collect();
        for n in names {
            if let Some(f) = self.named(n, bold, italic) {
                return Ok(f);
            }
        }
        let mut any: Vec<String> = index().keys().cloned().collect();
        any.sort();
        for n in any {
            if let Some(f) = self.named(&n, bold, italic) {
                return Ok(f);
            }
        }
        Err("no usable fonts are installed".into())
    }

    /// The face and glyph that draw a character.
    pub fn glyph(
        &mut self,
        family: &str,
        bold: bool,
        italic: bool,
        c: char,
    ) -> Result<(usize, u32), String> {
        let key = (family.to_owned(), bold, italic, c);
        if let Some(hit) = self.by_char.get(&key) {
            return Ok(*hit);
        }
        let first = self.face(family, bold, italic)?;
        let plain = match c {
            '\u{a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' => Some(' '),
            '\u{2011}' => Some('-'),
            // The bullets Word takes from Symbol and Wingdings.
            '\u{f0b7}' => Some('\u{2022}'),
            '\u{f0a7}' => Some('\u{25aa}'),
            '\u{f0d8}' => Some('\u{27a2}'),
            '\u{f0fc}' => Some('\u{2713}'),
            '\u{f076}' => Some('\u{2756}'),
            '\u{f0a8}' => Some('\u{25a1}'),
            '\u{f06f}' => Some('\u{25a1}'),
            '\u{f0e0}' => Some('\u{2192}'),
            _ => None,
        };
        let mut hit = [Some(c), plain]
            .into_iter()
            .flatten()
            .find_map(|c| self.faces[first].glyph(c))
            .map(|g| (first, g));
        if hit.is_none() {
            for n in FALLBACK {
                if let Some(f) = self.named(n, bold, italic) {
                    if let Some(g) = self.faces[f].glyph(c) {
                        hit = Some((f, g));
                        break;
                    }
                }
            }
        }
        if hit.is_none() && self.strict {
            return Err(format!(
                "no installed font has the character {c} (U+{:04X})",
                c as u32
            ));
        }
        let (f, g) = hit.unwrap_or_else(|| {
            if !self.missing.contains(&c) && self.missing.len() < 10_000 {
                self.missing.push(c);
            }
            (first, 0)
        });
        self.faces[f].used.entry(g).or_insert(plain.unwrap_or(c));
        self.by_char.insert(key, (f, g));
        Ok((f, g))
    }
}
