use crate::model::{
    Banner, Block, Cell, Char, Doc, Image, Inline, Para, Place, Row, Section, Table,
};
use crate::{Pdf, layout, model, pdf};
use std::rc::Rc;

/// Text and table content for a paginated report.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub title: String,
    pub header: String,
    #[serde(default)]
    pub footer: String,
    pub font: String,
    pub font_size: f64,
    pub paragraphs: Vec<String>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    #[serde(default)]
    pub sections: Vec<ReportSection>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportSection {
    pub paragraphs: Vec<String>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

pub fn report_pdf(report: Report) -> Result<Pdf, String> {
    if !(6.0..=36.0).contains(&report.font_size) || report.sections.len() > 500 {
        return Err("invalid report font size or section count".into());
    }
    let style = Rc::new(Char {
        font: report.font,
        size: report.font_size,
        ..Default::default()
    });
    let paragraph = |text: String, style: &Rc<Char>, after| {
        Block::Para(Para {
            mark: style.clone(),
            after,
            runs: vec![Inline::Text(text, style.clone())],
            ..Default::default()
        })
    };
    let bold = Rc::new(Char {
        bold: true,
        ..(*style).clone()
    });
    let mut section = Section::default();
    if !report.header.is_empty() {
        section.headers[0] = Some(Banner {
            blocks: vec![paragraph(report.header, &bold, 0.0)],
        });
    }
    if !report.footer.is_empty() {
        section.footers[0] = Some(Banner {
            blocks: vec![paragraph(report.footer, &style, 0.0)],
        });
    }
    let initial = ReportSection {
        paragraphs: report.paragraphs,
        columns: report.columns,
        rows: report.rows,
    };
    let sections = std::iter::once(initial)
        .chain(report.sections)
        .map(|body| {
            if body.columns.len() > 20
                || body.rows.len() > 10_000
                || body
                    .rows
                    .iter()
                    .any(|row| row.len() != body.columns.len() || row.is_empty())
            {
                return Err("invalid report table dimensions".to_string());
            }
            let mut section = section.clone();
            section.blocks.extend(
                body.paragraphs
                    .into_iter()
                    .map(|text| paragraph(text, &style, 7.0)),
            );
            if !body.columns.is_empty() {
                let grid = vec![468.0 / body.columns.len() as f64; body.columns.len()];
                let row = |cells: Vec<String>, header: bool| Row {
                    cells: cells
                        .into_iter()
                        .map(|text| Cell {
                            blocks: vec![paragraph(text, if header { &bold } else { &style }, 0.0)],
                            span: 1,
                            pad: [4.0; 4],
                            shade: header.then_some([230, 236, 242]),
                            ..Default::default()
                        })
                        .collect(),
                    header,
                    ..Default::default()
                };
                let rows = std::iter::once(row(body.columns, true))
                    .chain(body.rows.into_iter().map(|cells| row(cells, false)))
                    .collect();
                section.blocks.push(Block::Table(Table {
                    grid,
                    rows,
                    ..Default::default()
                }));
            }
            Ok(section)
        })
        .collect::<Result<Vec<_>, String>>()?;
    write(Doc {
        title: report.title,
        sections,
        ..Default::default()
    })
}

/// Places a PNG across a page of the specified dimensions in points.
pub fn png_pdf(data: &[u8], width: f64, height: f64) -> Result<Pdf, String> {
    png_pdf_on_page(data, width, height, [0.0, 0.0, width, height])
}

/// Places a transparent PNG in a rectangle measured in points from the page's top left.
pub fn png_pdf_on_page(
    data: &[u8],
    width: f64,
    height: f64,
    area: [f64; 4],
) -> Result<Pdf, String> {
    png_pdf_with_title(data, width, height, area, "")
}

/// Places a PNG on a page and sets its document title.
pub fn png_pdf_with_title(
    data: &[u8],
    width: f64,
    height: f64,
    area: [f64; 4],
    title: &str,
) -> Result<Pdf, String> {
    if title.len() > 4096 {
        return Err("PNG document title is too long".into());
    }
    if !data.starts_with(b"\x89PNG\r\n\x1a\n")
        || ![width, height]
            .into_iter()
            .all(|n| (10.0..=1584.0).contains(&n))
    {
        return Err("expected a PNG and page dimensions between 10 and 1584 points".into());
    }
    let [x, y, image_width, image_height] = area;
    if !area.into_iter().all(f64::is_finite)
        || x < 0.0
        || y < 0.0
        || image_width <= 0.0
        || image_height <= 0.0
        || x + image_width > width
        || y + image_height > height
    {
        return Err("PNG placement must lie within the page".into());
    }
    let image = Image {
        data: Rc::from(data),
        width: image_width,
        height: image_height,
        place: Some(Place {
            x,
            y,
            from_page_x: true,
            from_page_y: true,
        }),
    };
    let section = Section {
        width,
        height,
        margin: [0.0; 4],
        blocks: vec![Block::Para(Para {
            runs: vec![Inline::Image(image)],
            ..Default::default()
        })],
        ..Default::default()
    };
    let pdf = write(Doc {
        title: title.to_owned(),
        sections: vec![section],
        ..Default::default()
    })?;
    if !pdf.warnings.is_empty() {
        return Err(pdf.warnings.join("; "));
    }
    Ok(pdf)
}

fn write(mut doc: Doc) -> Result<Pdf, String> {
    model::sanitize(&mut doc);
    let out = layout::lay_out(&doc)?;
    Ok(Pdf {
        bytes: pdf::write(&out, &doc.title),
        pages: out.pages.len(),
        warnings: out.warnings,
    })
}

/// Measures a line using the same font resolution and glyph advances as reports.
pub fn measure_text(text: &str, family: &str, size: f64) -> Result<(f64, Vec<String>), String> {
    measure_text_styled(text, family, size, false, false)
}

/// Measures a line in the regular, bold, italic or bold-italic face, as layout resolves it.
pub fn measure_text_styled(
    text: &str,
    family: &str,
    size: f64,
    bold: bool,
    italic: bool,
) -> Result<(f64, Vec<String>), String> {
    if !(6.0..=48.0).contains(&size) || text.chars().any(char::is_control) {
        return Err("measure a single line using a font size between 6 and 48 points".into());
    }
    let mut fonts = crate::fonts::Fonts::default();
    let mut width = 0.0;
    for ch in text.chars() {
        let (face, glyph) = fonts.glyph(family, bold, italic, ch)?;
        width += fonts.faces[face].advance(glyph) * size;
    }
    Ok((width, fonts.take_warnings()))
}
