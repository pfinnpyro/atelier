//! Finalizes generated PDFs and shares watermark placement with editing.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use atelier_convert::{FormControl, Pdf, Watermark, compose_pdf, watermark_tile};
use atelier_form::{NewField, NewFieldKind, Session, Value, WatermarkPlacement, place_watermark};
use atelier_syntax::{Access, Document, Permissions, Rect, Update};
use serde::Deserialize;

use super::{AtelierStatus, Outcome, engine_error, invalid};

pub(crate) fn compose(input: &[u8]) -> Outcome<Pdf> {
    let composition = serde_json::from_slice(input)
        .map_err(|error| (AtelierStatus::ConversionFailed, error.to_string()))?;
    let composed =
        compose_pdf(composition).map_err(|error| (AtelierStatus::LayoutFailed, error))?;
    let mut pdf = composed.pdf;
    let mut groups: Vec<(&Watermark, Vec<usize>)> = Vec::new();
    let mut lookup = HashMap::new();
    for (page, section) in composed.page_sections.into_iter().enumerate() {
        if let Some(mark) = &composed.section_watermarks[section] {
            let index = *lookup.entry(Rc::as_ptr(mark)).or_insert_with(|| {
                let index = groups.len();
                groups.push((mark, Vec::new()));
                index
            });
            groups[index].1.push(page);
        }
    }
    if !groups.is_empty() {
        let doc = Document::open(pdf.bytes).map_err(engine_error)?;
        let mut update = doc.update();
        for (mark, pages) in groups {
            let messages = apply(&mut update, mark, &pages)?;
            for message in messages {
                if !pdf.warnings.contains(&message) {
                    pdf.warnings.push(message);
                }
            }
        }
        pdf.bytes = update.to_bytes().map_err(engine_error)?;
    }
    if !composed.fields.is_empty() {
        let doc = Arc::new(Document::open(pdf.bytes).map_err(engine_error)?);
        let mut session = Session::new(doc);
        for field in composed.fields {
            let [x0, y0, x1, y1] = field.rect;
            let rect = Rect { x0, y0, x1, y1 };
            match field.control {
                FormControl::Signature => {
                    session
                        .add_field(
                            field.page,
                            NewField::new(field.name, NewFieldKind::Signature, rect),
                        )
                        .map_err(engine_error)?;
                }
                FormControl::Checkbox { checked, tooltip } => {
                    let mut widget = NewField::new(field.name, NewFieldKind::Checkbox, rect);
                    widget.tooltip = tooltip.map(|text| text.to_string());
                    let index = session
                        .add_field_with_border(field.page, widget, Some(0.75))
                        .map_err(engine_error)?;
                    let state = if checked { "Yes" } else { "Off" };
                    session.set(index, Value::State(state.into()));
                }
            }
        }
        let built = session.build().map_err(engine_error)?;
        pdf.bytes = built.doc.data().to_vec();
        pdf.warnings.extend(
            built
                .warnings
                .into_iter()
                .map(|message| message.to_string()),
        );
    }
    // Check the final bytes after every post-processing step, without
    // allowing cross-reference repair to hide a writer failure.
    let verification_error = |message: String| {
        (
            AtelierStatus::Internal,
            format!("generated PDF validation failed: {message}"),
        )
    };
    let verified = Document::open_unencrypted_only(pdf.bytes.as_slice())
        .map_err(|error| verification_error(error.to_string()))?;
    let pages = verified
        .pages()
        .map_err(|error| verification_error(error.to_string()))?;
    if verified.version().is_empty() || pages.len() != pdf.pages {
        return Err(verification_error(
            "invalid header or unexpected page count".into(),
        ));
    }
    Ok(pdf)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WatermarkRequest {
    watermark: Watermark,
    page_indices: Option<Vec<usize>>,
}

pub(crate) fn watermark(doc: &Document, input: &[u8]) -> Outcome<Arc<Document>> {
    let request: WatermarkRequest = serde_json::from_slice(input)
        .map_err(|error| (AtelierStatus::InvalidArgument, error.to_string()))?;
    if doc.access() == Some(Access::User)
        && doc
            .permissions()
            .is_some_and(|flags| flags & Permissions::MODIFY == 0)
    {
        return Err((
            AtelierStatus::Unsupported,
            "the opening password does not permit page content edits".into(),
        ));
    }
    let count = doc.pages().map_err(engine_error)?.len();
    let mut pages = request.page_indices.unwrap_or_else(|| (0..count).collect());
    if pages.is_empty() {
        return invalid("select at least one watermark page");
    }
    let mut seen = HashSet::new();
    pages.retain(|&page| seen.insert(page));
    if pages.iter().any(|&page| page >= count) {
        return Err((
            AtelierStatus::PageOutOfRange,
            "watermark page is out of range".into(),
        ));
    }
    let mut update = doc.update();
    apply(&mut update, &request.watermark, &pages)?;
    let bytes = update.to_bytes().map_err(engine_error)?;
    Ok(Arc::new(doc.reopen(bytes).map_err(engine_error)?))
}

fn apply(update: &mut Update<'_>, mark: &Watermark, pages: &[usize]) -> Outcome<Vec<String>> {
    let pdf = watermark_tile(mark).map_err(|error| (AtelierStatus::ConversionFailed, error))?;
    let document = Document::open(pdf.bytes).map_err(engine_error)?;
    let b = &mark.bounds;
    let placement = WatermarkPlacement {
        bounds: [b.x, b.y, b.width, b.height],
        opacity: mark.opacity,
        rotation: mark.rotation,
        foreground: mark.foreground,
    };
    place_watermark(update, &document, pages, &placement).map_err(engine_error)?;
    Ok(pdf.warnings)
}
