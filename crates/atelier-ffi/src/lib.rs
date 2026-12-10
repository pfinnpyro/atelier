//! A C interface to the Atelier engine, so other languages can use it.
//!
//! The .NET package in `dotnet/` calls these functions through P/Invoke, and
//! its C# declarations are generated from this file by `build.rs`.
//!
//! Rules every function follows:
//! - It returns an [`AtelierStatus`]. On anything but `Ok`, a message is kept
//!   for the calling thread and can be read with [`atelier_last_error`].
//! - Panics never cross the boundary; they come back as `Internal`.
//! - Pointers may be null; a null where a value is needed is `InvalidArgument`.
//! - Page numbers start at 0.
//! - A document handle can be used from several threads at once.

mod composition;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use atelier_raster::Color;
use atelier_render::{RenderOptions, page_transform, render_page};
use atelier_syntax::{Access, Dict, Document, Error, Name, ObjRef, Object, Page, Permissions};

/// Largest scale accepted: 64 device pixels per point is about 4600 dpi.
const MAX_SCALE: f64 = 64.0;
/// Largest bitmap one render may produce, in pixels (a 16384 x 16384 square).
const MAX_PIXELS: u64 = 1 << 28;

/// The result of every call.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtelierStatus {
    Ok = 0,
    /// A null pointer, a scale out of range or a bad pixel format.
    InvalidArgument = 1,
    /// The page number is past the last page.
    PageOutOfRange = 2,
    /// The file could not be read as a PDF, even after repair.
    InvalidPdf = 3,
    /// The file needs a password or the supplied password was rejected.
    Encrypted = 4,
    /// The file uses something this build does not handle yet.
    Unsupported = 5,
    /// The output buffer is smaller than `stride * height` or a row is too short.
    BufferTooSmall = 6,
    /// The bitmap would be larger than the engine allows.
    TooLarge = 7,
    /// The document converter or report layout refused its input.
    ConversionFailed = 8,
    /// The input format was recognized but the output could not be laid out.
    LayoutFailed = 9,
    /// A bug in the engine. The message says where.
    Internal = 99,
}

/// How rendered pixels are laid out in the caller's buffer. Every format is
/// 4 bytes per pixel, rows top down.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtelierPixelFormat {
    /// R, G, B, A with straight alpha. For PNG writers and most image libraries.
    Rgba8 = 0,
    /// R, G, B, A with premultiplied alpha. The engine's own format.
    Rgba8Premultiplied = 1,
    /// B, G, R, A with premultiplied alpha. WPF `Pbgra32`, GDI+
    /// `Format32bppPArgb`, Direct2D, WinUI and SkiaSharp `Bgra8888` premul.
    Bgra8Premultiplied = 2,
}

/// Facts about an open document.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AtelierDocumentInfo {
    pub page_count: u32,
    /// 1 when the file is encrypted.
    pub encrypted: u8,
    /// 1 when broken cross-reference data was rebuilt by scanning the file.
    pub repaired: u8,
    /// PDF version from the header, such as 17 for 1.7. 0 when there is none.
    pub version: u16,
}

/// An open PDF. Create with [`atelier_document_open`], release with
/// [`atelier_document_free`].
pub struct AtelierDocument {
    doc: Arc<Document>,
}

/// Native-owned PDF bytes. Release with `atelier_bytes_free`.
#[repr(C)]
pub struct AtelierBytes {
    pub data: *const u8,
    pub len: usize,
}

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn set_error(message: impl Into<String>) {
    LAST_ERROR.with(|e| *e.borrow_mut() = message.into());
}

/// Runs `f`, records any failure for [`atelier_last_error`] and turns panics
/// into [`AtelierStatus::Internal`].
fn guard(f: impl FnOnce() -> Result<(), (AtelierStatus, String)>) -> AtelierStatus {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => {
            set_error("");
            AtelierStatus::Ok
        }
        Ok(Err((status, message))) => {
            set_error(message);
            status
        }
        Err(panic) => {
            let detail = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            set_error(format!("internal error: {detail}"));
            AtelierStatus::Internal
        }
    }
}

type Outcome<T> = Result<T, (AtelierStatus, String)>;

fn invalid<T>(message: &str) -> Outcome<T> {
    Err((AtelierStatus::InvalidArgument, message.to_string()))
}

fn engine_error(e: Error) -> (AtelierStatus, String) {
    let status = match e {
        Error::Password => AtelierStatus::Encrypted,
        Error::Unsupported(_) => AtelierStatus::Unsupported,
        _ => AtelierStatus::InvalidPdf,
    };
    (status, e.to_string())
}

/// # Safety
/// `doc` is null or a live handle from [`atelier_document_open`].
unsafe fn document<'a>(doc: *const AtelierDocument) -> Outcome<&'a Arc<Document>> {
    // SAFETY: the caller promises `doc` is null or live; null is checked here.
    match unsafe { doc.as_ref() } {
        Some(d) => Ok(&d.doc),
        None => invalid("document handle is null"),
    }
}

fn page(doc: &Document, index: u32) -> Outcome<&Page> {
    let pages = doc.pages().map_err(engine_error)?;
    pages.get(index as usize).ok_or_else(|| {
        (
            AtelierStatus::PageOutOfRange,
            format!(
                "page {index} does not exist (the file has {} pages, numbered from 0)",
                pages.len()
            ),
        )
    })
}

fn check_scale(scale: f64) -> Outcome<()> {
    if scale.is_finite() && scale > 0.0 && scale <= MAX_SCALE {
        Ok(())
    } else {
        invalid("scale must be above 0 and at most 64 (1.0 is 72 dpi)")
    }
}

/// Bitmap size for `page` at `scale`, refusing sizes over [`MAX_PIXELS`].
fn pixel_size(page: &Page, scale: f64) -> Outcome<(usize, usize)> {
    check_scale(scale)?;
    let (_, w, h) = page_transform(page, scale);
    if (w as u64).saturating_mul(h as u64) > MAX_PIXELS {
        return Err((
            AtelierStatus::TooLarge,
            format!("a {w} x {h} bitmap is larger than the engine allows; use a smaller scale"),
        ));
    }
    Ok((w, h))
}

/// # Safety
/// `out` is null or valid for writing one `T`.
unsafe fn write<T>(out: *mut T, value: T) -> Outcome<()> {
    if out.is_null() {
        return invalid("output pointer is null");
    }
    // SAFETY: non-null, and the caller promises it is valid for a write.
    unsafe { out.write(value) };
    Ok(())
}

/// The engine version as a NUL-terminated UTF-8 string. The pointer is static
/// and must not be freed.
#[unsafe(no_mangle)]
pub extern "C" fn atelier_version() -> *const u8 {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr()
}

/// ABI major version. Existing C entry points retain their original layouts.
#[unsafe(no_mangle)]
pub extern "C" fn atelier_abi_version() -> u32 {
    1
}

/// Copies the calling thread's last error message into `buf` as UTF-8 with a
/// NUL at the end, cut to fit `len` bytes. Returns the message length in bytes
/// without the NUL, so a caller can pass a null `buf` first to ask the size.
/// The message is empty after a call that succeeded.
///
/// # Safety
/// `buf` is null or valid for writing `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_last_error(buf: *mut u8, len: usize) -> usize {
    LAST_ERROR.with(|e| {
        let e = e.borrow();
        let bytes = e.as_bytes();
        if !buf.is_null() && len > 0 {
            let n = bytes.len().min(len - 1);
            // SAFETY: the caller promises `len` writable bytes at `buf`, and
            // n + 1 <= len. The message is ours, so the ranges cannot overlap.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, n);
                buf.add(n).write(0);
            }
        }
        bytes.len()
    })
}

/// Opens a PDF from bytes in memory. The bytes are copied, so the caller may
/// free them as soon as this returns. On success `*out` holds a new handle;
/// on failure it is set to null.
///
/// # Safety
/// `data` is valid for reading `len` bytes, and `out` is null or valid for
/// writing one pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_open(
    data: *const u8,
    len: usize,
    out: *mut *mut AtelierDocument,
) -> AtelierStatus {
    // SAFETY: the same caller contract applies, and a null password has length zero.
    unsafe { atelier_document_open_with_password(data, len, std::ptr::null(), 0, out) }
}

/// Opens a PDF using password bytes. Use UTF-8 for AES-256 and Latin-1 for
/// older encryption. A null password is accepted when its length is zero.
///
/// # Safety
/// Each input is readable for its length. `out` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_open_with_password(
    data: *const u8,
    len: usize,
    password: *const u8,
    password_len: usize,
    out: *mut *mut AtelierDocument,
) -> AtelierStatus {
    guard(|| {
        if out.is_null() {
            return invalid("output pointer is null");
        }
        // SAFETY: `out` is non-null and the caller promises it is writable.
        unsafe { out.write(std::ptr::null_mut()) };
        if data.is_null() {
            return invalid("data is null");
        }
        // SAFETY: the caller promises `len` readable bytes at `data`.
        let bytes = unsafe { input(data, len) }?;
        // SAFETY: forwarded from the caller's contract.
        let password = unsafe { input(password, password_len) }?;
        let doc =
            Arc::new(Document::open_with_password(bytes.to_vec(), password).map_err(engine_error)?);
        let handle = Box::into_raw(Box::new(AtelierDocument { doc }));
        // SAFETY: as above.
        unsafe { out.write(handle) };
        Ok(())
    })
}

/// # Safety
/// `ptr` is null or readable for `len` bytes for the duration of the call.
unsafe fn input<'a>(ptr: *const u8, len: usize) -> Outcome<&'a [u8]> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return invalid("invalid input buffer");
    }
    // SAFETY: the caller supplies a readable allocation of the stated length.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// Releases a document. Null is ignored. The handle must not be used again.
///
/// # Safety
/// `doc` is null or a handle from [`atelier_document_open`] not freed yet,
/// and no other thread is using it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_free(doc: *mut AtelierDocument) {
    if !doc.is_null() {
        // SAFETY: the caller hands back ownership of a live handle.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(doc) })));
    }
}

/// Fills `*out` with the page count, version and flags.
///
/// # Safety
/// `doc` is null or a live handle; `out` is null or valid for one write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_info(
    doc: *const AtelierDocument,
    out: *mut AtelierDocumentInfo,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let d = unsafe { document(doc) }?;
        let pages = d.pages().map_err(engine_error)?;
        let version = d
            .version()
            .split_once('.')
            .and_then(|(a, b)| Some(a.parse::<u16>().ok()? * 10 + b.get(..1)?.parse::<u16>().ok()?))
            .unwrap_or(0);
        let info = AtelierDocumentInfo {
            page_count: u32::try_from(pages.len()).unwrap_or(u32::MAX),
            encrypted: d.is_encrypted().into(),
            repaired: d.was_repaired().into(),
            version,
        };
        // SAFETY: forwarded from this function's contract.
        unsafe { write(out, info) }
    })
}

/// Reports password access (0 for plain, 1 for user, 2 for owner) and PDF permission flags.
///
/// # Safety
/// `doc` is null or live. Outputs are null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_security(
    doc: *const AtelierDocument,
    access: *mut u8,
    permissions: *mut i32,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from the caller.
        let doc = unsafe { document(doc) }?;
        let value = match doc.access() {
            None => 0,
            Some(Access::User) => 1,
            Some(Access::Owner) => 2,
        };
        // SAFETY: forwarded from the caller.
        unsafe {
            write(access, value)?;
            write(permissions, doc.permissions().unwrap_or(-4))
        }
    })
}

/// # Safety
/// `out` is null or writable.
unsafe fn bytes_out(out: *mut AtelierBytes, bytes: Vec<u8>) -> Outcome<()> {
    if out.is_null() {
        return invalid("output pointer is null");
    }
    let len = bytes.len();
    let data = Box::into_raw(bytes.into_boxed_slice()).cast::<u8>();
    // SAFETY: the checked output is writable and owns this allocation on success.
    unsafe { write(out, AtelierBytes { data, len }) }
}

/// Frees native-owned bytes. A null data pointer is ignored.
///
/// # Safety
/// Non-null `data` and `len` must come from a successful result and be freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_bytes_free(data: *const u8, len: usize) {
    if !data.is_null() {
        // SAFETY: reconstructs the exact boxed slice produced by bytes_out.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data.cast_mut(), len)) });
    }
}

/// Exports original bytes (0), an unencrypted copy (1), or a fresh AES-256 copy (2).
///
/// # Safety
/// `doc` is null or live. Password buffers are readable for their lengths.
/// `out` is null or writable and receives owned bytes on success.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_document_export(
    doc: *const AtelierDocument,
    mode: i32,
    user: *const u8,
    user_len: usize,
    owner: *const u8,
    owner_len: usize,
    permissions: i32,
    out: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from the caller.
        let doc = unsafe { document(doc) }?;
        let bytes = match mode {
            0 => doc.data().to_vec(),
            1 => doc.update().to_unencrypted_bytes().map_err(engine_error)?,
            2 => {
                // SAFETY: forwarded from the caller.
                let user = utf8(unsafe { input(user, user_len) }?)?;
                // SAFETY: forwarded from the caller.
                let owner = utf8(unsafe { input(owner, owner_len) }?)?;
                doc.update()
                    .to_encrypted_bytes_with_permissions(
                        user,
                        owner,
                        Permissions::from_flags(permissions),
                    )
                    .map_err(engine_error)?
            }
            _ => return invalid("unknown PDF export mode"),
        };
        // SAFETY: forwarded from the caller.
        unsafe { bytes_out(out, bytes) }
    })
}

fn utf8(bytes: &[u8]) -> Outcome<&str> {
    std::str::from_utf8(bytes)
        .map_err(|_| (AtelierStatus::InvalidArgument, "expected UTF-8 text".into()))
}

/// Converts Word-family input (0), report JSON (1), a PNG page (2), or composition JSON (3).
/// On success, PDF and UTF-8 JSON warnings are separately owned buffers.
///
/// # Safety
/// Input is readable for its length. The three distinct outputs are null or writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_convert_pdf(
    mode: i32,
    data: *const u8,
    len: usize,
    width: f64,
    height: f64,
    pdf: *mut AtelierBytes,
    pages: *mut u32,
    warnings: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if pdf.is_null() || pages.is_null() || warnings.is_null() {
            return invalid("missing conversion output");
        }
        if len > 512 << 20 || (mode == 1 && len > 16 << 20) || (mode == 3 && len > 64 << 20) {
            return Err((
                AtelierStatus::TooLarge,
                "conversion input is too large".into(),
            ));
        }
        // SAFETY: the caller supplies a readable allocation of the stated length.
        let input = unsafe { input(data, len) }?;
        let conversion = |error| (AtelierStatus::ConversionFailed, error);
        let result = match mode {
            0 => atelier_convert::to_pdf_checked(input).map_err(|error| match error {
                atelier_convert::ConversionError::UnsupportedInput => (
                    AtelierStatus::Unsupported,
                    "not a recognized Word, RTF or OpenDocument input".into(),
                ),
                atelier_convert::ConversionError::UnreadableInput(error) => conversion(error),
                atelier_convert::ConversionError::Layout(error) => {
                    (AtelierStatus::LayoutFailed, error)
                }
            }),
            1 => serde_json::from_slice(input)
                .map_err(|e| e.to_string())
                .and_then(atelier_convert::report_pdf)
                .map_err(conversion),
            2 => atelier_convert::png_pdf(input, width, height).map_err(conversion),
            3 => composition::compose(input),
            _ => return invalid("unknown conversion mode"),
        }?;
        let messages = serde_json::to_vec(&result.warnings)
            .map_err(|e| (AtelierStatus::Internal, e.to_string()))?;
        // SAFETY: outputs are distinct and were checked above.
        unsafe {
            write(pages, result.pages as u32)?;
            bytes_out(pdf, result.bytes)?;
            bytes_out(warnings, messages)
        }
    })
}

/// Bounds in unrotated PDF user space, with a bottom-left origin.
#[repr(C)]
pub struct AtelierClip {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Converts a PNG at an explicit location on a page, in top-left points.
///
/// # Safety
/// Input is readable for its length; each output is null or writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_convert_positioned_png(
    data: *const u8,
    len: usize,
    width: f64,
    height: f64,
    placement: AtelierClip,
    out: *mut AtelierBytes,
) -> AtelierStatus {
    // SAFETY: forwarded from the caller. Null and zero indicate an empty title.
    unsafe {
        atelier_convert_titled_png(
            data,
            len,
            width,
            height,
            placement,
            std::ptr::null(),
            0,
            out,
        )
    }
}

/// Converts a positioned PNG and sets its PDF title.
///
/// # Safety
/// Inputs are readable for their lengths. Output is null or writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_convert_titled_png(
    data: *const u8,
    len: usize,
    width: f64,
    height: f64,
    placement: AtelierClip,
    title: *const u8,
    title_len: usize,
    out: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if len > 512 << 20 {
            return Err((AtelierStatus::TooLarge, "image input is too large".into()));
        }
        // SAFETY: forwarded from the caller.
        let bytes = unsafe { input(data, len) }?;
        let area = [placement.x, placement.y, placement.width, placement.height];
        // SAFETY: forwarded from the caller.
        let title = utf8(unsafe { input(title, title_len) }?)?;
        let pdf = atelier_convert::png_pdf_with_title(bytes, width, height, area, title)
            .map_err(|e| (AtelierStatus::ConversionFailed, e))?;
        // SAFETY: forwarded from the caller.
        unsafe { bytes_out(out, pdf.bytes) }
    })
}

/// Creates one positioned drawing page from UTF-8 JSON.
///
/// # Safety
/// Input is readable for its length. Output is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_draw_pdf(
    data: *const u8,
    len: usize,
    out: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if len > 4 << 20 {
            return invalid("drawing input exceeds 4 MiB");
        }
        // SAFETY: forwarded from the caller.
        let data = unsafe { input(data, len) }?;
        let drawing = serde_json::from_slice(data)
            .map_err(|e| (AtelierStatus::InvalidArgument, e.to_string()))?;
        let bytes =
            atelier_convert::drawing_pdf(drawing).map_err(|e| (AtelierStatus::LayoutFailed, e))?;
        // SAFETY: forwarded from the caller.
        unsafe { bytes_out(out, bytes) }
    })
}

/// Applies positioned review drawings and an optional manifest, returning a new document.
///
/// # Safety
/// Handles are live or null. Input is readable for its length. Output is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_apply_review(
    doc: *const AtelierDocument,
    data: *const u8,
    len: usize,
    manifest: *const AtelierDocument,
    out: *mut *mut AtelierDocument,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from the caller.
        unsafe { write(out, std::ptr::null_mut()) }?;
        if len > 4 << 20 {
            return invalid("review instructions exceed 4 MiB");
        }
        // SAFETY: forwarded from the caller.
        let doc = unsafe { document(doc) }?;
        let manifest = if manifest.is_null() {
            None
        } else {
            // SAFETY: the caller supplies a live handle.
            Some(unsafe { document(manifest) }?.clone())
        };
        // SAFETY: forwarded from the caller.
        let data = unsafe { input(data, len) }?;
        let pages = serde_json::from_slice(data)
            .map_err(|e| (AtelierStatus::InvalidArgument, e.to_string()))?;
        let drawings = atelier_convert::review_drawings(pages)
            .map_err(|e| (AtelierStatus::LayoutFailed, e))?;
        let edited = atelier_form::apply_review(doc, &drawings, manifest).map_err(engine_error)?;
        // SAFETY: the output was checked above.
        unsafe {
            write(
                out,
                Box::into_raw(Box::new(AtelierDocument { doc: edited })),
            )
        }
    })
}

/// Measures an unwrapped line using the report font resolver.
///
/// # Safety
/// Inputs are readable for their lengths; the distinct outputs are null or writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_measure_text(
    text: *const u8,
    text_len: usize,
    font: *const u8,
    font_len: usize,
    size: f64,
    advance: *mut f64,
    warnings: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if text_len > 64 * 1024 || font_len > 1024 || advance.is_null() || warnings.is_null() {
            return invalid("invalid measurement input sizes or output buffers");
        }
        // SAFETY: forwarded from the caller.
        let text = utf8(unsafe { input(text, text_len) }?)?;
        // SAFETY: forwarded from the caller.
        let font = utf8(unsafe { input(font, font_len) }?)?;
        let (width, messages) = atelier_convert::measure_text(text, font, size)
            .map_err(|e| (AtelierStatus::ConversionFailed, e))?;
        let json =
            serde_json::to_vec(&messages).map_err(|e| (AtelierStatus::Internal, e.to_string()))?;
        // SAFETY: checked above.
        unsafe {
            write(advance, width)?;
            bytes_out(warnings, json)
        }
    })
}

/// Measures an unwrapped line like [`atelier_measure_text`], in the face `style` selects:
/// bit 0 bold, bit 1 italic. Other bits must be clear.
///
/// # Safety
/// Inputs are readable for their lengths; the distinct outputs are null or writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_measure_text_styled(
    text: *const u8,
    text_len: usize,
    font: *const u8,
    font_len: usize,
    size: f64,
    style: u32,
    advance: *mut f64,
    warnings: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if text_len > 64 * 1024
            || font_len > 1024
            || style > 3
            || advance.is_null()
            || warnings.is_null()
        {
            return invalid("invalid measurement input sizes, style or output buffers");
        }
        // SAFETY: forwarded from the caller.
        let text = utf8(unsafe { input(text, text_len) }?)?;
        // SAFETY: forwarded from the caller.
        let font = utf8(unsafe { input(font, font_len) }?)?;
        let (width, messages) =
            atelier_convert::measure_text_styled(text, font, size, style & 1 != 0, style & 2 != 0)
                .map_err(|e| (AtelierStatus::ConversionFailed, e))?;
        let json =
            serde_json::to_vec(&messages).map_err(|e| (AtelierStatus::Internal, e.to_string()))?;
        // SAFETY: checked above.
        unsafe {
            write(advance, width)?;
            bytes_out(warnings, json)
        }
    })
}

#[derive(serde::Serialize)]
struct TextLine {
    text: String,
    /// Left edge of the line's first glyph box, in unrotated PDF points.
    x: f64,
    /// Baseline of the line's first glyph, in unrotated PDF points from the bottom.
    y: f64,
    /// Distance from the first glyph's left edge to the last glyph's right edge.
    width: f64,
    size: f64,
    font: String,
}

#[derive(serde::Serialize)]
struct PageTextOut {
    text: String,
    lines: Vec<TextLine>,
}

fn text_lines(text: &atelier_render::PageText) -> PageTextOut {
    let (plain, map) = text.plain_text_range(0, text.glyphs.len());
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut glyphs: Vec<usize> = Vec::new();
    let mut close = |current: &mut String, glyphs: &mut Vec<usize>| {
        if let (Some(&first), Some(&last)) = (glyphs.first(), glyphs.last()) {
            let (f, l) = (&text.glyphs[first], &text.glyphs[last]);
            let left = f.quad.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
            let right = l.quad.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
            lines.push(TextLine {
                text: std::mem::take(current),
                x: left,
                y: f.baseline.0.y,
                width: right - left,
                size: f.size,
                font: f.font.clone(),
            });
        }
        current.clear();
        glyphs.clear();
    };
    for (c, glyph) in plain.chars().zip(map) {
        if c == '\n' && glyph.is_none() {
            close(&mut current, &mut glyphs);
            continue;
        }
        current.push(c);
        if let Some(g) = glyph
            && glyphs.last() != Some(&g)
        {
            glyphs.push(g);
        }
    }
    close(&mut current, &mut glyphs);
    PageTextOut { text: plain, lines }
}

/// Extracts a page's visible and invisible text as JSON: the plain text and its lines, each
/// with its first glyph's left edge and baseline, its width, font size and font, in
/// unrotated PDF points. Lines follow content order.
///
/// # Safety
/// `doc` is null or live and `out` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_page_text(
    doc: *const AtelierDocument,
    index: u32,
    out: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if out.is_null() {
            return invalid("output buffer is null");
        }
        // SAFETY: forwarded from the caller.
        let doc = unsafe { document(doc) }?;
        let page = page(doc, index)?;
        let text = atelier_render::extract_text(doc, page).map_err(engine_error)?;
        let json = serde_json::to_vec(&text_lines(&text))
            .map_err(|e| (AtelierStatus::Internal, e.to_string()))?;
        // SAFETY: checked above.
        unsafe { bytes_out(out, json) }
    })
}

/// Page geometry before and after clipping the crop box to the media box.
#[repr(C)]
pub struct AtelierPageGeometry {
    pub media: AtelierClip,
    pub crop: AtelierClip,
    pub visible: AtelierClip,
    pub raw_rotation: i64,
    pub rotation: u16,
    pub has_crop: u8,
}

/// Reports inherited geometry as well as effective clipping and rotation.
///
/// # Safety
/// `doc` is live or null. `out` is writable or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_page_geometry(
    doc: *const AtelierDocument,
    index: u32,
    out: *mut AtelierPageGeometry,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from the caller.
        let page = page(unsafe { document(doc) }?, index)?;
        let clip = |r: atelier_syntax::Rect| AtelierClip {
            x: r.x0,
            y: r.y0,
            width: r.width(),
            height: r.height(),
        };
        // SAFETY: forwarded from the caller.
        unsafe {
            write(
                out,
                AtelierPageGeometry {
                    media: clip(page.media_box),
                    crop: clip(page.declared_crop_box.unwrap_or(page.media_box)),
                    visible: clip(page.crop_box),
                    raw_rotation: page.raw_rotate,
                    rotation: page.rotate,
                    has_crop: page.declared_crop_box.is_some().into(),
                },
            )
        }
    })
}

/// Adds printable text that reads upright after page rotation. The rectangle
/// is in unrotated PDF user space.
///
/// # Safety
/// `doc` is live or null, `text` is readable for `len`, and `out` is writable or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_review_stamp(
    doc: *const AtelierDocument,
    index: u32,
    bounds: AtelierClip,
    rgb: u32,
    text: *const u8,
    len: usize,
    out: *mut *mut AtelierDocument,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from the caller.
        unsafe { write(out, std::ptr::null_mut()) }?;
        // SAFETY: forwarded from the caller.
        let doc = unsafe { document(doc) }?;
        let page = page(doc, index)?;
        let rect = [
            bounds.x,
            bounds.y,
            bounds.x + bounds.width,
            bounds.y + bounds.height,
        ];
        if !rect.iter().all(|n| n.is_finite())
            || bounds.width <= 0.0
            || bounds.height <= 0.0
            || rgb > 0xffffff
        {
            return invalid("invalid review stamp geometry or color");
        }
        // SAFETY: forwarded from the caller.
        let text = utf8(unsafe { input(text, len) }?)?;
        let color = [16, 8, 0].map(|shift| f64::from((rgb >> shift) as u8) / 255.0);
        let mut update = doc.update();
        atelier_form::add_display_stamp(&mut update, page, rect, text, color)
            .map_err(engine_error)?;
        let bytes = update.to_bytes().map_err(engine_error)?;
        let doc = Arc::new(doc.reopen(bytes).map_err(engine_error)?);
        // SAFETY: checked above.
        unsafe { write(out, Box::into_raw(Box::new(AtelierDocument { doc }))) }
    })
}

/// Applies a watermark to selected pages or to the entire document.
/// # Safety
/// `doc` is live or null, input is readable for `len`, and `out` is writable or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_watermark(
    doc: *const AtelierDocument,
    request: *const u8,
    len: usize,
    out: *mut *mut AtelierDocument,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from the caller.
        unsafe { write(out, std::ptr::null_mut()) }?;
        if len > 32 << 20 {
            return Err((
                AtelierStatus::TooLarge,
                "watermark input is too large".into(),
            ));
        }
        // SAFETY: forwarded from the caller.
        let doc = unsafe { document(doc) }?;
        // SAFETY: forwarded from the caller.
        let request = unsafe { input(request, len) }?;
        let doc = composition::watermark(doc, request)?;
        // SAFETY: checked above.
        unsafe { write(out, Box::into_raw(Box::new(AtelierDocument { doc }))) }
    })
}

/// Draws a clipped polyline (positive stroke width) or a filled polygon (zero width).
///
/// # Safety
/// Handle is live or null. `coords` contains `len` doubles. `out` is writable or null.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_document_overlay(
    doc: *const AtelierDocument,
    index: u32,
    clip: AtelierClip,
    coords: *const f64,
    len: usize,
    rgb: u32,
    stroke_width: f64,
    out: *mut *mut AtelierDocument,
) -> AtelierStatus {
    guard(|| {
        use atelier_syntax::Stream;
        use std::fmt::Write as _;
        // SAFETY: all pointer contracts are checked or forwarded to document().
        let doc = unsafe { document(doc) }?;
        let page = page(doc, index)?;
        // SAFETY: output is checked by write().
        unsafe { write(out, std::ptr::null_mut()) }?;
        let number = |n: f64| n.is_finite() && n.abs() <= 1_000_000.0;
        if coords.is_null()
            || !(4..=200_000).contains(&len)
            || len % 2 != 0
            || ![clip.x, clip.y, clip.width, clip.height, stroke_width]
                .into_iter()
                .all(number)
            || clip.width <= 0.0
            || clip.height <= 0.0
            || stroke_width < 0.0
            || (stroke_width == 0.0 && len < 6)
            || rgb > 0xffffff
        {
            return invalid("invalid overlay geometry or color");
        }
        // SAFETY: checked length and caller supplies readable coordinates.
        let coords = unsafe { std::slice::from_raw_parts(coords, len) };
        if !coords.iter().copied().all(number) {
            return invalid("overlay coordinates must be finite and within range");
        }
        let [r, g, b] = [16, 8, 0].map(|shift| f64::from((rgb >> shift) as u8) / 255.0);
        let mut ops = format!(
            "\nQ\nq\n{:.6} {:.6} {:.6} {:.6} re W n\n",
            clip.x, clip.y, clip.width, clip.height
        );
        if stroke_width == 0.0 {
            writeln!(ops, "{r:.6} {g:.6} {b:.6} rg").unwrap();
        } else {
            writeln!(ops, "{r:.6} {g:.6} {b:.6} RG {stroke_width:.6} w").unwrap();
        }
        for (i, p) in coords.chunks_exact(2).enumerate() {
            writeln!(
                ops,
                "{:.6} {:.6} {}",
                p[0],
                p[1],
                if i == 0 { "m" } else { "l" }
            )
            .unwrap();
        }
        ops.push_str(if stroke_width == 0.0 {
            "h f\nQ\n"
        } else {
            "S\nQ\n"
        });

        let reference = page.obj_ref.ok_or_else(|| {
            engine_error(Error::Unsupported(
                "overlay requires an indirect page".into(),
            ))
        })?;
        let mut update = doc.update();
        let mut dict = page.dict.clone();
        let start = update.add(Object::Stream(Stream {
            dict: Dict::new(),
            data: (&b"q\n"[..]).into(),
        }));
        let existing = dict.get(b"Contents").cloned().unwrap_or_default();
        let mut contents = vec![Object::Reference(start)];
        match doc.resolve(&existing).map_err(engine_error)? {
            Object::Null => {}
            Object::Array(streams) => contents.extend(streams),
            Object::Stream(_) if existing.as_reference().is_some() => contents.push(existing),
            Object::Stream(stream) => {
                contents.push(Object::Reference(update.add(Object::Stream(stream))))
            }
            _ => return invalid("page content is not a stream or an array"),
        }
        contents.push(Object::Reference(update.add(Object::Stream(Stream {
            dict: Dict::new(),
            data: ops.into_bytes().into(),
        }))));
        dict.insert("Contents", Object::Array(contents));
        update.set(reference, Object::Dict(dict));
        let bytes = update.to_bytes().map_err(engine_error)?;
        let doc = Arc::new(doc.reopen(bytes).map_err(engine_error)?);
        // SAFETY: checked above.
        unsafe { write(out, Box::into_raw(Box::new(AtelierDocument { doc }))) }
    })
}

/// Creates a blank PDF page of the requested size in points.
///
/// # Safety
/// `out` is null or writable and receives owned bytes on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_create(
    width: f64,
    height: f64,
    out: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if ![width, height].iter().all(|n| (1.0..=14400.0).contains(n)) {
            return invalid("page dimensions must be between 1 and 14400 points");
        }
        let doc = Document::empty().map_err(engine_error)?;
        let mut update = doc.update();
        let root = ObjRef::new(2, 0);
        let mut page = Dict::new();
        page.insert("Type", Object::Name(Name::from("Page")));
        page.insert("Parent", Object::Reference(root));
        page.insert(
            "MediaBox",
            Object::Array([0.0, 0.0, width, height].map(Object::Real).to_vec()),
        );
        page.insert("Resources", Object::Dict(Dict::new()));
        let page = update.add(Object::Dict(page));
        let mut pages = doc
            .get(root)
            .map_err(engine_error)?
            .as_dict()
            .cloned()
            .unwrap_or_default();
        pages.insert("Count", Object::Integer(1));
        pages.insert("Kids", Object::Array(vec![Object::Reference(page)]));
        update.set(root, Object::Dict(pages));
        let bytes = update
            .to_compact_bytes(&Default::default())
            .map_err(engine_error)?;
        // SAFETY: forwarded from the caller.
        unsafe { bytes_out(out, bytes) }
    })
}

/// Merges pages, in input order, into a new document. Inputs must be unencrypted.
///
/// # Safety
/// `docs` is readable for `len` live or null handles. `out` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_merge(
    docs: *const *const AtelierDocument,
    len: usize,
    out: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if docs.is_null()
            || len == 0
            || len > (isize::MAX as usize) / std::mem::size_of::<*const AtelierDocument>()
        {
            return invalid("supply at least one document");
        }
        // SAFETY: the caller supplies the array and holds its document handles live.
        let docs = unsafe { std::slice::from_raw_parts(docs, len) };
        let mut session =
            atelier_form::Session::new(Arc::new(Document::empty().map_err(engine_error)?));
        for &doc in docs {
            // SAFETY: forwarded from the caller.
            let doc = unsafe { document(doc) }?;
            if doc.is_encrypted() {
                return Err((
                    AtelierStatus::Unsupported,
                    "export an unencrypted copy before merging".into(),
                ));
            }
            doc.signature_write_policy()
                .check(true)
                .map_err(engine_error)?;
            session
                .insert_file(doc.clone(), usize::MAX)
                .map_err(engine_error)?;
        }
        let built = session.build().map_err(engine_error)?;
        if built.doc.pages().map_err(engine_error)?.is_empty() {
            return invalid("merge needs at least one page");
        }
        // SAFETY: forwarded from the caller.
        unsafe { bytes_out(out, built.doc.data().to_vec()) }
    })
}

/// Appends the pages of an unencrypted document to a copy of the base document.
///
/// # Safety
/// Both handles are live or null. `out` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_document_append(
    base: *const AtelierDocument,
    manifest: *const AtelierDocument,
    out: *mut *mut AtelierDocument,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded to each helper.
        unsafe { write(out, std::ptr::null_mut()) }?;
        // SAFETY: forwarded from the caller.
        let base = unsafe { document(base) }?;
        // SAFETY: forwarded from the caller.
        let manifest = unsafe { document(manifest) }?;
        if manifest.is_encrypted() {
            return Err((
                AtelierStatus::Unsupported,
                "export the manifest without encryption first".into(),
            ));
        }
        manifest
            .signature_write_policy()
            .check(true)
            .map_err(engine_error)?;
        let mut session = atelier_form::Session::new(base.clone());
        session
            .insert_file(manifest.clone(), usize::MAX)
            .map_err(engine_error)?;
        let built = session.build().map_err(engine_error)?;
        // SAFETY: checked above.
        unsafe {
            write(
                out,
                Box::into_raw(Box::new(AtelierDocument { doc: built.doc })),
            )
        }
    })
}

/// Adds a printable text annotation to a page. Bounds are in unrotated PDF user space.
///
/// # Safety
/// `doc` is null or live, text is readable for its length, and `out` is null or writable.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_document_stamp_text(
    doc: *const AtelierDocument,
    index: u32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    rgb: u32,
    text: *const u8,
    len: usize,
    out: *mut *mut AtelierDocument,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from the caller.
        unsafe { write(out, std::ptr::null_mut()) }?;
        // SAFETY: forwarded from the caller.
        let doc = unsafe { document(doc) }?;
        page(doc, index)?;
        // SAFETY: forwarded from the caller.
        let text = utf8(unsafe { input(text, len) }?)?;
        let bounds = [x, y, x + width, y + height];
        if text.trim().is_empty()
            || !bounds.iter().all(|n| n.is_finite())
            || bounds[2] <= x
            || bounds[3] <= y
            || rgb > 0xffffff
        {
            return invalid(
                "stamp needs nonempty text, finite positive bounds and a 24-bit RGB color",
            );
        }
        if !atelier_form::box_text_fits(doc, text, width, height) {
            return invalid(
                "stamp text must fit its bounds and be representable by the PDF annotation font",
            );
        }
        let color = [16, 8, 0].map(|shift| f64::from((rgb >> shift) as u8) / 255.0);
        let mut session = atelier_form::Session::new(doc.clone());
        session.add_annot(
            index as usize,
            atelier_form::NewAnnot {
                markup: atelier_form::Markup::Box {
                    bounds,
                    content: atelier_form::BoxContent::Text(text.into()),
                },
                color,
            },
        );
        let built = session.build().map_err(engine_error)?;
        // SAFETY: the output pointer was checked above.
        unsafe {
            write(
                out,
                Box::into_raw(Box::new(AtelierDocument { doc: built.doc })),
            )
        }
    })
}

/// The page's visible size in points (1/72 inch), after its crop box and
/// rotation are applied, so width and height are as the reader sees them.
///
/// # Safety
/// `doc` is null or a live handle; each output is null or valid for one write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_page_size(
    doc: *const AtelierDocument,
    index: u32,
    out_width: *mut f64,
    out_height: *mut f64,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let p = page(unsafe { document(doc) }?, index)?;
        let (w, h) = (p.crop_box.width(), p.crop_box.height());
        let (w, h) = if p.rotate % 180 == 90 { (h, w) } else { (w, h) };
        // SAFETY: forwarded from this function's contract.
        unsafe { write(out_width, w) }?;
        // SAFETY: forwarded from this function's contract.
        unsafe { write(out_height, h) }
    })
}

/// The bitmap size [`atelier_render_page`] produces for this page at `scale`
/// (device pixels per point; 1.0 is 72 dpi, 2.0833 is 150 dpi).
///
/// # Safety
/// `doc` is null or a live handle; each output is null or valid for one write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_page_pixel_size(
    doc: *const AtelierDocument,
    index: u32,
    scale: f64,
    out_width: *mut u32,
    out_height: *mut u32,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let p = page(unsafe { document(doc) }?, index)?;
        let (w, h) = pixel_size(p, scale)?;
        // Both fit: MAX_PIXELS keeps each side under 2^28.
        // SAFETY: forwarded from this function's contract.
        unsafe { write(out_width, w as u32) }?;
        // SAFETY: forwarded from this function's contract.
        unsafe { write(out_height, h as u32) }
    })
}

/// Renders a page into the caller's buffer. Ask for the size first with
/// [`atelier_page_pixel_size`]; the buffer needs `stride * height` bytes and
/// `stride` at least `width * 4`. `background` is 0xAARRGGBB with straight
/// alpha (0xFFFFFFFF is opaque white, 0 is transparent).
///
/// # Safety
/// `doc` is null or a live handle; `buf` is null or valid for writing
/// `buf_len` bytes and not read or written by anyone else during the call.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn atelier_render_page(
    doc: *const AtelierDocument,
    index: u32,
    scale: f64,
    background: u32,
    format: i32,
    buf: *mut u8,
    stride: usize,
    buf_len: usize,
) -> AtelierStatus {
    guard(|| {
        // SAFETY: forwarded from this function's contract.
        let d = unsafe { document(doc) }?;
        let p = page(d, index)?;
        let format = match format {
            0 => AtelierPixelFormat::Rgba8,
            1 => AtelierPixelFormat::Rgba8Premultiplied,
            2 => AtelierPixelFormat::Bgra8Premultiplied,
            _ => return invalid("unknown pixel format"),
        };
        let (w, h) = pixel_size(p, scale)?;
        if buf.is_null() {
            return invalid("buffer is null");
        }
        let row = w * 4;
        let needed = stride.checked_mul(h - 1).and_then(|n| n.checked_add(row));
        if stride < row || needed.is_none_or(|n| buf_len < n) {
            return Err((
                AtelierStatus::BufferTooSmall,
                format!(
                    "a {w} x {h} page needs stride >= {row} and {} bytes",
                    stride.saturating_mul(h)
                ),
            ));
        }
        // SAFETY: the caller promises `buf_len` writable bytes that nobody
        // else touches during the call.
        let out = unsafe { std::slice::from_raw_parts_mut(buf, buf_len) };

        let options = bitmap_options(scale, background);
        let rendered = render_page(d, p, &options).map_err(engine_error)?;
        let pm = &rendered.pixmap;
        debug_assert_eq!((pm.width(), pm.height()), (w, h));
        let src = match format {
            AtelierPixelFormat::Rgba8 => std::borrow::Cow::Owned(pm.to_rgba()),
            _ => std::borrow::Cow::Borrowed(pm.data()),
        };
        for (y, src_row) in src.chunks_exact(row).enumerate() {
            let dst = &mut out[y * stride..y * stride + row];
            dst.copy_from_slice(src_row);
            if format == AtelierPixelFormat::Bgra8Premultiplied {
                for px in dst.chunks_exact_mut(4) {
                    px.swap(0, 2);
                }
            }
        }
        Ok(())
    })
}

/// Renders a visible page as PNG at `scale` pixels per point, against a straight ARGB background.
/// Free successful output with [`atelier_bytes_free`].
///
/// # Safety
/// `doc` is null or a live handle; `out` is null or writable for one result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atelier_render_page_png(
    doc: *const AtelierDocument,
    index: u32,
    scale: f64,
    background: u32,
    out: *mut AtelierBytes,
) -> AtelierStatus {
    guard(|| {
        if out.is_null() {
            return invalid("output pointer is null");
        }
        // SAFETY: forwarded from this function's contract.
        let doc = unsafe { document(doc) }?;
        let page = page(doc, index)?;
        pixel_size(page, scale)?;
        let rendered =
            render_page(doc, page, &bitmap_options(scale, background)).map_err(engine_error)?;
        // SAFETY: checked above, the caller owns the result on success.
        unsafe { bytes_out(out, rendered.to_png()) }
    })
}

fn bitmap_options(scale: f64, background: u32) -> RenderOptions {
    let channel = |shift: u32| f32::from((background >> shift) as u8) / 255.0;
    RenderOptions {
        scale,
        background: Color {
            r: channel(16),
            g: channel(8),
            b: channel(0),
            a: channel(24),
        },
        ..RenderOptions::default()
    }
}

#[cfg(test)]
mod tests;
