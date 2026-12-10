//! Browser bindings for the Atelier PDF renderer.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use atelier_render::{RenderOptions, page_transform, render_page};
use atelier_syntax::Document;
use wasm_bindgen::prelude::*;

// Rendering and encoding can each keep several buffers alive. Bound the
// working set per browser render, independently of the native host limit.
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

#[wasm_bindgen]
pub struct AtelierPdf {
    document: Document,
    page_count: usize,
}

#[wasm_bindgen]
impl AtelierPdf {
    /// Opens PDF bytes. The viewer owns a copy.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<AtelierPdf, JsError> {
        let document = Document::open(bytes).map_err(js_error)?;
        let page_count = document.pages().map_err(js_error)?.len();
        Ok(Self {
            document,
            page_count,
        })
    }

    #[wasm_bindgen(getter, js_name = pageCount)]
    pub fn page_count(&self) -> usize {
        self.page_count
    }

    /// Renders a zero-based page into browser-ready PNG bytes.
    #[wasm_bindgen(js_name = renderPagePng)]
    pub fn render_page_png(&self, index: usize, dpi: f64) -> Result<Vec<u8>, JsError> {
        let scale = dpi / 72.0;
        if !scale.is_finite() || scale <= 0.0 || scale > 64.0 {
            return Err(JsError::new("DPI must be above 0 and at most 4608"));
        }
        let page = self
            .document
            .pages()
            .map_err(js_error)?
            .get(index)
            .ok_or_else(|| JsError::new("page index is out of range"))?;
        let (_, width, height) = page_transform(page, scale);
        if (width as u64) * (height as u64) > MAX_PIXELS {
            return Err(JsError::new("preview is too large; use a lower DPI"));
        }
        let options = RenderOptions {
            scale,
            ..RenderOptions::default()
        };
        let rendered = render_page(&self.document, page, &options).map_err(js_error)?;
        Ok(rendered.to_png_with_dpi(scale * 72.0))
    }
}

fn js_error(error: atelier_syntax::Error) -> JsError {
    JsError::new(&error.to_string())
}
