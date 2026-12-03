//! Printing on Windows through the print spooler (GDI). Each page is
//! drawn by Atelier's own renderer at up to the chosen resolution and sent
//! to the printer in bands; printers' marks are drawn as lines and text at
//! the printer's own resolution. All unsafe code in Atelier is in this
//! file; each block only calls documented Win32 functions with buffers it
//! owns.
#![allow(unsafe_code)]

use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDCW, CreateFontW, CreatePen, CreateSolidBrush,
    DEVMODEW, DIB_RGB_COLORS, DM_COLLATE, DM_COLOR, DM_COPIES, DM_DUPLEX, DM_IN_BUFFER,
    DM_IN_PROMPT, DM_ORIENTATION, DM_OUT_BUFFER, DMCOLOR_COLOR, DMCOLOR_MONOCHROME,
    DMDUP_HORIZONTAL, DMDUP_SIMPLEX, DMDUP_VERTICAL, DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT,
    DeleteDC, DeleteObject, Ellipse, FW_NORMAL, FillRect, GetDeviceCaps, GetStockObject, HALFTONE,
    HDC, HGDIOBJ, HORZRES, IntersectClipRect, LOGPIXELSX, LOGPIXELSY, LineTo, MoveToEx, NULL_BRUSH,
    PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, PS_SOLID, Rectangle, ResetDCW,
    RestoreDC, SRCCOPY, SaveDC, SelectObject, SetBkMode, SetBrushOrgEx, SetStretchBltMode,
    SetTextColor, StretchDIBits, TRANSPARENT, TextOutW, VERTRES,
};
use windows_sys::Win32::Graphics::Printing::{
    ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW,
    PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_4W,
};
use windows_sys::Win32::Storage::Xps::{
    AbortDoc, DC_COLORDEVICE, DC_DUPLEX, DOCINFOW, DeviceCapabilitiesW, EndDoc, EndPage, StartDocW,
    StartPage,
};

use crate::{
    Capabilities, DriverChoices, Duplex, Mark, Options, Paper, Printer, Side, Slot, Source, plan,
};

/// Rows sent to the printer at a time.
const BAND: usize = 256;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A NUL-terminated wide string to a String.
///
/// # Safety
/// `p` is null or points at a NUL-terminated UTF-16 string.
unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: the caller promises a terminated string.
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    // SAFETY: the n units before the terminator are readable.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

pub fn printers() -> Vec<Printer> {
    let default = default_printer().unwrap_or_default();
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut needed, mut count) = (0u32, 0u32);
    // SAFETY: a size query with no buffer.
    unsafe { EnumPrintersW(flags, null(), 4, null_mut(), 0, &mut needed, &mut count) };
    if needed == 0 {
        return Vec::new();
    }
    // u64s keep the structures in the buffer aligned.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: the buffer holds `needed` bytes.
    let ok = unsafe {
        EnumPrintersW(
            flags,
            null(),
            4,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
            &mut count,
        )
    };
    if ok == 0 {
        return Vec::new();
    }
    // SAFETY: on success the buffer starts with `count` PRINTER_INFO_4W.
    let infos = unsafe {
        std::slice::from_raw_parts(buf.as_ptr().cast::<PRINTER_INFO_4W>(), count as usize)
    };
    infos
        .iter()
        .map(|i| {
            // SAFETY: the names point into the same buffer, terminated.
            let name = unsafe { from_wide(i.pPrinterName) };
            Printer {
                default: name == default,
                name,
            }
        })
        .collect()
}

fn default_printer() -> Option<String> {
    let mut len = 0u32;
    // SAFETY: a size query with no buffer.
    unsafe { GetDefaultPrinterW(null_mut(), &mut len) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: the buffer holds `len` units.
    let ok = unsafe { GetDefaultPrinterW(buf.as_mut_ptr(), &mut len) };
    // SAFETY: on success the buffer holds a terminated name.
    (ok != 0).then(|| unsafe { from_wide(buf.as_ptr()) })
}

/// An open printer, closed when dropped.
struct Handle(PRINTER_HANDLE);

impl Handle {
    fn open(name: &[u16]) -> Option<Handle> {
        let mut h = PRINTER_HANDLE::default();
        // SAFETY: the name is terminated; `h` receives the handle.
        let ok = unsafe { OpenPrinterW(name.as_ptr(), &mut h, null()) };
        (ok != 0).then_some(Handle(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenPrinterW.
        unsafe { ClosePrinter(self.0) };
    }
}

/// What was chosen in each printer's own settings dialog, for as long as
/// Atelier runs: those choices (paper tray, quality, the driver's own
/// colour settings) are the starting point for every job on that printer.
static CHOSEN: Mutex<Vec<(String, DevMode)>> = Mutex::new(Vec::new());

/// A printer's settings (DEVMODE with the driver's own data after it), in
/// a buffer aligned for it.
#[derive(Clone)]
struct DevMode {
    buf: Vec<u64>,
}

impl DevMode {
    /// Asks the driver: its defaults with `input` None, or `input` checked
    /// and merged into the driver's own part of the settings, or, with
    /// `prompt`, as the person changes them in the driver's dialog (None if
    /// cancelled).
    fn query(name: &[u16], input: Option<&DevMode>, prompt: bool) -> Option<DevMode> {
        let printer = Handle::open(name)?;
        // SAFETY: a size query.
        let size = unsafe {
            DocumentPropertiesW(null_mut(), printer.0, name.as_ptr(), null_mut(), null(), 0)
        };
        if size <= 0 {
            return None;
        }
        let mut dm = DevMode {
            buf: vec![0u64; (size as usize).div_ceil(8)],
        };
        let mut mode = DM_OUT_BUFFER;
        let input = match input {
            Some(i) => {
                // A buffer from another driver version would be misread.
                if i.buf.len() * 8 < size as usize {
                    return None;
                }
                mode |= DM_IN_BUFFER;
                i.ptr()
            }
            None => null(),
        };
        if prompt {
            mode |= DM_IN_PROMPT;
        }
        // SAFETY: the output buffer is the size the driver asked for, and
        // the input one is at least as big.
        let r = unsafe {
            DocumentPropertiesW(
                null_mut(),
                printer.0,
                name.as_ptr(),
                dm.ptr_mut(),
                input,
                mode,
            )
        };
        // IDOK is 1; IDCANCEL is 2.
        (r == 1).then_some(dm)
    }

    /// The settings a job starts from: what was chosen in the printer's
    /// dialog, or else the driver's defaults.
    fn starting(printer: &str, name: &[u16]) -> Option<DevMode> {
        let chosen = CHOSEN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(n, _)| n == printer)
            .map(|(_, d)| d.clone());
        chosen
            .and_then(|c| DevMode::query(name, Some(&c), false))
            .or_else(|| DevMode::query(name, None, false))
    }

    /// These settings as the driver takes them: the public fields changed
    /// here carried into its own private part, which is what most drivers
    /// actually print from.
    fn merged(&self, name: &[u16]) -> Option<DevMode> {
        DevMode::query(name, Some(self), false)
    }

    fn ptr(&self) -> *const DEVMODEW {
        self.buf.as_ptr().cast()
    }

    fn ptr_mut(&mut self) -> *mut DEVMODEW {
        self.buf.as_mut_ptr().cast()
    }

    fn get(&self) -> &DEVMODEW {
        // SAFETY: the buffer is at least a DEVMODEW, aligned, and owned.
        unsafe { &*self.ptr() }
    }

    fn get_mut(&mut self) -> &mut DEVMODEW {
        // SAFETY: the buffer is at least a DEVMODEW, aligned, and owned.
        unsafe { &mut *self.ptr_mut() }
    }

    fn set_orientation(&mut self, landscape: bool) {
        let dm = self.get_mut();
        dm.dmFields |= DM_ORIENTATION;
        let o = if landscape {
            DMORIENT_LANDSCAPE
        } else {
            DMORIENT_PORTRAIT
        };
        dm.Anonymous1.Anonymous1.dmOrientation = o as i16;
    }

    fn apply(&mut self, options: &Options) {
        let dm = self.get_mut();
        dm.dmFields |= DM_COPIES | DM_COLLATE | DM_COLOR | DM_DUPLEX;
        // Copies are sent one by one, so they come out in the order asked
        // for whatever the driver does.
        dm.Anonymous1.Anonymous1.dmCopies = 1;
        dm.dmCollate = 0;
        dm.dmColor = if options.color {
            DMCOLOR_COLOR
        } else {
            DMCOLOR_MONOCHROME
        };
        dm.dmDuplex = duplex_code(options.duplex);
    }

    fn color(&self) -> Option<bool> {
        let dm = self.get();
        (dm.dmFields & DM_COLOR != 0).then_some(dm.dmColor == DMCOLOR_COLOR)
    }

    fn duplex(&self) -> Option<Duplex> {
        let dm = self.get();
        if dm.dmFields & DM_DUPLEX == 0 {
            return None;
        }
        Some(match dm.dmDuplex {
            DMDUP_VERTICAL => Duplex::LongEdge,
            DMDUP_HORIZONTAL => Duplex::ShortEdge,
            _ => Duplex::Off,
        })
    }
}

fn duplex_code(d: Duplex) -> i16 {
    match d {
        Duplex::Off => DMDUP_SIMPLEX,
        Duplex::LongEdge => DMDUP_VERTICAL,
        Duplex::ShortEdge => DMDUP_HORIZONTAL,
    }
}

/// What the driver says the printer can do: Some(false) only when it says
/// plainly that it cannot.
fn capability(name: &[u16], what: u16) -> Option<bool> {
    // SAFETY: the name is terminated; no output buffer is asked for.
    let r = unsafe { DeviceCapabilitiesW(name.as_ptr(), null(), what, null_mut(), null()) };
    (r >= 0).then_some(r > 0)
}

pub fn capabilities(printer: &str) -> Capabilities {
    let name = wide(printer);
    Capabilities {
        color: capability(&name, DC_COLORDEVICE),
        duplex: capability(&name, DC_DUPLEX),
    }
}

/// A printer device context, deleted when dropped.
struct Dc(HDC);

impl Dc {
    fn create(name: &[u16], dm: &DevMode) -> Option<Dc> {
        let driver = wide("WINSPOOL");
        // SAFETY: the strings are terminated and the DEVMODE is complete.
        let dc = unsafe { CreateDCW(driver.as_ptr(), name.as_ptr(), null(), dm.ptr()) };
        (!dc.is_null()).then_some(Dc(dc))
    }

    fn cap(&self, index: u32) -> f64 {
        // SAFETY: a plain query on a live DC.
        f64::from(unsafe { GetDeviceCaps(self.0, index as _) })
    }

    /// The sheet as it is set up now, in points, and the dots per inch.
    fn paper(&self) -> (Paper, f64, f64) {
        let (dx, dy) = (self.cap(LOGPIXELSX).max(1.0), self.cap(LOGPIXELSY).max(1.0));
        let (w, h) = (self.cap(PHYSICALWIDTH), self.cap(PHYSICALHEIGHT));
        let (ox, oy) = (self.cap(PHYSICALOFFSETX), self.cap(PHYSICALOFFSETY));
        let (rw, rh) = (self.cap(HORZRES), self.cap(VERTRES));
        let pt = |v: f64, dpi: f64| v * 72.0 / dpi;
        let paper = Paper {
            size: (pt(w, dx), pt(h, dy)),
            printable: (pt(ox, dx), pt(oy, dy), pt(ox + rw, dx), pt(oy + rh, dy)),
        };
        (paper, dx, dy)
    }
}

impl Drop for Dc {
    fn drop(&mut self) {
        // SAFETY: the DC came from CreateDCW.
        unsafe { DeleteDC(self.0) };
    }
}

pub fn paper(printer: &str) -> Option<Paper> {
    let name = wide(printer);
    let mut dm = DevMode::starting(printer, &name)?;
    dm.set_orientation(false);
    let dm = dm.merged(&name).unwrap_or(dm);
    let dc = Dc::create(&name, &dm)?;
    Some(dc.paper().0)
}

pub fn properties(printer: &str) -> Result<Option<DriverChoices>, String> {
    let name = wide(printer);
    let current =
        DevMode::starting(printer, &name).ok_or("Could not read the printer's settings.")?;
    let Some(chosen) = DevMode::query(&name, Some(&current), true) else {
        return Ok(None);
    };
    let choices = DriverChoices {
        color: chosen.color(),
        duplex: chosen.duplex(),
    };
    let mut kept = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|(n, _)| n != printer);
    kept.push((printer.to_string(), chosen));
    Ok(Some(choices))
}

/// Settings for the job, as the driver has taken them, or why the printer
/// cannot print it as asked. Nothing is quietly printed in black and
/// white, or on one side, when the person asked for otherwise.
fn job_settings(options: &Options, name: &[u16], landscape: bool) -> Result<DevMode, String> {
    let printer = &options.printer;
    let mut dm = DevMode::starting(printer, name)
        .ok_or_else(|| format!("Could not open the printer “{printer}”."))?;
    dm.apply(options);
    dm.set_orientation(landscape);
    let dm = dm
        .merged(name)
        .ok_or_else(|| format!("“{printer}” would not take the settings for this job."))?;
    if options.color {
        if capability(name, DC_COLORDEVICE) == Some(false) {
            return Err(format!(
                "“{printer}” prints only in black and white, so this would not come out in \
                 colour. Choose a colour printer, or choose Black & white."
            ));
        }
        if dm.color() == Some(false) {
            return Err(format!(
                "“{printer}” would not switch to colour. Open its settings (the gear beside \
                 its name), turn colour on there, and print again."
            ));
        }
    }
    if options.duplex != Duplex::Off {
        if capability(name, DC_DUPLEX) == Some(false) {
            return Err(format!(
                "“{printer}” cannot print on both sides. Turn Two-sided off, or choose \
                 another printer."
            ));
        }
        if dm.get().dmFields & DM_DUPLEX != 0 && dm.get().dmDuplex != duplex_code(options.duplex) {
            return Err(format!(
                "“{printer}” would not switch to two-sided printing. Turn it on in the \
                 printer's settings (the gear beside its name), and print again."
            ));
        }
    }
    Ok(dm)
}

pub fn print(
    options: &Options,
    title: &str,
    source: &dyn Source,
    progress: &dyn Fn(usize, usize),
    cancel: &AtomicBool,
) -> Result<(), String> {
    let name = wide(&options.printer);
    // The sheet upright, to plan the job on.
    let upright = job_settings(options, &name, false)?;
    let paper = Dc::create(&name, &upright)
        .ok_or("Could not start the printer.")?
        .paper()
        .0;
    let sides = plan(options, &paper, source);
    let Some(first) = sides.first() else {
        return Err("There are no pages to print.".into());
    };
    let mut turned = first.landscape;
    let mut dm = if turned {
        job_settings(options, &name, true)?
    } else {
        upright
    };
    let dc = Dc::create(&name, &dm).ok_or("Could not start the printer.")?;
    let doc_name = wide(title);
    let info = DOCINFOW {
        cbSize: std::mem::size_of::<DOCINFOW>() as i32,
        lpszDocName: doc_name.as_ptr(),
        lpszOutput: null(),
        lpszDatatype: null(),
        fwType: 0,
    };
    // SAFETY: the DOCINFOW and its name outlive the call.
    if unsafe { StartDocW(dc.0, &info) } <= 0 {
        return Err("The printer would not take the job.".into());
    }
    let abort = |e: String| {
        // SAFETY: a document is open on this DC.
        unsafe { AbortDoc(dc.0) };
        Err(e)
    };
    let total = sides.len();
    for (n, side) in sides.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            return abort("Printing was cancelled.".into());
        }
        progress(n, total);
        // Only ever between sheets when printing on both sides: the plan
        // keeps one way round for the whole job then.
        if side.landscape != turned {
            turned = side.landscape;
            dm.set_orientation(turned);
            dm = dm.merged(&name).unwrap_or(dm);
            // SAFETY: between pages, with a complete DEVMODE.
            if unsafe { ResetDCW(dc.0, dm.ptr()) }.is_null() {
                return abort("The printer could not change page orientation.".into());
            }
        }
        // SAFETY: a document is open on this DC.
        if unsafe { StartPage(dc.0) } <= 0 {
            return abort("The printer stopped taking pages.".into());
        }
        // A blank side is still a side: the back of a sheet, so the next
        // copy starts on a sheet of its own.
        if let Err(e) = send_side(&dc, source, side, options) {
            return abort(e);
        }
        // SAFETY: a page is open on this DC.
        if unsafe { EndPage(dc.0) } <= 0 {
            return abort("The printer could not finish the page.".into());
        }
    }
    // SAFETY: a document is open on this DC.
    if unsafe { EndDoc(dc.0) } <= 0 {
        return Err("The printer could not finish the job.".into());
    }
    progress(total, total);
    Ok(())
}

/// Points on the paper to device pixels from the printable corner.
struct Device {
    ox: f64,
    oy: f64,
    dx: f64,
    dy: f64,
}

impl Device {
    fn x(&self, pt: f64) -> i32 {
        ((pt - self.ox) * self.dx / 72.0).round() as i32
    }
    fn y(&self, pt: f64) -> i32 {
        ((pt - self.oy) * self.dy / 72.0).round() as i32
    }
    fn len(&self, pt: f64) -> i32 {
        (pt * self.dx / 72.0).round().max(1.0) as i32
    }
}

fn send_side(dc: &Dc, source: &dyn Source, side: &Side, options: &Options) -> Result<(), String> {
    if side.is_blank() {
        return Ok(());
    }
    let (paper, dx, dy) = dc.paper();
    let dev = Device {
        ox: paper.printable.0,
        oy: paper.printable.1,
        dx,
        dy,
    };
    for slot in &side.slots {
        send_slot(dc, &dev, source, slot, options)?;
    }
    for mark in &side.marks {
        draw_mark(dc, &dev, mark, options.color);
    }
    Ok(())
}

/// Draws one page and sends it to the open printer page in bands.
fn send_slot(
    dc: &Dc,
    dev: &Device,
    source: &dyn Source,
    slot: &Slot,
    options: &Options,
) -> Result<(), String> {
    let page = slot.page;
    let size = source.page_size(page);
    let spot = slot.at;
    let x0 = dev.x(spot.x);
    let y0 = dev.y(spot.y);
    let dw = (spot.w * dev.dx / 72.0).round().max(1.0) as i32;
    let dh = (spot.h * dev.dy / 72.0).round().max(1.0) as i32;
    // Drawn at the printer's resolution or the chosen one, whichever is
    // less.
    let across = if slot.turned { spot.h } else { spot.w };
    let factor = across / size.0.max(1.0);
    let dpi = dev.dx.min(options.advanced.dpi.clamp(72.0, 1200.0));
    let scale = factor * dpi / 72.0;
    let mut pic = source
        .draw(page, scale)
        .ok_or_else(|| format!("Page {} could not be drawn.", page + 1))?;
    if slot.turned {
        pic = pic.turned();
    }
    let (w, h) = (pic.width, pic.height);
    if w == 0 || h == 0 {
        return Ok(());
    }
    // SAFETY: plain settings on a live DC; the clip is undone below.
    let saved = unsafe {
        SetStretchBltMode(dc.0, HALFTONE);
        SetBrushOrgEx(dc.0, 0, 0, null_mut());
        let saved = SaveDC(dc.0);
        if let Some(c) = slot.clip {
            IntersectClipRect(
                dc.0,
                dev.x(c.x),
                dev.y(c.y),
                dev.x(c.x + c.w),
                dev.y(c.y + c.h),
            );
        }
        saved
    };
    let mut row0 = 0;
    let mut result = Ok(());
    while row0 < h {
        let rows = BAND.min(h - row0);
        let bgr = band_bgr(&pic, row0, rows, options.color);
        let header = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            // Negative: rows run top to bottom.
            biHeight: -(rows as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        };
        let bmi = BITMAPINFO {
            bmiHeader: header,
            ..Default::default()
        };
        let top = y0 + (i64::from(dh) * row0 as i64 / h as i64) as i32;
        let bottom = y0 + (i64::from(dh) * (row0 + rows) as i64 / h as i64) as i32;
        // SAFETY: `bgr` holds `rows` rows of `w` 32-bit pixels, as the
        // header says.
        let done = unsafe {
            StretchDIBits(
                dc.0,
                x0,
                top,
                dw,
                bottom - top,
                0,
                0,
                w as i32,
                rows as i32,
                bgr.as_ptr().cast(),
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
        if done == 0 {
            result = Err(format!("The printer refused part of page {}.", page + 1));
            break;
        }
        row0 += rows;
    }
    // SAFETY: restores the state saved above.
    unsafe { RestoreDC(dc.0, saved) };
    result
}

/// A colour as GDI takes it, grey for black-and-white printing.
fn colorref(rgb: [u8; 3], color: bool) -> u32 {
    let [r, g, b] = if color {
        rgb
    } else {
        [luma(u32::from(rgb[0]), u32::from(rgb[1]), u32::from(rgb[2])); 3]
    };
    u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16
}

fn luma(r: u32, g: u32, b: u32) -> u8 {
    ((r * 299 + g * 587 + b * 114) / 1000) as u8
}

/// Draws a printers' mark with GDI, at the printer's own resolution.
fn draw_mark(dc: &Dc, dev: &Device, mark: &Mark, color: bool) {
    let black = colorref([0, 0, 0], color);
    // SAFETY: each object made here is selected into the live DC, used,
    // put back and deleted.
    unsafe {
        let with_pen = |width: f64, draw: &dyn Fn()| {
            let pen = CreatePen(PS_SOLID, dev.len(width), black);
            let old_pen = SelectObject(dc.0, pen as HGDIOBJ);
            let old_brush = SelectObject(dc.0, GetStockObject(NULL_BRUSH));
            draw();
            SelectObject(dc.0, old_brush);
            SelectObject(dc.0, old_pen);
            DeleteObject(pen as HGDIOBJ);
        };
        match mark {
            Mark::Line { from, to, width } => with_pen(*width, &|| {
                MoveToEx(dc.0, dev.x(from.0), dev.y(from.1), null_mut());
                LineTo(dc.0, dev.x(to.0), dev.y(to.1));
            }),
            Mark::Target { at, radius, width } => with_pen(*width, &|| {
                let (x, y) = *at;
                Ellipse(
                    dc.0,
                    dev.x(x - radius),
                    dev.y(y - radius),
                    dev.x(x + radius),
                    dev.y(y + radius),
                );
                let arm = radius * 1.5;
                MoveToEx(dc.0, dev.x(x - arm), dev.y(y), null_mut());
                LineTo(dc.0, dev.x(x + arm), dev.y(y));
                MoveToEx(dc.0, dev.x(x), dev.y(y - arm), null_mut());
                LineTo(dc.0, dev.x(x), dev.y(y + arm));
            }),
            Mark::Frame { at, width } => with_pen(*width, &|| {
                Rectangle(
                    dc.0,
                    dev.x(at.x),
                    dev.y(at.y),
                    dev.x(at.x + at.w),
                    dev.y(at.y + at.h),
                );
            }),
            Mark::Fill { at, rgb } => {
                let brush = CreateSolidBrush(colorref(*rgb, color));
                let r = RECT {
                    left: dev.x(at.x),
                    top: dev.y(at.y),
                    right: dev.x(at.x + at.w),
                    bottom: dev.y(at.y + at.h),
                };
                FillRect(dc.0, &r, brush);
                DeleteObject(brush as HGDIOBJ);
            }
            Mark::Text { at, size, text } => {
                let face = wide("Arial");
                let font = CreateFontW(
                    -((size * dev.dy / 72.0).round().max(1.0) as i32),
                    0,
                    0,
                    0,
                    FW_NORMAL as i32,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    face.as_ptr(),
                );
                let old = SelectObject(dc.0, font as HGDIOBJ);
                SetBkMode(dc.0, TRANSPARENT as i32);
                SetTextColor(dc.0, black);
                let t: Vec<u16> = text.encode_utf16().collect();
                TextOutW(dc.0, dev.x(at.0), dev.y(at.1), t.as_ptr(), t.len() as i32);
                SelectObject(dc.0, old);
                DeleteObject(font as HGDIOBJ);
            }
        }
    }
}

/// Rows of a page picture as the 32-bit BGR that GDI takes, over white,
/// in grey for black-and-white printing.
fn band_bgr(pic: &crate::Picture, row0: usize, rows: usize, color: bool) -> Vec<u8> {
    let w = pic.width;
    let src = &pic.rgba[row0 * w * 4..(row0 + rows) * w * 4];
    let mut out = Vec::with_capacity(src.len());
    for p in src.chunks_exact(4) {
        // Premultiplied: composite over white.
        let white = 255 - u32::from(p[3]);
        let (r, g, b) = (
            (u32::from(p[0]) + white).min(255),
            (u32::from(p[1]) + white).min(255),
            (u32::from(p[2]) + white).min(255),
        );
        if color {
            out.extend([b as u8, g as u8, r as u8, 0]);
        } else {
            let y = luma(r, g, b);
            out.extend([y, y, y, 0]);
        }
    }
    out
}
