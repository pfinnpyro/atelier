//! Printing on Windows through the print spooler (GDI). Each page is
//! drawn by Atelier's own renderer at up to the chosen resolution and sent
//! to the printer in bands; printers' marks are drawn as lines and text at
//! the printer's own resolution. All unsafe code in Atelier is in this
//! file; each block only calls documented Win32 functions with buffers it
//! owns.
#![allow(unsafe_code)]

pub(super) mod queue;

use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDCW, CreateFontW, CreatePen, CreateSolidBrush,
    DEVMODEW, DIB_RGB_COLORS, DM_COLLATE, DM_COLOR, DM_COPIES, DM_DEFAULTSOURCE, DM_DUPLEX,
    DM_IN_BUFFER, DM_IN_PROMPT, DM_ORIENTATION, DM_OUT_BUFFER, DMCOLOR_COLOR, DMCOLOR_MONOCHROME,
    DMDUP_HORIZONTAL, DMDUP_SIMPLEX, DMDUP_VERTICAL, DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT,
    DeleteDC, DeleteObject, Ellipse, FW_NORMAL, FillRect, GetDeviceCaps, GetStockObject, HALFTONE,
    HDC, HGDIOBJ, HORZRES, IntersectClipRect, LOGPIXELSX, LOGPIXELSY, LineTo, MoveToEx, NULL_BRUSH,
    PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, PS_SOLID, Rectangle, ResetDCW,
    RestoreDC, SRCCOPY, SaveDC, SelectObject, SetBkMode, SetBrushOrgEx, SetStretchBltMode,
    SetTextColor, StretchDIBits, TRANSPARENT, TextOutW, VERTRES,
};
use windows_sys::Win32::Graphics::Printing::PrintTicket::{
    PTCloseProvider, PTConvertDevModeToPrintTicket, PTConvertPrintTicketToDevMode,
    PTGetPrintCapabilities, PTMergeAndValidatePrintTicket, PTOpenProvider, PTReleaseMemory,
    kPTJobScope, kUserDefaultDevmode,
};
use windows_sys::Win32::Graphics::Printing::{
    ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW,
    PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_4W,
};
use windows_sys::Win32::Storage::Xps::{
    AbortDoc, DC_BINNAMES, DC_COLORDEVICE, DC_DUPLEX, DC_STAPLE, DOCINFOW, DeviceCapabilitiesW,
    EndDoc, EndPage, StartDocW, StartPage,
};
use windows_sys::Win32::UI::Shell::{IStream_Reset, SHCreateMemStream};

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

    unsafe fn set_orientation(&mut self, landscape: bool) {
        let dm = self.get_mut();
        dm.dmFields |= DM_ORIENTATION;
        let o = if landscape {
            DMORIENT_LANDSCAPE
        } else {
            DMORIENT_PORTRAIT
        };
        dm.Anonymous1.Anonymous1.dmOrientation = o as i16;
    }

    unsafe fn apply(&mut self, options: &Options) {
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
        if let Some(tray) = &options.tray
            && let Some(index) = bin_names(&wide(&options.printer))
                .iter()
                .position(|name| name == tray)
        {
            dm.dmFields |= DM_DEFAULTSOURCE;
            dm.Anonymous1.Anonymous1.dmDefaultSource = (index + 1) as i16;
        }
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
        Duplex::Auto => DMDUP_VERTICAL,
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
    let (staple_positions, punch_finishings, fold_finishings, binding_finishings, secure_release) =
        print_schema_finishings(printer);
    let staple_position_labels = staple_positions
        .iter()
        .map(|(_, option)| option.clone())
        .collect::<Vec<_>>();
    let stapling = if staple_positions.is_empty() {
        capability(&name, DC_STAPLE)
    } else {
        Some(true)
    };
    let staple_finishings = staple_positions
        .iter()
        .map(|(_, option)| {
            (
                staple_position_code(option).unwrap_or_else(|| schema_option_code(option)),
                option.clone(),
            )
        })
        .collect::<Vec<_>>();
    Capabilities {
        secure_release,
        color: capability(&name, DC_COLORDEVICE),
        duplex: capability(&name, DC_DUPLEX),
        stapling,
        staple_positions: staple_position_labels,
        staple_finishings,
        punching: Some(!punch_finishings.is_empty()),
        punch_finishings,
        fold_finishings,
        binding_finishings,
        other_finishings: Vec::new(),
        trays: bin_names(&name),
    }
}

fn staple_position_code(position: &str) -> Option<i32> {
    let position = position.to_ascii_lowercase().replace([' ', '_', '-'], "");
    if position == "stapledualleft" {
        Some(24)
    } else if position == "stapledualtop" {
        Some(25)
    } else if position == "stapledualright" {
        Some(26)
    } else if position == "stapledualbottom" {
        Some(27)
    } else if position == "stapletripleleft" {
        Some(28)
    } else if position == "stapletripletop" {
        Some(29)
    } else if position == "stapletripleright" {
        Some(30)
    } else if position == "stapletriplebottom" {
        Some(31)
    } else if position == "stapletopleft" {
        Some(20)
    } else if position == "staplebottomleft" {
        Some(21)
    } else if position == "stapletopright" {
        Some(22)
    } else if position == "staplebottomright" {
        Some(23)
    } else if position == "staple" {
        Some(4)
    } else {
        None
    }
}

fn schema_option_code(option: &str) -> i32 {
    let mut hash = 2_166_136_261u32;
    for byte in option.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    -((hash & 0x3fff_ffff) as i32).max(1)
}

fn standard_print_ticket_option(code: i32) -> Option<(&'static str, &'static str)> {
    Some(match code {
        4 => ("JobStapleAllDocuments", "Staple"),
        20 => ("JobStapleAllDocuments", "StapleTopLeft"),
        21 => ("JobStapleAllDocuments", "StapleBottomLeft"),
        22 => ("JobStapleAllDocuments", "StapleTopRight"),
        23 => ("JobStapleAllDocuments", "StapleBottomRight"),
        24 => ("JobStapleAllDocuments", "StapleDualLeft"),
        25 => ("JobStapleAllDocuments", "StapleDualTop"),
        26 => ("JobStapleAllDocuments", "StapleDualRight"),
        27 => ("JobStapleAllDocuments", "StapleDualBottom"),
        28 => ("JobStapleAllDocuments", "StapleTripleLeft"),
        29 => ("JobStapleAllDocuments", "StapleTripleTop"),
        30 => ("JobStapleAllDocuments", "StapleTripleRight"),
        31 => ("JobStapleAllDocuments", "StapleTripleBottom"),
        5 => ("JobHolePunch", "HolePunch"),
        70 => ("JobHolePunch", "HolePunchTopLeft"),
        71 => ("JobHolePunch", "HolePunchBottomLeft"),
        72 => ("JobHolePunch", "HolePunchTopRight"),
        73 => ("JobHolePunch", "HolePunchBottomRight"),
        74 => ("JobHolePunch", "HolePunchDualLeft"),
        75 => ("JobHolePunch", "HolePunchDualTop"),
        76 => ("JobHolePunch", "HolePunchDualRight"),
        77 => ("JobHolePunch", "HolePunchDualBottom"),
        78 => ("JobHolePunch", "HolePunchTripleLeft"),
        79 => ("JobHolePunch", "HolePunchTripleTop"),
        80 => ("JobHolePunch", "HolePunchTripleRight"),
        81 => ("JobHolePunch", "HolePunchTripleBottom"),
        82 => ("JobHolePunch", "HolePunchQuadLeft"),
        83 => ("JobHolePunch", "HolePunchQuadTop"),
        84 => ("JobHolePunch", "HolePunchQuadRight"),
        85 => ("JobHolePunch", "HolePunchQuadBottom"),
        86 => ("JobHolePunch", "HolePunchMultipleLeft"),
        87 => ("JobHolePunch", "HolePunchMultipleTop"),
        88 => ("JobHolePunch", "HolePunchMultipleRight"),
        89 => ("JobHolePunch", "HolePunchMultipleBottom"),
        8 => ("JobFinishing", "SaddleStitch"),
        9 => ("JobFinishing", "EdgeStitch"),
        50 => ("JobFinishing", "BindLeft"),
        51 => ("JobFinishing", "BindTop"),
        52 => ("JobFinishing", "BindRight"),
        53 => ("JobFinishing", "BindBottom"),
        90 => ("JobFinishing", "AccordionFold"),
        91 => ("JobFinishing", "DoubleGateFold"),
        92 => ("JobFinishing", "GateFold"),
        93 => ("JobFinishing", "HalfFold"),
        94 => ("JobFinishing", "HalfZFold"),
        95 => ("JobFinishing", "EngineeringZFold"),
        96 => ("JobFinishing", "LetterFold"),
        97 => ("JobFinishing", "ParallelFold"),
        98 => ("JobFinishing", "PosterFold"),
        99 => ("JobFinishing", "RollFold"),
        100 => ("JobFinishing", "ZFold"),
        _ => return None,
    })
}

fn print_ticket_option(name: &[u16], code: i32) -> Option<(String, String)> {
    let printer =
        String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(name.len())]);
    if let Some(option) = print_schema_finishings(&printer)
        .0
        .into_iter()
        .find(|(_, option)| {
            staple_position_code(option).map_or_else(
                || schema_option_code(option) == code,
                |known_code| known_code == code,
            )
        })
    {
        return Some(option);
    }
    standard_print_ticket_option(code).map(|(feature, option)| (feature.into(), option.into()))
}

fn print_ticket_devmode(
    name: &[u16],
    base: &DevMode,
    finishings: &[i32],
) -> Result<DevMode, String> {
    let requested = finishings
        .iter()
        .map(|code| {
            print_ticket_option(name, *code).ok_or_else(|| {
                format!("The driver has no PrintTicket option for finishing {code}.")
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut features = String::new();
    for (feature, option) in &requested {
        features.push_str(&format!(
            "<psf:Feature name=\"psk:{feature}\"><psf:Option name=\"psk:{option}\"/></psf:Feature>"
        ));
    }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <psf:PrintTicket version=\"1\" xmlns:psf=\"http://schemas.microsoft.com/windows/2003/08/printing/\
         printschemaframework\" xmlns:psk=\"http://schemas.microsoft.com/windows/2003/08/printing/\
         printschemakeywords\">{features}</psf:PrintTicket>"
    );
    unsafe {
        let delta = SHCreateMemStream(xml.as_ptr(), xml.len() as u32);
        let base_ticket = SHCreateMemStream(std::ptr::null(), 0);
        let merged = SHCreateMemStream(std::ptr::null(), 0);
        if delta.is_null() || base_ticket.is_null() || merged.is_null() || IStream_Reset(delta) < 0
        {
            for stream in [delta, base_ticket, merged] {
                if !stream.is_null() {
                    release_stream(stream);
                }
            }
            return Err("Could not prepare the finishing ticket.".into());
        }
        let mut provider = null_mut();
        let opened = PTOpenProvider(name.as_ptr(), 1, &mut provider);
        if opened < 0 {
            release_stream(delta);
            release_stream(base_ticket);
            release_stream(merged);
            return Err(format!(
                "Could not open the PrintTicket provider ({opened:#010x})."
            ));
        }
        let base_result = PTConvertDevModeToPrintTicket(
            provider,
            u32::from(base.get().dmSize) + u32::from(base.get().dmDriverExtra),
            base.ptr().cast(),
            kPTJobScope,
            base_ticket,
        );
        if base_result >= 0 {
            IStream_Reset(base_ticket);
        }
        let merge_result = if base_result >= 0 {
            PTMergeAndValidatePrintTicket(
                provider,
                base_ticket,
                delta,
                kPTJobScope,
                merged,
                null_mut(),
            )
        } else {
            base_result
        };
        let mut size = 0u32;
        let mut ptr = null_mut();
        let result = if merge_result >= 0 {
            IStream_Reset(merged);
            PTConvertPrintTicketToDevMode(
                provider,
                merged,
                kUserDefaultDevmode,
                kPTJobScope,
                &mut size,
                &mut ptr,
                null_mut(),
            )
        } else {
            merge_result
        };
        // A successful merge can silently substitute another option. Read back
        // the actual settings that will be passed to CreateDCW.
        let kept = if result >= 0 && !ptr.is_null() && size > 0 {
            let stream = SHCreateMemStream(null(), 0);
            if stream.is_null() {
                false
            } else {
                let converted =
                    PTConvertDevModeToPrintTicket(provider, size, ptr, kPTJobScope, stream);
                let kept = converted >= 0
                    && IStream_Reset(stream) >= 0
                    && ticket_keeps_options(&stream_bytes(stream), &requested);
                release_stream(stream);
                kept
            }
        } else {
            false
        };
        PTCloseProvider(provider);
        release_stream(delta);
        release_stream(base_ticket);
        release_stream(merged);
        if !kept {
            if !ptr.is_null() {
                PTReleaseMemory(ptr.cast());
            }
            if result < 0 {
                return Err(format!(
                    "The driver rejected the finishing settings ({result:#010x})."
                ));
            }
            return Err("The driver did not confirm the selected finishing options.".into());
        }
        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size as usize);
        let mode = DevMode {
            buf: bytes
                .chunks(8)
                .map(|chunk| {
                    let mut word = [0u8; 8];
                    word[..chunk.len()].copy_from_slice(chunk);
                    u64::from_ne_bytes(word)
                })
                .collect(),
        };
        PTReleaseMemory(ptr.cast());
        Ok(mode)
    }
}

fn ticket_keeps_options(xml: &[u8], requested: &[(String, String)]) -> bool {
    const FRAMEWORK: &str =
        "http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework";
    const KEYWORDS: &str =
        "http://schemas.microsoft.com/windows/2003/08/printing/printschemakeywords";
    let Some(doc) = std::str::from_utf8(xml)
        .ok()
        .and_then(|s| roxmltree::Document::parse(s).ok())
    else {
        return false;
    };
    let matches = |node: roxmltree::Node, tag: &str, name: &str| {
        node.has_tag_name((FRAMEWORK, tag))
            && node
                .attribute("name")
                .and_then(|q| q.split_once(':'))
                .is_some_and(|(prefix, local)| {
                    local == name && node.lookup_namespace_uri(Some(prefix)) == Some(KEYWORDS)
                })
    };
    requested.iter().all(|(feature, option)| {
        doc.root_element().children().any(|f| {
            matches(f, "Feature", feature) && f.children().any(|o| matches(o, "Option", option))
        })
    })
}

unsafe fn release_stream(stream: *mut core::ffi::c_void) {
    let vtable = unsafe { *(stream as *const *const *const core::ffi::c_void) };
    let release: extern "system" fn(*mut core::ffi::c_void) -> u32 =
        unsafe { std::mem::transmute(*vtable.add(2)) };
    release(stream);
}

#[cfg(test)]
#[test]
#[ignore = "requires ATELIER_TEST_STAPLE_QUEUE and its expected ATELIER_TEST_STAPLE_COUNT"]
fn queue_staple_round_trip() {
    let printer = std::env::var("ATELIER_TEST_STAPLE_QUEUE").unwrap();
    let caps = capabilities(&printer);
    let expected: usize = std::env::var("ATELIER_TEST_STAPLE_COUNT")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(caps.staple_finishings.len(), expected, "{printer}");
    assert!(DevMode::starting(&printer, &wide(&printer)).is_some());
    for (code, label) in caps.staple_finishings {
        let options = Options {
            printer: printer.clone(),
            copies: 1,
            collate: true,
            orientation: crate::Orientation::Auto,
            color: false,
            sizing: crate::Sizing::Fit,
            duplex: Duplex::Off,
            tray: caps.trays.first().cloned(),
            finishing: vec![code],
            pages: vec![0, 1],
            advanced: crate::Advanced::default(),
        };
        job_settings(&options, &wide(&printer), false)
            .unwrap_or_else(|error| panic!("{label}: {error}"));
    }
}

/// Read the driver's raw Print Schema features. The high-level .NET wrapper
/// omits hole-punching and many vendor finishing options.
type SchemaFinishings = (
    Vec<(String, String)>,
    Vec<(i32, String)>,
    Vec<(i32, String)>,
    Vec<(i32, String)>,
    bool,
);

fn print_schema_finishings(printer: &str) -> SchemaFinishings {
    let name = wide(printer);
    let xml = unsafe {
        let mut provider = null_mut();
        if PTOpenProvider(name.as_ptr(), 1, &mut provider) < 0 {
            return (Vec::new(), Vec::new(), Vec::new(), Vec::new(), false);
        }
        let capabilities = SHCreateMemStream(null(), 0);
        let result = if capabilities.is_null() {
            -1
        } else {
            PTGetPrintCapabilities(provider, null_mut(), capabilities, null_mut())
        };
        let bytes = if result >= 0 {
            IStream_Reset(capabilities);
            stream_bytes(capabilities)
        } else {
            Vec::new()
        };
        if !capabilities.is_null() {
            release_stream(capabilities);
        }
        PTCloseProvider(provider);
        bytes
    };
    let mut staple = Vec::new();
    let mut punch = Vec::new();
    let mut fold = Vec::new();
    let mut binding = Vec::new();
    let Ok(document) = roxmltree::Document::parse(std::str::from_utf8(&xml).unwrap_or("")) else {
        return (staple, punch, fold, binding, false);
    };
    const FRAMEWORK: &str =
        "http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework";
    for feature in document
        .descendants()
        .filter(|n| n.has_tag_name((FRAMEWORK, "Feature")))
    {
        let Some(feature_name) = feature.attribute("name").and_then(|s| s.rsplit(':').next())
        else {
            continue;
        };
        let feature_kind = feature_name.to_ascii_lowercase();
        for node in feature
            .children()
            .filter(|n| n.has_tag_name((FRAMEWORK, "Option")))
        {
            if node
                .attribute("constrained")
                .is_some_and(|s| s.rsplit(':').next() != Some("None"))
            {
                continue;
            }
            let Some(name) = node.attribute("name") else {
                continue;
            };
            let option = name
                .rsplit_once(':')
                .map_or(name, |(_, value)| value)
                .to_owned();
            if is_no_finish_option(&option) {
                continue;
            }
            let label = option.replace(['_', '-'], " ");
            if feature_kind.contains("jobholepunch")
                || feature_kind.ends_with("holepunch")
                || feature_kind == "punch"
            {
                let Some(code) = punch_position_code(&option).or_else(|| {
                    let lower = option.to_ascii_lowercase();
                    (lower.contains("punch") || lower.contains("hole"))
                        .then(|| schema_option_code(&option))
                }) else {
                    continue;
                };
                if !punch.iter().any(|(existing, _)| *existing == code) {
                    punch.push((code, label));
                }
            } else if feature_kind.contains("jobstaple")
                || feature_kind.ends_with("staple")
                || feature_kind == "staple"
            {
                if !staple.iter().any(|(_, existing)| existing == &option) {
                    staple.push((feature_name.to_owned(), option));
                }
            } else if feature_kind.contains("fold") {
                if !fold.iter().any(|(_, existing)| existing == &label) {
                    fold.push((0, label));
                }
            } else if (feature_kind.contains("saddle") || feature_kind.contains("booklet"))
                && !binding.iter().any(|(_, existing)| existing == &label)
            {
                binding.push((0, label));
            }
        }
    }
    (staple, punch, fold, binding, has_secure_release(&document))
}

fn has_secure_release(doc: &roxmltree::Document<'_>) -> bool {
    const FRAMEWORK: &str =
        "http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework";
    fn local(node: roxmltree::Node<'_, '_>) -> String {
        node.attribute("name")
            .unwrap_or("")
            .rsplit(':')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    }
    let secure = |s: &str| {
        matches!(
            s,
            "secureprint" | "privateprint" | "pintoprint" | "securejob"
        )
    };
    doc.descendants().any(|node| {
        if node.has_tag_name((FRAMEWORK, "ParameterDef")) {
            return local(node) == "jobsimplesecureprint";
        }
        if !node.has_tag_name((FRAMEWORK, "Feature")) {
            return false;
        }
        let feature = local(node);
        node.children()
            .filter(|o| o.has_tag_name((FRAMEWORK, "Option")))
            .any(|o| {
                if o.attribute("constrained")
                    .is_some_and(|c| c.rsplit(':').next() != Some("None"))
                {
                    return false;
                }
                let option = local(o);
                secure(&option)
                    || (matches!(
                        feature.as_str(),
                        "jobpasscode"
                            | "jobsecureprint"
                            | "jobsimplesecureprint"
                            | "jobpinprinting"
                            | "secureprint"
                    ) && matches!(option.as_str(), "on" | "enabled" | "true" | "pin"))
            })
    })
}

#[cfg(test)]
#[test]
fn secure_release_requires_a_job_release_capability() {
    let reports = |inner: &str| {
        let xml = format!(
            r#"<PrintCapabilities xmlns="http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework">{inner}</PrintCapabilities>"#
        );
        has_secure_release(&roxmltree::Document::parse(&xml).unwrap())
    };
    assert!(reports(
        r#"<Feature name="v:JobPasscode"><Option name="k:On" constrained="k:None"/></Feature>"#
    ));
    assert!(reports(r#"<ParameterDef name="x:JobSimpleSecurePrint"/>"#));
    assert!(reports(
        r#"<Feature name="x:JobType"><Option name="x:PrivatePrint"/></Feature>"#
    ));
    assert!(!reports(
        r#"<Feature name="v:JobPasscode"><Option name="k:On" constrained="k:DeviceSettings"/><Option name="k:Off"/></Feature>"#
    ));
    assert!(!reports(r#"<ParameterDef name="x:DocumentUserPassword"/>"#));
}

fn is_no_finish_option(option: &str) -> bool {
    let option = option.to_ascii_lowercase().replace([' ', '_', '-'], "");
    matches!(
        option.as_str(),
        "none" | "nostaple" | "nopunch" | "noholepunch" | "nofinishing"
    )
}

fn punch_position_code(position: &str) -> Option<i32> {
    let position = position.to_ascii_lowercase().replace([' ', '_', '-'], "");
    Some(match position.as_str() {
        "punch" | "holepunch" => 5,
        "punchtopleft" | "holepunchtopleft" => 70,
        "punchbottomleft" | "holepunchbottomleft" => 71,
        "punchtopright" | "holepunchtopright" => 72,
        "punchbottomright" | "holepunchbottomright" => 73,
        "punchdualleft" | "holepunchdualleft" => 74,
        "punchdualtop" | "holepunchdualtop" => 75,
        "punchdualright" | "holepunchdualright" => 76,
        "punchdualbottom" | "holepunchdualbottom" => 77,
        "punchtripleleft" | "holepunchtripleleft" => 78,
        "punchtripletop" | "holepunchtripletop" => 79,
        "punchtripleright" | "holepunchtripleright" => 80,
        "punchtriplebottom" | "holepunchtriplebottom" => 81,
        "punchquadleft" | "holepunchquadleft" => 82,
        "punchquadtop" | "holepunchquadtop" => 83,
        "punchquadright" | "holepunchquadright" => 84,
        "punchquadbottom" | "holepunchquadbottom" => 85,
        "punchmultipleleft" | "holepunchmultipleleft" => 86,
        "punchmultipletop" | "holepunchmultipletop" => 87,
        "punchmultipleright" | "holepunchmultipleright" => 88,
        "punchmultiplebottom" | "holepunchmultiplebottom" => 89,
        _ => return None,
    })
}

unsafe fn stream_bytes(stream: *mut core::ffi::c_void) -> Vec<u8> {
    let vtable = unsafe { *(stream as *const *const *const core::ffi::c_void) };
    let read: extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        u32,
        *mut u32,
    ) -> i32 = unsafe { std::mem::transmute(*vtable.add(3)) };
    let mut bytes = Vec::new();
    loop {
        let mut chunk = [0u8; 8192];
        let mut count = 0u32;
        if read(
            stream,
            chunk.as_mut_ptr().cast(),
            chunk.len() as u32,
            &mut count,
        ) < 0
            || count == 0
        {
            break;
        }
        bytes.extend_from_slice(&chunk[..count as usize]);
        if count < chunk.len() as u32 {
            break;
        }
    }
    bytes
}

fn bin_names(name: &[u16]) -> Vec<String> {
    const NAME_LENGTH: usize = 24;
    let count =
        unsafe { DeviceCapabilitiesW(name.as_ptr(), null(), DC_BINNAMES, null_mut(), null()) };
    if count <= 0 {
        return Vec::new();
    }
    let mut buffer = vec![0u16; NAME_LENGTH * count as usize];
    let count = unsafe {
        DeviceCapabilitiesW(
            name.as_ptr(),
            null(),
            DC_BINNAMES,
            buffer.as_mut_ptr(),
            null(),
        )
    };
    if count <= 0 {
        return Vec::new();
    }
    buffer
        .chunks_exact(NAME_LENGTH)
        .take(count as usize)
        .map(|name| {
            let end = name.iter().position(|&c| c == 0).unwrap_or(NAME_LENGTH);
            String::from_utf16_lossy(&name[..end])
        })
        .filter(|name| !name.trim().is_empty())
        .collect()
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
    // SAFETY: `dm` owns a valid DEVMODE buffer returned by the printer driver.
    unsafe { dm.set_orientation(false) };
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
    // SAFETY: `dm` owns a valid DEVMODE buffer returned by the printer driver.
    unsafe {
        dm.apply(options);
        dm.set_orientation(landscape);
    }
    let dm = dm
        .merged(name)
        .ok_or_else(|| format!("“{printer}” would not take the settings for this job."))?;
    let dm = if options.finishing.is_empty() {
        dm
    } else {
        print_ticket_devmode(name, &dm, &options.finishing)
            .map_err(|err| format!("Finishing on “{printer}”: {err}"))?
    };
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
    queue::status(&options.printer).map_err(|e| format!("{}: {e}", options.printer))?;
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
            dm = match job_settings(options, &name, turned) {
                Ok(settings) => settings,
                Err(err) => return abort(err),
            };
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
        let bgr = band_bgr(
            &pic,
            row0,
            rows,
            options.color,
            options.advanced.toner_saver,
            options.advanced.halftone,
        );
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
fn band_bgr(
    pic: &crate::Picture,
    row0: usize,
    rows: usize,
    color: bool,
    toner_saver: bool,
    halftone: bool,
) -> Vec<u8> {
    let w = pic.width;
    let src = &pic.rgba[row0 * w * 4..(row0 + rows) * w * 4];
    let mut out = Vec::with_capacity(src.len());
    for (index, p) in src.chunks_exact(4).enumerate() {
        // Premultiplied: composite over white.
        let white = 255 - u32::from(p[3]);
        let (mut r, mut g, mut b) = (
            (u32::from(p[0]) + white).min(255),
            (u32::from(p[1]) + white).min(255),
            (u32::from(p[2]) + white).min(255),
        );
        if toner_saver {
            r += (255 - r) / 3;
            g += (255 - g) / 3;
            b += (255 - b) / 3;
        }
        if halftone {
            let x = index % w;
            let y = row0 + index / w;
            let threshold = [
                [0u32, 8, 2, 10],
                [12, 4, 14, 6],
                [3, 11, 1, 9],
                [15, 7, 13, 5],
            ][y % 4][x % 4]
                * 16
                + 8;
            r = if r * 256 / 255 > threshold { 255 } else { 0 };
            g = if g * 256 / 255 > threshold { 255 } else { 0 };
            b = if b * 256 / 255 > threshold { 255 } else { 0 };
        }
        if color {
            out.extend([b as u8, g as u8, r as u8, 0]);
        } else {
            let y = luma(r, g, b);
            out.extend([y, y, y, 0]);
        }
    }
    out
}
