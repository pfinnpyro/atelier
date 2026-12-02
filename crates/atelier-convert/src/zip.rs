//! The ZIP container of .docx and .odt files.

use std::collections::HashMap;

/// No one part, and not all of them together, may unpack to more.
const MAX_PART: usize = 256 << 20;
const MAX_TOTAL: usize = 1 << 30;

pub struct Zip<'a> {
    data: &'a [u8],
    parts: HashMap<String, Entry>,
    read: std::cell::Cell<usize>,
}

struct Entry {
    method: u16,
    encrypted: bool,
    packed: usize,
    size: usize,
    at: usize,
}

pub fn u16le(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        d.get(i..i.checked_add(2)?)?.try_into().ok()?,
    ))
}

pub fn u32le(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        d.get(i..i.checked_add(4)?)?.try_into().ok()?,
    ))
}

impl<'a> Zip<'a> {
    pub fn open(data: &'a [u8]) -> Option<Self> {
        let from = data.len().saturating_sub(22 + 65_535);
        let end = (from..data.len().saturating_sub(21))
            .rev()
            .find(|&i| data[i..].starts_with(b"PK\x05\x06"))?;
        let count = usize::from(u16le(data, end + 10)?);
        let mut at = u32le(data, end + 16)? as usize;
        let mut parts = HashMap::new();
        for _ in 0..count {
            if u32le(data, at)? != 0x0201_4b50 {
                return None;
            }
            let name = usize::from(u16le(data, at + 28)?);
            let extra = usize::from(u16le(data, at + 30)?);
            let comment = usize::from(u16le(data, at + 32)?);
            let text = data.get(at + 46..at + 46 + name)?;
            parts.insert(
                String::from_utf8_lossy(text)
                    .trim_start_matches('/')
                    .replace('\\', "/"),
                Entry {
                    encrypted: u16le(data, at + 8)? & 1 != 0,
                    method: u16le(data, at + 10)?,
                    packed: u32le(data, at + 20)? as usize,
                    size: u32le(data, at + 24)? as usize,
                    at: u32le(data, at + 42)? as usize,
                },
            );
            at += 46 + name + extra + comment;
        }
        Some(Zip {
            data,
            parts,
            read: std::cell::Cell::new(0),
        })
    }

    pub fn has(&self, name: &str) -> bool {
        self.parts.contains_key(name)
    }

    pub fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(e) = self.parts.get(name) else {
            return Ok(None);
        };
        let bad = || format!("the document's part {name} is damaged");
        if e.encrypted {
            return Err("the document is protected with a password".into());
        }
        let total = self.read.get().saturating_add(e.size);
        if e.size > MAX_PART || total > MAX_TOTAL {
            return Err("the document unpacks to too much data".into());
        }
        self.read.set(total);
        let d = self.data;
        if u32le(d, e.at) != Some(0x0403_4b50) {
            return Err(bad());
        }
        let skip = u16le(d, e.at + 26)
            .zip(u16le(d, e.at + 28))
            .map(|(a, b)| 30 + usize::from(a) + usize::from(b))
            .ok_or_else(bad)?;
        let from = e.at + skip;
        let raw = d.get(from..from + e.packed).ok_or_else(bad)?;
        let out = match e.method {
            0 => raw.to_vec(),
            8 => atelier_filters::inflate_limited(raw, e.size).map_err(|_| bad())?,
            _ => return Err(bad()),
        };
        if out.len() == e.size {
            Ok(Some(out))
        } else {
            Err(bad())
        }
    }

    pub fn xml(&self, name: &str) -> Result<Option<crate::xml::Node>, String> {
        self.get(name)?.map(|b| crate::xml::parse(&b)).transpose()
    }
}
