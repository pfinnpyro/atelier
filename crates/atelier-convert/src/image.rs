//! Pictures: JPEG goes into the PDF as it is; PNG, GIF and BMP are read.

use atelier_filters::{Predictor, apply_predictor, inflate_limited};

use crate::zip::{u16le, u32le};

/// A decoded picture this large takes about 450 MB on its way into the PDF;
/// photos, as JPEG, are not decoded and are not held to it.
const MAX_PIXELS: usize = 50_000_000;

pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// 1 gray, 3 RGB, 4 CMYK.
    pub channels: usize,
    pub data: Vec<u8>,
    pub jpeg: bool,
    /// JPEG CMYK as Adobe writes it, inverted.
    pub inverted: bool,
    pub alpha: Option<Vec<u8>>,
}

fn be32(d: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn be16(d: &[u8], i: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(
        d.get(i..i.checked_add(2)?)?.try_into().ok()?,
    )))
}

/// About how many bytes a picture takes once read, from its header alone,
/// so that one too large for what is left is passed over unread.
pub fn read_size(d: &[u8]) -> usize {
    let pixels = match d {
        [0x89, b'P', b'N', b'G', ..] => be32(d, 16)
            .zip(be32(d, 20))
            .map(|(w, h)| w.saturating_mul(h)),
        [b'G', b'I', b'F', ..] => u16le(d, 6)
            .zip(u16le(d, 8))
            .map(|(w, h)| usize::from(w) * usize::from(h)),
        [b'B', b'M', ..] => u32le(d, 18)
            .zip(u32le(d, 22))
            .map(|(w, h)| (w as usize).saturating_mul((h as i32).unsigned_abs() as usize)),
        _ => None,
    };
    // The picture and its clearness, as kept for the PDF.
    pixels.map_or(d.len(), |p| p.saturating_mul(4))
}

pub fn read(d: &[u8]) -> Option<Picture> {
    match d {
        [0xff, 0xd8, ..] => jpeg(d),
        [0x89, b'P', b'N', b'G', ..] => png(d),
        [b'G', b'I', b'F', ..] => gif(d),
        [b'B', b'M', ..] => bmp(d.get(14..)?, u32le(d, 10)?.checked_sub(14)? as usize),
        _ => None,
    }
}

pub(crate) fn composition_dimensions(d: &[u8]) -> Option<(usize, usize)> {
    let dimensions = if d.starts_with(b"\x89PNG\r\n\x1a\n") && d.get(12..16)? == b"IHDR" {
        (be32(d, 16)?, be32(d, 20)?)
    } else if d.starts_with(&[0xff, 0xd8]) && d.windows(2).rev().any(|pair| pair == [0xff, 0xd9]) {
        let (width, height, _, _) = jpeg_header(d)?;
        (width, height)
    } else {
        return None;
    };
    if dimensions.0.checked_mul(dimensions.1)? > MAX_PIXELS
        || dimensions.0 == 0
        || dimensions.1 == 0
    {
        return None;
    }
    if d.starts_with(&[0xff, 0xd8]) {
        atelier_filters::decode_dct(d, None).ok()?;
    }
    Some(dimensions)
}

fn jpeg(d: &[u8]) -> Option<Picture> {
    let (width, height, channels, adobe) = jpeg_header(d)?;
    Some(Picture {
        width,
        height,
        channels,
        data: d.to_vec(),
        jpeg: true,
        inverted: adobe && channels == 4,
        alpha: None,
    })
}

fn jpeg_header(d: &[u8]) -> Option<(usize, usize, usize, bool)> {
    let mut at = 2;
    let mut adobe = false;
    loop {
        while *d.get(at)? != 0xff {
            at += 1;
        }
        let m = *d.get(at + 1)?;
        if m == 0xff {
            at += 1;
            continue;
        }
        if m == 0x01 || (0xd0..=0xd8).contains(&m) || m == 0 {
            at += 2;
            continue;
        }
        let len = be16(d, at + 2)?;
        if m == 0xee && d.get(at + 4..at + 9) == Some(b"Adobe") {
            adobe = true;
        }
        if matches!(m, 0xc0..=0xc2) {
            let (height, width) = (be16(d, at + 5)?, be16(d, at + 7)?);
            let channels = usize::from(*d.get(at + 9)?);
            let ok = *d.get(at + 4)? == 8 && matches!(channels, 1 | 3 | 4) && width * height > 0;
            return ok.then_some((width, height, channels, adobe));
        }
        if matches!(m, 0xda | 0xd9) {
            return None;
        }
        at += 2 + len.max(2);
    }
}

fn rgb(width: usize, height: usize, rgba: &[u8]) -> Picture {
    let data = rgba
        .chunks_exact(4)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let clear = rgba.chunks_exact(4).any(|p| p[3] != 255);
    Picture {
        width,
        height,
        channels: 3,
        data,
        jpeg: false,
        inverted: false,
        alpha: clear.then(|| rgba.chunks_exact(4).map(|p| p[3]).collect()),
    }
}

fn png(d: &[u8]) -> Option<Picture> {
    let (mut at, mut idat) = (8, Vec::new());
    let (mut palette, mut trns, mut head): (&[u8], &[u8], &[u8]) = (&[], &[], &[]);
    while let Some(len) = be32(d, at) {
        let kind = d.get(at + 4..at + 8)?;
        let Some(body) = d.get(at + 8..(at + 8).checked_add(len)?) else {
            break;
        };
        match kind {
            b"IHDR" => head = body,
            b"PLTE" => palette = body,
            b"tRNS" => trns = body,
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        at += 12 + len;
    }
    let (w, h) = (be32(head, 0)?, be32(head, 4)?);
    let (bits, kind) = (*head.get(8)?, *head.get(9)?);
    let colors = match kind {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    if !matches!(bits, 1 | 2 | 4 | 8 | 16)
        || (bits < 8 && !matches!(kind, 0 | 3))
        || w == 0
        || h == 0
        || w.checked_mul(h)? > MAX_PIXELS
    {
        return None;
    }
    let passes: &[[usize; 4]] = if *head.get(12)? == 1 {
        &[
            [0, 0, 8, 8],
            [4, 0, 8, 8],
            [0, 4, 4, 8],
            [2, 0, 4, 4],
            [0, 2, 2, 4],
            [1, 0, 2, 2],
            [0, 1, 1, 2],
        ]
    } else {
        &[[0, 0, 1, 1]]
    };
    let per = colors * usize::from(bits);
    let size = |p: &[usize; 4]| {
        let pw = w.saturating_sub(p[0]).div_ceil(p[2]);
        let ph = h.saturating_sub(p[1]).div_ceil(p[3]);
        (pw, if pw == 0 { 0 } else { ph })
    };
    let total: usize = passes
        .iter()
        .map(|p| {
            let (pw, ph) = size(p);
            ph * (1 + (pw * per).div_ceil(8))
        })
        .sum();
    let raw = inflate_limited(idat.get(2..)?, total.checked_add(1024)?).ok()?;
    let mut rgba = vec![0u8; w * h * 4];
    let mut from = 0;
    for p in passes {
        let (pw, ph) = size(p);
        if ph == 0 {
            continue;
        }
        let row = (pw * per).div_ceil(8);
        let part = raw.get(from..from + ph * (row + 1))?.to_vec();
        from += ph * (row + 1);
        let part = apply_predictor(
            part,
            &Predictor {
                predictor: 15,
                colors: colors as u8,
                bits_per_component: bits,
                columns: pw as u32,
            },
        )
        .ok()?;
        for y in 0..ph {
            let line = part.get(y * row..(y + 1) * row)?;
            for x in 0..pw {
                let raw = |c: usize| {
                    let i = x * colors + c;
                    match bits {
                        16 => u16::from_be_bytes([line[i * 2], line[i * 2 + 1]]),
                        8 => u16::from(line[i]),
                        b => {
                            let b = usize::from(b);
                            let s = 8 - b - (i * b) % 8;
                            u16::from(line[i * b / 8] >> s) & ((1 << b) - 1)
                        }
                    }
                };
                let eight = |v: u16| match bits {
                    16 => (v >> 8) as u8,
                    b => (u32::from(v) * 255 / ((1u32 << b) - 1)) as u8,
                };
                let key = |c: usize| be16(trns, c * 2) == Some(usize::from(raw(c)));
                let px = match kind {
                    0 => {
                        let v = eight(raw(0));
                        [v, v, v, if key(0) { 0 } else { 255 }]
                    }
                    2 => {
                        let clear = key(0) && key(1) && key(2);
                        [
                            eight(raw(0)),
                            eight(raw(1)),
                            eight(raw(2)),
                            if clear { 0 } else { 255 },
                        ]
                    }
                    3 => {
                        let i = usize::from(raw(0));
                        let c = palette.get(i * 3..i * 3 + 3).unwrap_or(&[0, 0, 0]);
                        [c[0], c[1], c[2], trns.get(i).copied().unwrap_or(255)]
                    }
                    4 => {
                        let v = eight(raw(0));
                        [v, v, v, eight(raw(1))]
                    }
                    _ => [eight(raw(0)), eight(raw(1)), eight(raw(2)), eight(raw(3))],
                };
                let to = ((p[1] + y * p[3]) * w + p[0] + x * p[2]) * 4;
                rgba.get_mut(to..to + 4)?.copy_from_slice(&px);
            }
        }
    }
    Some(rgb(w, h, &rgba))
}

fn gif(d: &[u8]) -> Option<Picture> {
    let (w, h) = (usize::from(u16le(d, 6)?), usize::from(u16le(d, 8)?));
    if w == 0 || h == 0 || w * h > MAX_PIXELS {
        return None;
    }
    let flags = *d.get(10)?;
    let size = |f: u8| {
        if f & 0x80 != 0 {
            3 << ((f & 7) + 1)
        } else {
            0usize
        }
    };
    let mut palette = d.get(13..13 + size(flags))?;
    let mut at = 13 + size(flags);
    let mut clear = None;
    loop {
        match *d.get(at)? {
            0x21 => {
                if *d.get(at + 1)? == 0xf9 && *d.get(at + 3)? & 1 != 0 {
                    clear = Some(*d.get(at + 6)?);
                }
                at += 2;
                while *d.get(at)? != 0 {
                    at += 1 + usize::from(d[at]);
                }
                at += 1;
            }
            0x2c => break,
            _ => return None,
        }
    }
    let n = |i: usize| u16le(d, at + i).map(usize::from);
    let (x0, y0, iw, ih) = (n(1)?, n(3)?, n(5)?, n(7)?);
    if iw.checked_mul(ih)? > MAX_PIXELS {
        return None;
    }
    let f = *d.get(at + 9)?;
    at += 10;
    if size(f) > 0 {
        palette = d.get(at..at + size(f))?;
        at += size(f);
    }
    let min = u32::from(*d.get(at)?);
    if !(1..=11).contains(&min) {
        return None;
    }
    at += 1;
    let mut packed = Vec::new();
    while let Some(len) = d.get(at).map(|l| usize::from(*l)).filter(|l| *l > 0) {
        packed.extend_from_slice(d.get(at + 1..at + 1 + len).unwrap_or(&[]));
        at += 1 + len;
    }
    // LZW, least significant bit first.
    let (reset, end) = (1usize << min, (1usize << min) + 1);
    let mut table: Vec<(usize, u8, u8)> = Vec::new();
    let start = |t: &mut Vec<(usize, u8, u8)>| {
        t.clear();
        t.extend((0..reset + 2).map(|i| (usize::MAX, i as u8, i as u8)));
    };
    start(&mut table);
    let (mut bits, mut have, mut width) = (0u32, 0u32, min + 1);
    let mut prev: Option<usize> = None;
    let mut out: Vec<u8> = Vec::new();
    for b in packed {
        bits |= u32::from(b) << have;
        have += 8;
        while have >= width {
            let code = (bits & ((1 << width) - 1)) as usize;
            bits >>= width;
            have -= width;
            if code == reset {
                start(&mut table);
                width = min + 1;
                prev = None;
                continue;
            }
            if code == end || out.len() >= iw * ih {
                break;
            }
            if code > table.len() || (code == table.len() && prev.is_none()) {
                break;
            }
            if let Some(p) = prev {
                let first = if code < table.len() {
                    table[code].2
                } else {
                    table[p].2
                };
                if table.len() < 4096 {
                    table.push((p, first, table[p].2));
                }
            }
            let mut c = code.min(table.len() - 1);
            let from = out.len();
            loop {
                out.push(table[c].1);
                if table[c].0 == usize::MAX {
                    break;
                }
                c = table[c].0;
            }
            out[from..].reverse();
            prev = Some(code);
            if table.len() == 1 << width && width < 12 {
                width += 1;
            }
        }
    }
    let mut rows: Vec<usize> = (0..ih).collect();
    if f & 0x40 != 0 {
        rows = [(0, 8), (4, 8), (2, 4), (1, 2)]
            .iter()
            .flat_map(|(a, s)| (*a..ih).step_by(*s))
            .collect();
    }
    let mut rgba = vec![0u8; w * h * 4];
    for (i, v) in out.iter().take(iw * ih).enumerate() {
        let (x, y) = (x0 + i % iw, y0 + rows[i / iw]);
        if x < w && y < h && Some(*v) != clear {
            let c = palette
                .get(usize::from(*v) * 3..usize::from(*v) * 3 + 3)
                .unwrap_or(&[0, 0, 0]);
            rgba[(y * w + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    Some(rgb(w, h, &rgba))
}

/// A bitmap from its info header on, with the pixels at `at` from there.
pub fn bmp(d: &[u8], at: usize) -> Option<Picture> {
    let head = u32le(d, 0)? as usize;
    let w = u32le(d, 4)? as usize;
    let tall = u32le(d, 8)? as i32;
    let h = tall.unsigned_abs() as usize;
    let bits = usize::from(u16le(d, 14)?);
    if head < 40 || u32le(d, 16)? != 0 || w == 0 || h == 0 || w.checked_mul(h)? > MAX_PIXELS {
        return None;
    }
    let palette = d.get(head..)?;
    let row = w.checked_mul(bits)?.div_ceil(32) * 4;
    // All the rows must be there before room is made for them.
    if at.checked_add(row.checked_mul(h)?)? > d.len() {
        return None;
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let y = if tall > 0 { h - 1 - y } else { y };
        let from = at.checked_add(y * row)?;
        let line = d.get(from..from + row)?;
        for x in 0..w {
            let c = match bits {
                24 => line.get(x * 3..x * 3 + 3)?,
                32 => line.get(x * 4..x * 4 + 3)?,
                1 | 4 | 8 => {
                    let v = line[x * bits / 8] >> (8 - bits - (x * bits) % 8);
                    let i = usize::from(v) & ((1 << bits) - 1);
                    palette.get(i * 4..i * 4 + 3)?
                }
                _ => return None,
            };
            rgba.extend([c[2], c[1], c[0], 255]);
        }
    }
    Some(rgb(w, h, &rgba))
}
