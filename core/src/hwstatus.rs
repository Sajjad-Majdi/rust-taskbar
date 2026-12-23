//! Small signs of the PC's state (G15): USB drives that can be taken out safely, and printers that print or are
//! stuck. Nothing here polls: the USB list is read when Windows says a device came or went (WM_DEVICECHANGE), the
//! printers when the print spooler says a job changed. Everything can take a moment: call it on a worker.
//! SAFETY: `eject` takes `Mode`; `Mode::DryRun` never touches a device.
use crate::settings::Mode;
use crate::util::*;
use serde_json::{Value, json};
use std::time::Duration;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Printing::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
use windows::core::{GUID, PCWSTR};

const GUID_DISK: GUID = GUID::from_u128(0x53f56307_b6bf_11d0_94f2_00a0c91efb8b);
const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 0x002D_1080;

/// One USB drive (a stick, a disk, a card reader) as the user knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsbDevice {
    /// the USB device's own instance id (what is ejected: all its drives go together)
    pub id: String,
    pub name: String,
    /// "E:" or "E: F:"
    pub drives: String,
}

/// The number Windows gave the disk behind an open path (a drive letter's volume and its disk have the same one).
fn disk_number(path: &str) -> Option<u32> {
    let w = wide(path);
    unsafe {
        // no read or write access asked: a sleeping disk stays asleep
        let h = CreateFileW(PCWSTR(w.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let mut out = [0u32; 3]; // device type, device number, partition
        let mut got = 0u32;
        let r = DeviceIoControl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, 0, Some(out.as_mut_ptr() as *mut _), 12, Some(&mut got), None);
        let _ = CloseHandle(h);
        // 7 = FILE_DEVICE_DISK
        (r.is_ok() && out[0] == 7).then_some(out[1])
    }
}

fn instance_id(dev: u32) -> String {
    let mut b = [0u16; 512];
    if unsafe { CM_Get_Device_IDW(dev, &mut b, 0) } == CR_SUCCESS { from_wide(&b) } else { String::new() }
}

/// The USB device a disk hangs on (its parent, or the parent above it for some disks).
fn usb_parent(dev: u32) -> Option<String> {
    let mut d = dev;
    for _ in 0..3 {
        let mut p = 0u32;
        if unsafe { CM_Get_Parent(&mut p, d, 0) } != CR_SUCCESS {
            return None;
        }
        let id = instance_id(p);
        let up = id.to_uppercase();
        if up.starts_with("USB\\") {
            return (!up.starts_with("USB\\ROOT_HUB")).then_some(id);
        }
        d = p;
    }
    None
}

fn friendly(dev: u32) -> String {
    for key in [DEVPKEY_Device_FriendlyName, DEVPKEY_Device_DeviceDesc] {
        let mut ty = DEVPROPTYPE::default();
        let mut b = [0u16; 256];
        let mut n = size_of_val(&b) as u32;
        let r = unsafe { CM_Get_DevNode_PropertyW(dev, &key, &mut ty, Some(b.as_mut_ptr() as *mut u8), &mut n, 0) };
        let s = from_wide(&b);
        if r == CR_SUCCESS && !s.trim().is_empty() {
            return s.trim().to_string();
        }
    }
    String::new()
}

/// "Kingston DataTraveler 3.0 USB Device" -> "Kingston DataTraveler 3.0"
fn short_name(s: &str) -> String {
    let t = s.trim();
    let t = t.strip_suffix("USB Device").unwrap_or(t).trim();
    if t.is_empty() { "USB drive".into() } else { t.to_string() }
}

/// The USB drives with a letter that are plugged in now.
pub fn usb_devices() -> Vec<UsbDevice> {
    let mut out: Vec<UsbDevice> = vec![];
    let mut disks: Vec<(u32, String, String)> = vec![]; // (disk number, usb id, name)
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(Some(&GUID_DISK), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) else { return out };
        for i in 0..64 {
            let mut ifd = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &GUID_DISK, i, &mut ifd).is_err() {
                break;
            }
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &ifd, None, 0, Some(&mut need), None);
            if need < 8 || need > 4096 {
                continue;
            }
            // u64: the structure wants its own alignment
            let mut buf = vec![0u64; (need as usize).div_ceil(8) + 1];
            let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*det).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut dd = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiGetDeviceInterfaceDetailW(set, &ifd, Some(det), need, None, Some(&mut dd)).is_err() {
                continue;
            }
            let Some(usb) = usb_parent(dd.DevInst) else { continue };
            let p = std::ptr::addr_of!((*det).DevicePath) as *const u16;
            let chars = (need as usize - 4) / 2;
            let path = from_wide(std::slice::from_raw_parts(p, chars));
            if let Some(n) = disk_number(&path) {
                disks.push((n, usb, short_name(&friendly(dd.DevInst))));
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    if disks.is_empty() {
        return out;
    }
    let mask = unsafe { GetLogicalDrives() };
    for k in 0..26u32 {
        if mask & (1 << k) == 0 {
            continue;
        }
        let letter = (b'A' + k as u8) as char;
        let root = wide(&format!("{letter}:\\"));
        // 2 = removable, 3 = fixed (a USB disk counts as fixed); never a network drive, which can hang
        if !matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3) {
            continue;
        }
        let Some(n) = disk_number(&format!(r"\\.\{letter}:")) else { continue };
        let Some((_, usb, name)) = disks.iter().find(|d| d.0 == n) else { continue };
        match out.iter_mut().find(|d| d.id == *usb) {
            Some(d) => d.drives = format!("{} {letter}:", d.drives),
            None => out.push(UsbDevice { id: usb.clone(), name: name.clone(), drives: format!("{letter}:") }),
        }
    }
    out
}

/// Take a USB drive out safely: Windows writes what waits and lets go of it. An error in plain words when a program
/// still uses it.
pub fn eject(id: &str, mode: Mode) -> Res<Value> {
    let d = usb_devices().into_iter().find(|d| d.id.eq_ignore_ascii_case(id)).ok_or("this drive is not there any more")?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("eject {} ({})", d.name, d.drives)}));
    }
    let w = wide(&d.id);
    unsafe {
        let mut dev = 0u32;
        if CM_Locate_DevNodeW(&mut dev, PCWSTR(w.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
            return Err("this drive is not there any more".into());
        }
        let mut veto = PNP_VETO_TYPE::default();
        let mut by = [0u16; 260];
        // a program that just closed its file needs a moment: three tries
        for k in 0..3 {
            if k > 0 {
                std::thread::sleep(Duration::from_millis(400));
            }
            if CM_Request_Device_EjectW(dev, Some(&mut veto), Some(&mut by), 0) == CR_SUCCESS {
                return Ok(json!({"ejected": d.name}));
            }
        }
        crate::taskbar::log(&format!("eject {}: refused, veto {} by {}", d.name, veto.0, from_wide(&by)));
    }
    Err(format!("{} is in use. Close its files and try again", d.name))
}

/// A printer with something in its queue.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrintQueue {
    pub name: String,
    pub jobs: u32,
    /// it needs the user: no paper, a jam, offline, an error
    pub stuck: bool,
}

/// The PC's own printers that have a job now.
pub fn print_queues() -> Vec<PrintQueue> {
    unsafe {
        let (mut need, mut n) = (0u32, 0u32);
        let _ = EnumPrintersW(PRINTER_ENUM_LOCAL, PCWSTR::null(), 2, None, &mut need, &mut n);
        if need == 0 || need > 1 << 22 {
            return vec![];
        }
        // u64: the structures inside want their own alignment
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, need as usize);
        if EnumPrintersW(PRINTER_ENUM_LOCAL, PCWSTR::null(), 2, Some(bytes), &mut need, &mut n).is_err() {
            return vec![];
        }
        let max_items = (buf.len() * 8) / std::mem::size_of::<PRINTER_INFO_2W>();
        let items = std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_2W, (n as usize).min(max_items));
        items
            .iter()
            .filter(|p| p.cJobs > 0)
            .map(|p| PrintQueue { name: p.pPrinterName.to_string().unwrap_or_default(), jobs: p.cJobs, stuck: is_stuck(p.Status) })
            .collect()
    }
}

/// PRINTER_STATUS_* bits that wait for the user: paused, error, jam, no paper, manual feed, paper problem, offline,
/// not available, no toner, user intervention, door open.
fn is_stuck(status: u32) -> bool {
    status & (0x1 | 0x2 | 0x8 | 0x10 | 0x20 | 0x40 | 0x80 | 0x1000 | 0x40000 | 0x100000 | 0x400000) != 0
}

/// Tell `notify` the queues whenever they change (from its own thread, which sleeps in between). A stopped spooler
/// is asked again every five minutes.
pub fn watch_printers(notify: impl Fn(Vec<PrintQueue>) + Send + 'static) {
    let _ = std::thread::Builder::new().name("print-watch".into()).spawn(move || {
        let mut last: Vec<PrintQueue> = vec![];
        let mut tell = |now: Vec<PrintQueue>| {
            if now != last {
                last = now.clone();
                notify(now);
            }
        };
        loop {
            unsafe {
                let mut server = PRINTER_HANDLE::default();
                if OpenPrinterW(PCWSTR::null(), &mut server, None).is_ok() {
                    // PRINTER_CHANGE_JOB
                    let h = FindFirstPrinterChangeNotification(server, 0xFF00, 0, None);
                    if !h.is_invalid() && !h.0.is_null() {
                        loop {
                            let q = print_queues();
                            // while something prints the printer's own state is looked at too (paper, jam: no event)
                            let wait = if q.is_empty() { INFINITE } else { 3000 };
                            tell(q);
                            let r = WaitForSingleObject(h, wait);
                            if r == WAIT_FAILED {
                                break;
                            }
                            if r == WAIT_OBJECT_0 {
                                let mut why = 0u32;
                                if !FindNextPrinterChangeNotification(HANDLE(h.0), Some(&mut why), None, None).as_bool() {
                                    break;
                                }
                                // a burst of changes is one
                                std::thread::sleep(Duration::from_millis(300));
                            }
                        }
                        let _ = FindClosePrinterChangeNotification(HANDLE(h.0));
                    }
                    let _ = ClosePrinter(server);
                }
            }
            tell(vec![]);
            std::thread::sleep(Duration::from_secs(300));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_states() {
        assert_eq!(short_name("Kingston DataTraveler 3.0 USB Device"), "Kingston DataTraveler 3.0");
        assert_eq!(short_name("USB Device"), "USB drive");
        assert!(is_stuck(0x8));
        assert!(!is_stuck(0x400)); // printing
        assert!(eject("USB\\NOTHING\\1", Mode::DryRun).is_err());
    }
}
