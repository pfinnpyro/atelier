//! Editing page-content objects without flattening or repaginating the PDF.

use std::{fmt::Write, ops::Range, sync::Arc};

use atelier_raster::{Point, Transform};
use atelier_syntax::{Dict, Document, Error, Name, Object, Page, PdfString, Rect, Result};

use crate::{TextGlyph, font::PdfFont};

pub struct PageEdit {
    content: Vec<u8>,
    pub items: Vec<PageItem>,
}

pub struct PageItem {
    pub bounds: Rect,
    pub text: Option<String>,
    span: Range<usize>,
    anchor: Point,
    ctm: Transform,
    run: Option<TextRun>,
}

pub(crate) struct TextRun {
    pub font: Arc<PdfFont>,
    pub font_name: Name,
    pub advance: f64,
    pub text_to_page: Transform,
    pub rise: f64,
    pub size: f64,
    pub scale: f64,
    pub char_spacing: f64,
    pub word_spacing: f64,
    pub prefix: String,
    pub original: String,
}

/// Placement in PDF page coordinates (points, with positive y upwards).
pub struct PageItemEdit<'a> {
    pub text: Option<&'a str>,
    pub offset: Point,
    pub scale: f64,
}

/// Bytes to install as this page's /Contents and the optional fallback font
/// that must be added to this page's resources.
#[derive(Debug)]
pub struct PageContentEdit {
    pub content: Vec<u8>,
    pub fallback_font: Option<Name>,
}

impl PageContentEdit {
    pub fn fallback_dictionary() -> Dict {
        let mut font = Dict::new();
        for (key, name) in [
            ("Type", "Font"),
            ("Subtype", "Type1"),
            ("BaseFont", "Helvetica"),
            ("Encoding", "WinAnsiEncoding"),
        ] {
            font.insert(key, Object::Name(Name::from(name)));
        }
        font
    }
}

fn bounds(points: impl IntoIterator<Item = Point>) -> Option<Rect> {
    let mut r = Rect {
        x0: f64::INFINITY,
        x1: f64::NEG_INFINITY,
        y0: f64::INFINITY,
        y1: f64::NEG_INFINITY,
    };
    for p in points {
        if !p.x.is_finite() || !p.y.is_finite() {
            return None;
        }
        r.x0 = r.x0.min(p.x);
        r.x1 = r.x1.max(p.x);
        r.y0 = r.y0.min(p.y);
        r.y1 = r.y1.max(p.y);
    }
    (r.width() > 0.0 && r.height() > 0.0).then_some(r)
}

impl PageItem {
    pub(crate) fn text(
        span: Range<usize>,
        ctm: Transform,
        glyphs: &[TextGlyph],
        run: TextRun,
    ) -> Option<Self> {
        let bounds = bounds(glyphs.iter().flat_map(|g| g.quad))?;
        // Without a usable character mapping the run can still be moved.
        let text = glyphs.iter().all(|g| !g.text.is_empty()).then(|| {
            crate::PageText {
                glyphs: glyphs.to_vec(),
            }
            .plain_text()
        });
        Some(Self {
            bounds,
            text,
            anchor: glyphs.first()?.baseline.0,
            span,
            ctm,
            run: Some(run),
        })
    }

    pub(crate) fn image(span: Range<usize>, ctm: Transform) -> Option<Self> {
        let bounds = bounds(
            [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(x, y)| ctm.apply(Point::new(x, y))),
        )?;
        Some(Self {
            bounds,
            text: None,
            anchor: ctm.apply(Point::new(0., 0.)),
            span,
            ctm,
            run: None,
        })
    }

    pub(crate) fn placed(
        span: Range<usize>,
        ctm: Transform,
        min: Point,
        max: Point,
        anchor: Point,
    ) -> Option<Self> {
        let bounds = bounds([min, max])?;
        Some(Self {
            bounds,
            text: None,
            anchor,
            span,
            ctm,
            run: None,
        })
    }

    pub fn is_text(&self) -> bool {
        self.run.is_some()
    }
}

impl PageEdit {
    pub(crate) fn new(content: Vec<u8>, items: Vec<PageItem>) -> Self {
        Self { content, items }
    }

    pub fn rewrite(
        &self,
        doc: &Document,
        page: &Page,
        item: usize,
        edit: PageItemEdit<'_>,
    ) -> Result<Option<PageContentEdit>> {
        let item = self
            .items
            .get(item)
            .ok_or_else(|| Error::Structure("The page item is no longer available".into()))?;
        let edit = PageItemEdit {
            text: edit.text.filter(|text| Some(*text) != item.text.as_deref()),
            ..edit
        };
        if edit.text.is_some() && item.text.is_none() {
            return Err(Error::Unsupported(
                "This page item has no editable character mapping".into(),
            ));
        }
        if edit.text.is_none() && edit.offset == Point::new(0., 0.) && edit.scale == 1.0 {
            return Ok(None);
        }
        if !edit.scale.is_finite()
            || !(0.1..=10.0).contains(&edit.scale)
            || !edit.offset.x.is_finite()
            || !edit.offset.y.is_finite()
        {
            return Err(Error::Structure("Invalid page placement".into()));
        }
        let mut content = self.content[..item.span.start].to_vec();
        let (replacement, fallback_font) = if let Some(run) = &item.run {
            Self::rewrite_text(doc, page, item, run, edit)?
        } else {
            let ctm_inverse = item
                .ctm
                .invert()
                .ok_or_else(|| Error::Structure("The page item has a singular transform".into()))?;
            let placement = Transform::translate(-item.anchor.x, -item.anchor.y)
                .then(&Transform::scale(edit.scale, edit.scale))
                .then(&Transform::translate(
                    item.anchor.x + edit.offset.x,
                    item.anchor.y + edit.offset.y,
                ));
            let matrix = item.ctm.then(&placement).then(&ctm_inverse);
            if !matrix.is_finite() {
                return Err(Error::Structure("Invalid page placement".into()));
            }
            let mut prefix = String::from("\nq\n");
            for n in matrix.to_array() {
                write!(prefix, "{} ", Object::Real(n)).unwrap();
            }
            prefix.push_str("cm\n");
            content.extend_from_slice(prefix.as_bytes());
            // Keep encoded images and path operands byte-for-byte.
            content.extend_from_slice(&self.content[item.span.clone()]);
            ("\nQ\n".into(), None)
        };
        content.extend_from_slice(replacement.as_bytes());
        content.extend_from_slice(&self.content[item.span.end..]);
        Ok(Some(PageContentEdit {
            content,
            fallback_font,
        }))
    }

    fn rewrite_text(
        doc: &Document,
        page: &Page,
        item: &PageItem,
        run: &TextRun,
        edit: PageItemEdit<'_>,
    ) -> Result<(String, Option<Name>)> {
        let factor = edit.scale;
        let inverse = run
            .text_to_page
            .invert()
            .ok_or_else(|| Error::Structure("This text run has a singular transform".into()))?;
        let first = inverse.apply(item.anchor).x;
        let offset = inverse.apply_vector(edit.offset);
        let unit = run.size * run.scale;
        if !unit.is_finite() || unit.abs() < 1e-8 {
            return Err(Error::Unsupported(
                "This text run has no usable scale".into(),
            ));
        }
        let mut fallback_font = None;
        let mut font_name = run.font_name.clone();
        let (show, shift, advance) = if let Some(text) = edit.text {
            if text.chars().any(char::is_control) || text.len() > 8192 {
                return Err(Error::Unsupported(
                    "Enter a single text run without line breaks (up to 8192 bytes)".into(),
                ));
            }
            let (bytes, substitute);
            let font = if let Some(encoded) = run.font.encode(text) {
                bytes = encoded;
                &*run.font
            } else {
                let dict = PageContentEdit::fallback_dictionary();
                substitute = PdfFont::load(doc, &dict, &mut |_| {});
                bytes = substitute.encode(text).ok_or_else(|| Error::Unsupported(
                    "Some characters are unavailable in the original font and the Helvetica fallback".into()
                ))?;
                font_name = fallback_name(doc, page, &dict)?;
                fallback_font = Some(font_name.clone());
                &substitute
            };
            let advance = font
                .decode(&bytes)
                .iter()
                .map(|g| {
                    g.width * unit
                        + (run.char_spacing + if g.is_space { run.word_spacing } else { 0. })
                            * run.scale
                })
                .sum::<f64>();
            (
                format!("{} Tj", Object::String(PdfString::literal(bytes))),
                offset.x + first,
                advance,
            )
        } else {
            (
                run.original.clone(),
                offset.x + first * (1.0 - factor),
                run.advance,
            )
        };
        // Advance before drawing using the original text state, then restore
        // that state and consume exactly the advance of the original operator.
        let before = -shift / unit * 1000.0;
        let after = (shift + advance * factor - run.advance) / unit * 1000.0;
        let rise = run.rise + offset.y;
        let size = run.size * factor;
        let char_spacing = run.char_spacing * factor;
        let word_spacing = run.word_spacing * factor;
        if [before, after, rise, size, char_spacing, word_spacing]
            .iter()
            .any(|n| !n.is_finite())
        {
            return Err(Error::Structure("Invalid text placement".into()));
        }
        let mut replacement = format!("\n{}", run.prefix);
        if before.abs() > 1e-8 {
            writeln!(replacement, "[{}] TJ", Object::Real(before)).unwrap();
        }
        if factor != 1.0 || fallback_font.is_some() {
            writeln!(replacement, "{} {} Tf", font_name, Object::Real(size)).unwrap();
        }
        if factor != 1.0 {
            writeln!(
                replacement,
                "{} Tc {} Tw",
                Object::Real(char_spacing),
                Object::Real(word_spacing)
            )
            .unwrap();
        }
        if offset.y != 0.0 {
            writeln!(replacement, "{} Ts", Object::Real(rise)).unwrap();
        }
        writeln!(replacement, "{show}").unwrap();
        if offset.y != 0.0 {
            writeln!(replacement, "{} Ts", Object::Real(run.rise)).unwrap();
        }
        if factor != 1.0 {
            writeln!(
                replacement,
                "{} Tc {} Tw",
                Object::Real(run.char_spacing),
                Object::Real(run.word_spacing)
            )
            .unwrap();
        }
        if factor != 1.0 || fallback_font.is_some() {
            writeln!(
                replacement,
                "{} {} Tf",
                run.font_name,
                Object::Real(run.size)
            )
            .unwrap();
        }
        if after.abs() > 1e-8 {
            writeln!(replacement, "[{}] TJ", Object::Real(after)).unwrap();
        }
        Ok((replacement, fallback_font))
    }
}

fn fallback_name(doc: &Document, page: &Page, fallback: &Dict) -> Result<Name> {
    let fonts = match doc.get_key(&page.resources, b"Font")? {
        Object::Null => Dict::new(),
        Object::Dict(fonts) => fonts,
        _ => return Err(Error::Structure("Invalid page font resources".into())),
    };
    for i in 0..=fonts.iter().count() {
        let key = Name::new(format!("AtelierEditFont{i}").into_bytes());
        match fonts.get(key.as_bytes()) {
            None => return Ok(key),
            Some(entry) if doc.resolve_dict(entry).is_ok_and(|font| &font == fallback) => {
                return Ok(key);
            }
            _ => {}
        }
    }
    unreachable!("there are more candidate names than existing fonts")
}
