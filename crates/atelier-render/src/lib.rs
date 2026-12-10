//! Renders PDF pages to pixmaps with Atelier's own rasterizer.
//!
//! Covers paths, strokes, clipping, device and CIE colour, Form XObjects,
//! images, text with embedded or substituted fonts, shadings, patterns and
//! common transparency features. Unsupported or malformed content is
//! reported through render warnings where possible.

mod cache;
mod colorspace;
mod font;
mod function;
mod image;
mod interp;
mod lines;
mod page_edit;
mod pattern;
mod png;
mod probe;
mod redact;
mod shading;
mod text;

pub use cache::{set_image_cache_budget, trim_cache};
pub use colorspace::ColorSpace;
pub use font::TextFont;
pub use interp::{
    RenderOptions, Rendered, extract_graphics, extract_text, image_at, inspect_page_content,
    page_transform, probe_color, render_page, render_region,
};
pub use lines::{PageGraphics, PageLine};
pub use page_edit::{PageContentEdit, PageEdit, PageItem, PageItemEdit};
pub use probe::{Paint, PaintKind, Probed, SpotColor, spot_colors};
pub use redact::{RedactedPage, redact_page_content};
pub use text::{PageText, TextGlyph, wrap_measured, wrap_measured_ranges};
