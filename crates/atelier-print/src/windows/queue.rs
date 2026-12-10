use std::net::{TcpStream, ToSocketAddrs};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
};
use windows_sys::Win32::Devices::Properties::DEVPROP_TYPE_STRING;
use windows_sys::Win32::Foundation::DEVPROPKEY;
use windows_sys::Win32::Graphics::Printing::*;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};

use super::{Handle, from_wide, wide};

fn blocking_fault(status: u32, attributes: u32) -> Option<&'static str> {
    if attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0 {
        return Some("Queue is set to work offline");
    }
    [
        (PRINTER_STATUS_PAUSED, "Queue paused"),
        (
            PRINTER_STATUS_OFFLINE | PRINTER_STATUS_SERVER_OFFLINE,
            "Offline",
        ),
        (PRINTER_STATUS_PENDING_DELETION, "Queue being removed"),
        (
            PRINTER_STATUS_NOT_AVAILABLE | PRINTER_STATUS_SERVER_UNKNOWN,
            "Queue unavailable",
        ),
        (PRINTER_STATUS_PAPER_JAM, "Paper jam"),
        (PRINTER_STATUS_PAPER_OUT, "Out of paper"),
        (
            PRINTER_STATUS_PAPER_PROBLEM | PRINTER_STATUS_MANUAL_FEED,
            "Paper needs attention",
        ),
        (PRINTER_STATUS_DOOR_OPEN, "Door open"),
        (PRINTER_STATUS_NO_TONER, "Out of toner"),
        (PRINTER_STATUS_OUTPUT_BIN_FULL, "Output bin full"),
        (
            PRINTER_STATUS_OUT_OF_MEMORY | PRINTER_STATUS_PAGE_PUNT,
            "Printer cannot process pages",
        ),
        (PRINTER_STATUS_USER_INTERVENTION, "Printer needs attention"),
        (
            PRINTER_STATUS_DRIVER_UPDATE_NEEDED,
            "Driver update required",
        ),
        (PRINTER_STATUS_ERROR, "Printer error"),
    ]
    .into_iter()
    .find(|(mask, _)| status & mask != 0)
    .map(|(_, reason)| reason)
}

/// Only Standard TCP/IP Port Monitor entries describe a direct RAW/LPR
/// socket. Port names themselves are arbitrary, including on IPP queues.
fn tcp_endpoint(port: &str) -> Option<(String, u16)> {
    let key = wide(&format!(
        r"SYSTEM\CurrentControlSet\Control\Print\Monitors\Standard TCP/IP Port\Ports\{port}"
    ));
    let number = |field: &str| {
        let mut value = 0u32;
        let mut size = 4u32;
        let code = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                wide(field).as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut value as *mut u32).cast(),
                &mut size,
            )
        };
        (code == 0).then_some(value)
    };
    let socket = match number("Protocol")? {
        1 => u16::try_from(number("PortNumber")?).ok()?,
        2 => 515,
        _ => return None,
    };
    let host = registry_text(&key, "HostName").or_else(|| registry_text(&key, "IPAddress"))?;
    Some((host, socket))
}

fn registry_text(key: &[u16], field: &str) -> Option<String> {
    let mut value = [0u16; 512];
    let mut size = std::mem::size_of_val(&value) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            wide(field).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (code == 0 && value[0] != 0).then(|| {
        String::from_utf16_lossy(
            &value[..value.iter().position(|v| *v == 0).unwrap_or(value.len())],
        )
    })
}

fn ipp_endpoint(port: &str) -> Option<(String, u16)> {
    let key = wide(&format!(
        r"SYSTEM\CurrentControlSet\Control\Print\Monitors\WSD Port\Ports\{port}"
    ));
    let uuid = registry_text(&key, "Printer UUID")?;
    let id = wide(&format!(r"SWD\IPP\{uuid}"));
    let mut dev = 0;
    if unsafe { CM_Locate_DevNodeW(&mut dev, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } != 0 {
        return None;
    }
    // PKEY_PNPX_RemoteAddress from functiondiscoverykeys.h.
    let remote = DEVPROPKEY {
        fmtid: windows_sys::core::GUID::from_u128(0x656a3bb3_ecc0_43fd_8477_4ae0404a96cd),
        pid: 0x1006,
    };
    let mut uri = [0u16; 2048];
    let mut size = std::mem::size_of_val(&uri) as u32;
    let mut kind = 0;
    if unsafe {
        CM_Get_DevNode_PropertyW(
            dev,
            &remote,
            &mut kind,
            uri.as_mut_ptr().cast(),
            &mut size,
            0,
        )
    } != 0
        || kind != DEVPROP_TYPE_STRING
    {
        return None;
    }
    let end = uri.iter().position(|v| *v == 0)?;
    ipp_authority(&String::from_utf16_lossy(&uri[..end]))
}

fn ipp_authority(uri: &str) -> Option<(String, u16)> {
    let (scheme, rest) = uri.split_once("://")?;
    let default_port = match scheme.to_ascii_lowercase().as_str() {
        "ipp" | "ipps" => 631,
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    let (host, suffix) = if let Some(ipv6) = authority.strip_prefix('[') {
        ipv6.split_once(']')?
    } else {
        authority.split_at(authority.find(':').unwrap_or(authority.len()))
    };
    let port = if suffix.is_empty() {
        default_port
    } else {
        suffix.strip_prefix(':')?.parse().ok()?
    };
    (!host.is_empty() && port != 0).then(|| (host.to_owned(), port))
}

pub(crate) fn status(printer: &str) -> Result<String, String> {
    let mut handle = PRINTER_HANDLE::default();
    let options = PRINTER_OPTIONSW {
        cbSize: std::mem::size_of::<PRINTER_OPTIONSW>() as u32,
        dwFlags: PRINTER_OPTION_NO_CACHE as u32,
    };
    if unsafe { OpenPrinter2W(wide(printer).as_ptr(), &mut handle, null(), &options) } == 0 {
        return Err(format!(
            "Could not open queue ({})",
            std::io::Error::last_os_error()
        ));
    }
    let handle = Handle(handle);
    let mut size = 0;
    unsafe { GetPrinterW(handle.0, 2, null_mut(), 0, &mut size) };
    let mut info = vec![0u64; (size as usize).div_ceil(8)];
    if size == 0
        || unsafe { GetPrinterW(handle.0, 2, info.as_mut_ptr().cast(), size, &mut size) } == 0
    {
        return Err("Could not read queue status".into());
    }
    // The spooler returned an aligned PRINTER_INFO_2W and its strings in info.
    let queue = unsafe { &*info.as_ptr().cast::<PRINTER_INFO_2W>() };
    if let Some(reason) = blocking_fault(queue.Status, queue.Attributes) {
        return Err(reason.into());
    }
    let port = unsafe { from_wide(queue.pPortName) };
    if queue.Attributes & PRINTER_ATTRIBUTE_NETWORK == 0
        && !port.is_empty()
        && !port.contains(['\\', ','])
        && let Some((host, socket)) = tcp_endpoint(&port).or_else(|| ipp_endpoint(&port))
    {
        let addresses = (host.as_str(), socket)
            .to_socket_addrs()
            .map_err(|_| format!("Cannot resolve {host}"))?;
        if !addresses
            .into_iter()
            .any(|a| TcpStream::connect_timeout(&a, Duration::from_secs(2)).is_ok())
        {
            return Err(format!("Cannot reach {host} on port {socket}"));
        }
        return Ok(format!("Queue ready · {host}:{socket} reachable"));
    }
    Ok("Spooler reports ready".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_faults_even_when_busy() {
        assert!(blocking_fault(PRINTER_STATUS_BUSY | PRINTER_STATUS_TONER_LOW, 0).is_none());
        assert!(blocking_fault(PRINTER_STATUS_PRINTING | PRINTER_STATUS_PAPER_JAM, 0).is_some());
        assert!(blocking_fault(0, PRINTER_ATTRIBUTE_WORK_OFFLINE).is_some());
    }

    #[test]
    fn uses_the_port_in_the_device_uri() {
        assert_eq!(
            ipp_authority("ipps://printer:443/ipp/print"),
            Some(("printer".into(), 443))
        );
        assert_eq!(
            ipp_authority("ipp://[::1]/ipp/print"),
            Some(("::1".into(), 631))
        );
        assert!(ipp_authority("ipp://user@printer/ipp").is_none());
    }

    #[test]
    #[ignore = "queries installed queues and their configured endpoints"]
    fn inspect_installed_queues() {
        for printer in super::super::printers() {
            let status = status(&printer.name);
            let caps = super::super::capabilities(&printer.name);
            let render = super::super::paper(&printer.name).is_some();
            println!(
                "{} | {status:?} | driver opens: {render} | secure release: {}",
                printer.name, caps.secure_release
            );
        }
    }
}
