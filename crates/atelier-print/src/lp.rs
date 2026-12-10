//! Printing through CUPS's `lp`, on Linux and macOS: the PDF goes to the
//! printer as it is, with the choices as `lp` options.
#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

use crate::{
    Capabilities, Duplex, Options, Order, Orientation, Paper, Printer, Sizing, Source, ranges,
};

#[repr(C)]
struct CupsDest {
    name: *const c_char,
    instance: *const c_char,
    num_options: c_int,
    options: *mut c_void,
}

unsafe extern "C" {
    fn cupsGetNamedDest(
        http: *mut c_void,
        name: *const c_char,
        instance: *const c_char,
    ) -> *mut CupsDest;
    fn cupsCopyDestInfo(http: *mut c_void, dest: *mut CupsDest) -> *mut c_void;
    fn cupsFindDestSupported(
        http: *mut c_void,
        dest: *mut CupsDest,
        info: *mut c_void,
        name: *const c_char,
    ) -> *mut c_void;
    fn cupsGetOption(
        name: *const c_char,
        num_options: c_int,
        options: *const c_void,
    ) -> *const c_char;
    fn ippGetCount(attr: *mut c_void) -> c_int;
    fn ippGetInteger(attr: *mut c_void, index: c_int) -> c_int;
    fn cupsFreeDestInfo(info: *mut c_void);
    fn cupsFreeDests(num_dests: c_int, dests: *mut CupsDest);
}

#[link(name = "cups")]
unsafe extern "C" {}

pub fn printers() -> Vec<Printer> {
    let default = Command::new("lpstat")
        .arg("-d")
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_once(':')
                .map(|(_, n)| n.trim().to_string())
        })
        .unwrap_or_default();
    Command::new("lpstat")
        .arg("-e")
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(|n| Printer {
                    name: n.to_string(),
                    default: n == default,
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn paper(_printer: &str) -> Option<Paper> {
    None
}

pub fn queue_status(printer: &str) -> Result<String, String> {
    let name = CString::new(printer).map_err(|_| "Invalid queue name")?;
    unsafe {
        let dest = cupsGetNamedDest(std::ptr::null_mut(), name.as_ptr(), std::ptr::null());
        if dest.is_null() {
            return Err("CUPS could not open the queue".into());
        }
        let option = |key: &CStr| {
            let p = cupsGetOption(key.as_ptr(), (*dest).num_options, (*dest).options);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        let accepting = option(c"printer-is-accepting-jobs");
        let state = option(c"printer-state");
        let reasons = option(c"printer-state-reasons");
        cupsFreeDests(1, dest);
        if accepting.eq_ignore_ascii_case("false") {
            return Err("Queue is rejecting jobs".into());
        }
        if let Some(reason) = reasons.split(',').map(str::trim).find(|r| {
            r.ends_with("-error")
                || matches!(
                    *r,
                    "offline"
                        | "paused"
                        | "media-jam"
                        | "media-empty"
                        | "door-open"
                        | "toner-empty"
                        | "shutdown"
                )
        }) {
            return Err(reason.replace('-', " "));
        }
        match state.as_str() {
            "3" | "4" => Ok("CUPS reports ready".into()),
            "5" => Err("Queue stopped".into()),
            _ => Err("CUPS could not verify queue status".into()),
        }
    }
}

/// Reads the standard CUPS option catalogue for finishing and media-source
/// capabilities, retaining unknown IPP enum values as selectable options.
pub fn capabilities(printer: &str) -> Capabilities {
    let mut capabilities = cups_capabilities(printer);
    let output = Command::new("lpoptions")
        .args(["-p", printer, "-l"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
    let Some(output) = output else {
        return capabilities;
    };
    for line in output.lines() {
        let Some((raw_name, raw_values)) = line.split_once(':') else {
            continue;
        };
        let name = raw_name.to_ascii_lowercase();
        let values = raw_values.to_ascii_lowercase();
        let has_real_value = |words: &[&str]| {
            words.iter().any(|word| {
                values
                    .split_whitespace()
                    .any(|value| value.contains(word) && !value.contains("none"))
            })
        };
        if name.contains("staple") {
            capabilities.stapling = Some(has_real_value(&["staple"]));
            capabilities.staple_positions.extend(
                raw_values
                    .split_whitespace()
                    .map(|value| value.trim_start_matches('*').to_string())
                    .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("none")),
            );
        }
        if name.contains("punch") {
            capabilities.punching = Some(has_real_value(&["punch"]));
        }
        if name.contains("duplex") || name.contains("sides") {
            capabilities.duplex = Some(!values.contains("one-sided") && !values.contains("none"));
        }
        if name.contains("colormodel") || name.contains("color") {
            capabilities.color = Some(
                !values.contains("gray") || values.contains("rgb") || values.contains("color"),
            );
        }
        if ["inputslot", "mediasource", "tray", "bin"]
            .iter()
            .any(|key| name.contains(key))
        {
            capabilities.trays.extend(
                raw_values
                    .split_whitespace()
                    .map(|value| value.trim_start_matches('*').to_string())
                    .filter(|value| !value.is_empty()),
            );
        }
    }
    capabilities.trays.sort();
    capabilities.trays.dedup();
    capabilities.staple_positions.sort();
    capabilities.staple_positions.dedup();
    capabilities
}

const STANDARD_FINISHINGS: &[(i32, &str)] = &[
    (6, "Cover"),
    (7, "Bind"),
    (4, "Staple"),
    (20, "Staple top-left"),
    (21, "Staple bottom-left"),
    (22, "Staple top-right"),
    (23, "Staple bottom-right"),
    (24, "Dual staple left"),
    (25, "Dual staple top"),
    (26, "Dual staple right"),
    (27, "Dual staple bottom"),
    (28, "Triple staple left"),
    (29, "Triple staple top"),
    (30, "Triple staple right"),
    (31, "Triple staple bottom"),
    (5, "Punch"),
    (70, "Punch top-left"),
    (71, "Punch bottom-left"),
    (72, "Punch top-right"),
    (73, "Punch bottom-right"),
    (74, "Two-hole punch left"),
    (75, "Two-hole punch top"),
    (76, "Two-hole punch right"),
    (77, "Two-hole punch bottom"),
    (78, "Three-hole punch left"),
    (79, "Three-hole punch top"),
    (80, "Three-hole punch right"),
    (81, "Three-hole punch bottom"),
    (82, "Four-hole punch left"),
    (83, "Four-hole punch top"),
    (84, "Four-hole punch right"),
    (85, "Four-hole punch bottom"),
    (86, "Multi-hole punch left"),
    (87, "Multi-hole punch top"),
    (88, "Multi-hole punch right"),
    (89, "Multi-hole punch bottom"),
    (8, "Saddle stitch"),
    (9, "Edge stitch"),
    (10, "Fold"),
    (11, "Trim"),
    (12, "Bale"),
    (13, "Booklet maker"),
    (14, "Jog offset"),
    (15, "Coat"),
    (16, "Laminate"),
    (50, "Bind left"),
    (51, "Bind top"),
    (52, "Bind right"),
    (53, "Bind bottom"),
    (90, "Accordion fold"),
    (91, "Double-gate fold"),
    (92, "Gate fold"),
    (93, "Half fold"),
    (94, "Half Z fold"),
    (95, "Engineering Z fold"),
    (96, "Letter fold"),
    (97, "Parallel fold"),
    (98, "Poster fold"),
    (99, "Roll fold"),
    (100, "Z fold"),
];

fn cups_capabilities(printer: &str) -> Capabilities {
    let Ok(name) = CString::new(printer) else {
        return Capabilities::default();
    };
    let finishings = CString::new("finishings").expect("literal has no NUL");
    // CUPS owns the destination and capability objects; both are released
    // before returning. A missing CUPS library or destination is a normal
    // condition on systems using a non-CUPS print service.
    unsafe {
        let dest = cupsGetNamedDest(std::ptr::null_mut(), name.as_ptr(), std::ptr::null());
        if dest.is_null() {
            return Capabilities::default();
        }
        let info = cupsCopyDestInfo(std::ptr::null_mut(), dest);
        let attr = if info.is_null() {
            std::ptr::null_mut()
        } else {
            cupsFindDestSupported(std::ptr::null_mut(), dest, info, finishings.as_ptr())
        };
        let mut result = Capabilities::default();
        if !info.is_null() {
            let pin =
                cupsFindDestSupported(std::ptr::null_mut(), dest, info, c"job-password".as_ptr());
            result.secure_release =
                !pin.is_null() && ippGetCount(pin) > 0 && ippGetInteger(pin, 0) > 0;
        }
        if !attr.is_null() {
            let count = ippGetCount(attr);
            for index in 0..count {
                let code = ippGetInteger(attr, index);
                if let Some((_, label)) =
                    STANDARD_FINISHINGS.iter().find(|(value, _)| *value == code)
                {
                    let label = (*label).to_string();
                    if label.to_ascii_lowercase().contains("punch") {
                        result.punch_finishings.push((code, label));
                    } else if label.to_ascii_lowercase().contains("fold") {
                        result.fold_finishings.push((code, label));
                    } else if label.to_ascii_lowercase().contains("stitch")
                        || label.to_ascii_lowercase().contains("bind")
                        || label.to_ascii_lowercase().contains("saddle")
                        || label.to_ascii_lowercase().contains("booklet")
                    {
                        result.binding_finishings.push((code, label));
                    } else if matches!(code, 4 | 20..=31)
                        || label.to_ascii_lowercase().contains("staple")
                    {
                        result.staple_finishings.push((code, label.clone()));
                        result.staple_positions.push(label);
                    } else if code != 3 {
                        result.other_finishings.push((code, label));
                    }
                } else if code != 3 {
                    result
                        .other_finishings
                        .push((code, format!("IPP finishing {code}")));
                }
            }
            result.stapling = Some(!result.staple_finishings.is_empty());
            result.punching = Some(!result.punch_finishings.is_empty());
        }
        if !info.is_null() {
            cupsFreeDestInfo(info);
        }
        cupsFreeDests(1, dest);
        result
    }
}

/// The `lp` arguments for a job, before the file name.
pub fn args(options: &Options, title: &str) -> Vec<String> {
    let mut a = vec![
        "-d".to_string(),
        options.printer.clone(),
        "-t".into(),
        title.into(),
        "-n".into(),
        options.copies.max(1).to_string(),
        "-P".into(),
        ranges(&options.pages),
    ];
    let mut opt = |o: &str| {
        a.push("-o".into());
        a.push(o.into());
    };
    if options.copies > 1 {
        opt(if adv_copies_per_page(options) {
            "collate=false"
        } else if options.collate {
            "collate=true"
        } else {
            "collate=false"
        });
    }
    match options.orientation {
        Orientation::Auto => {}
        Orientation::Portrait => opt("orientation-requested=3"),
        Orientation::Landscape => opt("orientation-requested=4"),
    }
    // Colour is asked for outright, not left to the queue's default,
    // which is often black and white.
    if options.color {
        opt("print-color-mode=color");
        opt("ColorModel=RGB");
    } else {
        opt("print-color-mode=monochrome");
        opt("ColorModel=Gray");
    }
    if let Some(tray) = &options.tray {
        opt(&format!("media-source={tray}"));
    }
    match options.sizing {
        Sizing::Fit => opt("print-scaling=fit"),
        Sizing::Actual => opt("print-scaling=none"),
        Sizing::Shrink => opt("print-scaling=auto"),
        Sizing::Custom(p) => {
            opt("print-scaling=none");
            opt(&format!("scaling={}", p.round() as i64));
        }
    }
    opt(match options.duplex {
        Duplex::Off => "sides=one-sided",
        Duplex::Auto => "sides=two-sided-long-edge",
        Duplex::LongEdge => "sides=two-sided-long-edge",
        Duplex::ShortEdge => "sides=two-sided-short-edge",
    });
    if !options.finishing.is_empty() {
        let values = options
            .finishing
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        opt(&format!("finishings={values}"));
    }
    // CUPS puts several pages on a side itself, in the same orders.
    let adv = &options.advanced;
    if adv.per_sheet > 1 {
        opt(&format!("number-up={}", adv.per_sheet));
        opt(match adv.order {
            Order::Across => "number-up-layout=lrtb",
            Order::AcrossBack => "number-up-layout=rltb",
            Order::Down => "number-up-layout=tblr",
            Order::DownBack => "number-up-layout=tbrl",
        });
        if adv.borders {
            opt("page-border=single");
        }
    }
    if adv.reverse {
        opt("outputorder=reverse");
    }
    if adv.toner_saver {
        opt("print-quality=draft");
    }
    a
}

fn adv_copies_per_page(options: &Options) -> bool {
    options.advanced.copies_per_page && options.advanced.per_sheet > 1
}

pub fn print(
    options: &Options,
    title: &str,
    source: &dyn Source,
    progress: &dyn Fn(usize, usize),
    _cancel: &AtomicBool,
) -> Result<(), String> {
    let total = options.pages.len() * options.copies.max(1) as usize;
    progress(0, total);
    // The file goes in on standard input, so nothing is left on disk.
    let mut child = Command::new("lp")
        .args(args(options, title))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start lp: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(source.pdf())
            .map_err(|e| format!("Could not send the file to lp: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "The printer refused the job: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    progress(total, total);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_lp_options() {
        let o = Options {
            printer: "Office".into(),
            copies: 2,
            collate: false,
            orientation: Orientation::Landscape,
            color: false,
            sizing: Sizing::Custom(80.0),
            duplex: Duplex::LongEdge,
            tray: None,
            finishing: vec![20, 78],
            pages: vec![0, 1, 2, 5],
            advanced: crate::Advanced::default(),
        };
        let a = args(&o, "Report").join(" ");
        assert_eq!(
            a,
            "-d Office -t Report -n 2 -P 1-3,6 -o collate=false -o orientation-requested=4 \
             -o print-color-mode=monochrome -o ColorModel=Gray -o print-scaling=none \
             -o scaling=80 -o sides=two-sided-long-edge -o finishings=20,78"
        );
        let mut o = o;
        o.color = true;
        o.advanced.per_sheet = 4;
        o.advanced.order = Order::Down;
        o.advanced.borders = true;
        o.advanced.reverse = true;
        let a = args(&o, "Report").join(" ");
        assert!(a.contains("-o print-color-mode=color -o ColorModel=RGB"));
        assert!(a.ends_with(
            "-o number-up=4 -o number-up-layout=tblr -o page-border=single -o outputorder=reverse"
        ));
    }
}
