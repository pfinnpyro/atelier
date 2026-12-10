//! Positioned drawing using the PDF writer's embedded fonts and image resources.

use std::collections::HashMap;

use crate::fonts::Fonts;
use crate::layout::{Graphic, Op, Output, Page, Vector, VectorOp};
use crate::metafile::Seg;
use crate::model::Rgb;

type Area = [f64; 4];
type Point = [f64; 2];

/// One page of caller-positioned operations in top-left points.
#[derive(serde::Deserialize)]
pub struct Drawing {
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub title: String,
    pub commands: Vec<Command>,
}

/// Applies a batch of drawings, one per zero-based page.
#[derive(serde::Deserialize)]
pub struct ReviewPage {
    pub page: usize,
    pub drawing: Drawing,
}

pub fn review_drawings(
    pages: Vec<ReviewPage>,
) -> Result<Vec<(usize, atelier_syntax::Document)>, String> {
    if pages.len() > 100 {
        return Err("review has too many drawn pages".into());
    }
    let mut seen = std::collections::HashSet::new();
    pages
        .into_iter()
        .map(|page| {
            if !seen.insert(page.page) {
                return Err("combine a page's drawing commands into one drawing".into());
            }
            let doc = atelier_syntax::Document::open(drawing_pdf(page.drawing)?)
                .map_err(|e| e.to_string())?;
            Ok((page.page, doc))
        })
        .collect()
}

#[derive(serde::Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    TextBox {
        bounds: Area,
        text: String,
        font: String,
        font_size: f64,
        bold: bool,
        color: u32,
        fill: Option<u32>,
        border: Option<u32>,
        border_width: f64,
        padding: f64,
    },
    Path {
        points: Vec<Point>,
        closed: bool,
        fill: Option<u32>,
        stroke: Option<u32>,
        stroke_width: f64,
        clip: Option<Area>,
    },
    Png {
        bounds: Area,
        bytes: Vec<u8>,
    },
}

fn rgb(code: u32) -> Result<Rgb, String> {
    if code > 0xffffff {
        return Err("drawing colors must be 24-bit RGB".into());
    }
    Ok([16, 8, 0].map(|shift| (code >> shift) as u8))
}

fn area(bounds: Area, size: Point) -> Result<Area, String> {
    let [x, y, w, h] = bounds;
    if bounds.into_iter().all(f64::is_finite)
        && x >= 0.0
        && y >= 0.0
        && w > 0.0
        && h > 0.0
        && x + w <= size[0] + 0.001
        && y + h <= size[1] + 0.001
    {
        Ok(bounds)
    } else {
        Err("drawing rectangle lies outside the page".into())
    }
}

fn stroke(color: Option<u32>, width: f64) -> Result<Option<(Rgb, f64)>, String> {
    if color.is_some() && !(0.1..=100.0).contains(&width) {
        return Err("drawing stroke width is out of range".into());
    }
    color.map(|color| Ok((rgb(color)?, width))).transpose()
}

/// Builds one positioned page. Text that cannot fit is reported as an error.
pub fn drawing_pdf(drawing: Drawing) -> Result<Vec<u8>, String> {
    let size = [drawing.width, drawing.height];
    if !size.into_iter().all(|n| (1.0..=14400.0).contains(&n)) || drawing.commands.len() > 1000 {
        return Err("drawing page dimensions or command count exceed limits".into());
    }
    let mut fonts = Fonts::default();
    let mut images = Vec::new();
    let mut ops = Vec::new();
    let mut pixels = 0usize;
    for command in drawing.commands {
        match command {
            Command::TextBox {
                bounds,
                text,
                font,
                font_size,
                bold,
                color,
                fill,
                border,
                border_width,
                padding,
            } => {
                let [x, y, w, h] = area(bounds, size)?;
                if !(4.0..=144.0).contains(&font_size)
                    || !(0.0..=72.0).contains(&padding)
                    || w <= 2.0 * padding
                    || h <= 2.0 * padding
                    || text.len() > 4096
                    || font.len() > 256
                {
                    return Err("invalid text box size, padding, font or text length".into());
                }
                let color = rgb(color)?;
                let mut glyphs = HashMap::new();
                let mut ascent: f64 = 0.0;
                let mut descent: f64 = 0.0;
                for ch in text.chars().filter(|ch| *ch != '\n' && *ch != '\r') {
                    if ch.is_control() {
                        return Err("drawing text contains a control character".into());
                    }
                    let (face, glyph) = fonts.glyph(&font, bold, false, ch)?;
                    if glyph == 0 {
                        return Err("drawing font has a missing glyph".into());
                    }
                    let f = &fonts.faces[face];
                    ascent = ascent.max(f.ascent * font_size);
                    descent = descent.max(f.descent * font_size);
                    glyphs.insert(ch, (face, glyph, f.advance(glyph) * font_size));
                }
                let advance = |line: &str| line.chars().map(|ch| glyphs[&ch].2).sum::<f64>();
                let lines = atelier_render::wrap_measured(&text, w - padding * 2.0, advance);
                let leading = (font_size * 1.2).max(ascent + descent);
                let text_height =
                    (lines.len().saturating_sub(1) as f64) * leading + ascent + descent;
                if !text.is_empty()
                    && (text_height > h - padding * 2.0 + 0.001
                        || lines
                            .iter()
                            .any(|line| advance(line) > w - padding * 2.0 + 0.001))
                {
                    return Err("drawing text does not fit its box".into());
                }
                ops.push(VectorOp::ClipRect(bounds));
                if fill.is_some() || border.is_some() {
                    let segs = vec![
                        Seg::Move((x, y)),
                        Seg::Line((x + w, y)),
                        Seg::Line((x + w, y + h)),
                        Seg::Line((x, y + h)),
                        Seg::Close,
                    ];
                    ops.push(VectorOp::Path {
                        segs,
                        fill: fill.map(rgb).transpose()?,
                        stroke: stroke(border, border_width)?,
                        even_odd: false,
                    });
                }
                for (i, line) in lines.iter().enumerate() {
                    let mut cursor = x + padding;
                    let baseline = y + padding + ascent + i as f64 * leading;
                    let mut chars = line.chars().peekable();
                    while let Some(ch) = chars.next() {
                        let (face, glyph, width) = glyphs[&ch];
                        let start = cursor;
                        let mut run = vec![(glyph, width)];
                        cursor += width;
                        while chars.peek().is_some_and(|ch| glyphs[ch].0 == face) {
                            let (_, glyph, width) = glyphs[&chars.next().unwrap()];
                            run.push((glyph, width));
                            cursor += width;
                        }
                        ops.push(VectorOp::Text {
                            x: start,
                            y: baseline,
                            angle: 0.0,
                            face,
                            size: font_size,
                            color,
                            glyphs: run,
                        });
                    }
                }
                ops.push(VectorOp::Restore);
            }
            Command::Path {
                points,
                closed,
                fill,
                stroke: line,
                stroke_width,
                clip,
            } => {
                if !(2..=4096).contains(&points.len())
                    || (fill.is_none() && line.is_none())
                    || points
                        .iter()
                        .flatten()
                        .any(|n| !n.is_finite() || n.abs() > 100000.0)
                {
                    return Err("invalid drawing path".into());
                }
                let mut points = points.into_iter().map(|[x, y]| (x, y));
                let mut segs = vec![Seg::Move(points.next().unwrap())];
                segs.extend(points.map(Seg::Line));
                if closed {
                    segs.push(Seg::Close);
                }
                if let Some(clip) = clip {
                    ops.push(VectorOp::ClipRect(area(clip, size)?));
                }
                ops.push(VectorOp::Path {
                    segs,
                    fill: fill.map(rgb).transpose()?,
                    stroke: stroke(line, stroke_width)?,
                    even_odd: false,
                });
                if clip.is_some() {
                    ops.push(VectorOp::Restore);
                }
            }
            Command::Png { bounds, bytes } => {
                let [x, y, w, h] = area(bounds, size)?;
                if !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                    || crate::image::read_size(&bytes) > 32 << 20
                {
                    return Err("drawing PNG dimensions exceed limits".into());
                }
                let image = crate::image::read(&bytes).ok_or("invalid drawing PNG")?;
                pixels = pixels.saturating_add(image.width.saturating_mul(image.height));
                if pixels > 8_000_000 {
                    return Err("drawing PNG pixels exceed limits".into());
                }
                let id = images.len();
                images.push(Graphic::Raster(image));
                ops.push(VectorOp::Image { x, y, w, h, id });
            }
        }
    }
    let [width, height] = size;
    let id = images.len();
    images.push(Graphic::Vector(Vector { width, height, ops }));
    let page = Page {
        section: 0,
        width,
        height,
        ops: vec![Op::Image {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
            id,
            page: (false, false),
        }],
    };
    Ok(crate::pdf::write(
        &Output {
            pages: vec![page],
            fonts,
            images,
            warnings: Vec::new(),
        },
        &drawing.title,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_text_is_selectable() {
        let drawing = Drawing {
            width: 180.0,
            height: 150.0,
            title: "Review".into(),
            commands: vec![Command::TextBox {
                bounds: [10.0, 10.0, 80.0, 100.0],
                text: "Review text stays selectable.".into(),
                font: "Arial".into(),
                font_size: 12.0,
                bold: false,
                color: 0,
                fill: Some(0xffdf90),
                border: Some(0x800000),
                border_width: 1.0,
                padding: 4.0,
            }],
        };
        let doc = atelier_syntax::Document::open(drawing_pdf(drawing).unwrap()).unwrap();
        let text = atelier_render::extract_text(&doc, &doc.pages().unwrap()[0])
            .unwrap()
            .plain_text();
        assert!(text.lines().count() > 1, "{text:?}");
        assert_eq!(
            text.split_whitespace().collect::<Vec<_>>().join(" "),
            "Review text stays selectable."
        );
    }
}
