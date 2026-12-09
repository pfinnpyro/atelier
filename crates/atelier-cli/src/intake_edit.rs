//! Intake jobs that change an uploaded PDF inside the worker process, so the
//! host never parses the upload itself.

use std::io::Write;
use std::sync::Arc;

use atelier_form::{Session, WatermarkPlacement, place_watermark};
use atelier_syntax::{Document, Error};

const MAX_STAMPS: usize = 2_000;
const MAX_PAGES: usize = 2_000;
const MAX_OUTPUT: usize = 64 << 20;

/// Opens an upload with the same checks as `atelier intake`.
pub(crate) fn open_upload(bytes: Vec<u8>) -> Result<Document, String> {
    let doc = Document::open_unencrypted_only(bytes).map_err(|error| match error {
        Error::Password => "intake refuses encrypted PDFs",
        _ => "intake requires a PDF with intact cross-reference data",
    })?;
    if atelier_pgp::protected_payload(&doc)
        .map_err(|_| "invalid protected PDF")?
        .is_some()
    {
        return Err("intake refuses OpenPGP-protected PDFs".into());
    }
    super::validate_intake_objects(&doc)?;
    let pages = doc.pages().map_err(|_| "invalid page tree")?;
    if pages.is_empty() || pages.len() > MAX_PAGES {
        return Err("intake page count is outside limits".into());
    }
    Ok(doc)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err("intake job input is truncated".into());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u32(&mut self) -> Result<usize, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }

    fn f64(&mut self) -> Result<f64, String> {
        let mut b = [0; 8];
        b.copy_from_slice(self.take(8)?);
        Ok(f64::from_le_bytes(b))
    }
}

fn write_result(bytes: &[u8], pages: usize) -> Result<(), String> {
    if bytes.len() > MAX_OUTPUT || pages == 0 || pages > MAX_PAGES * 2 {
        return Err("intake output exceeds limits".into());
    }
    let mut out = std::io::stdout().lock();
    out.write_all(&(pages as u32).to_le_bytes())
        .and_then(|()| out.write_all(bytes))
        .map_err(|_| "cannot write intake result".into())
}

/// Places one-page tiles on pages of the upload and optionally appends a PDF.
///
/// Input, little-endian: stamp count; per stamp its zero-based page, the
/// top-left bounds as fractions of the page (x, y, width, height), opacity,
/// one foreground byte, and the tile PDF's length and bytes; then the
/// appended PDF's length (0 for none) and bytes; then the upload.
/// Output: the page count, then the PDF.
pub(crate) fn stamp(input: Vec<u8>) -> Result<(), String> {
    let mut r = Reader(&input);
    let count = r.u32()?;
    if count > MAX_STAMPS {
        return Err("too many intake stamps".into());
    }
    let mut stamps = Vec::with_capacity(count);
    for _ in 0..count {
        let page = r.u32()?;
        let bounds = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
        let opacity = r.f64()?;
        let foreground = r.take(1)?[0] != 0;
        let len = r.u32()?;
        let tile = r.take(len)?;
        let fits = bounds.iter().all(|v| (0.0..=1.0).contains(v))
            && bounds[2] > 0.0
            && bounds[3] > 0.0
            && bounds[0] + bounds[2] <= 1.0 + 1e-9
            && bounds[1] + bounds[3] <= 1.0 + 1e-9;
        if !fits || !(0.0..=1.0).contains(&opacity) {
            return Err("invalid intake stamp placement".into());
        }
        let placement = WatermarkPlacement {
            bounds,
            opacity,
            rotation: 0.0,
            foreground,
        };
        stamps.push((page, placement, tile));
    }
    let append_len = r.u32()?;
    let append = r.take(append_len)?;
    let doc = open_upload(r.0.to_vec())?;
    let pages = doc.pages().map_err(|_| "invalid page tree")?;
    let mut update = doc.update();
    for (index, placement, tile) in &stamps {
        let page = pages
            .get(*index)
            .ok_or("stamp page index is out of range")?;
        if page.rotate != 0 {
            return Err("intake refuses rotated pages".into());
        }
        let tile = Document::open(tile.to_vec()).map_err(|_| "invalid stamp tile")?;
        place_watermark(&mut update, &tile, &[*index], placement)
            .map_err(|_| "cannot place intake stamp")?;
    }
    let bytes = update.to_bytes().map_err(|_| "cannot save stamped PDF")?;
    let stamped = doc.reopen(bytes).map_err(|_| "cannot reopen stamped PDF")?;
    if append.is_empty() {
        let count = stamped.pages().map_err(|_| "invalid page tree")?.len();
        return write_result(stamped.data(), count);
    }
    let manifest = Document::open(append.to_vec()).map_err(|_| "invalid appended PDF")?;
    let mut session = Session::new(Arc::new(stamped));
    session
        .insert_file(Arc::new(manifest), usize::MAX)
        .map_err(|_| "cannot append pages")?;
    let built = session.build().map_err(|_| "cannot append pages")?;
    let count = built.doc.pages().map_err(|_| "invalid page tree")?.len();
    write_result(built.doc.data(), count)
}

/// Copies the listed zero-based pages, or `all`, into a new file holding only
/// what those pages use. Output: the page count, then the PDF.
pub(crate) fn import(list: &str, input: Vec<u8>) -> Result<(), String> {
    let doc = open_upload(input)?;
    let count = doc.pages().map_err(|_| "invalid page tree")?.len();
    let pages: Vec<usize> = if list == "all" {
        (0..count).collect()
    } else {
        list.split(',')
            .map(|p| p.trim().parse::<usize>().map_err(|_| "invalid page list"))
            .collect::<Result<_, _>>()?
    };
    if pages.is_empty() || pages.len() > MAX_PAGES || pages.iter().any(|&p| p >= count) {
        return Err("page list is out of range".into());
    }
    let bytes = Session::new(Arc::new(doc))
        .extract(&pages)
        .map_err(|_| "cannot import intake pages")?;
    write_result(&bytes, pages.len())
}
