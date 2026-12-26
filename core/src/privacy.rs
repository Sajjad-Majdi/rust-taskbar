//! Which programs use the microphone or the camera right now (Smooth's indicator, 2026-12-26). Windows writes it
//! under CapabilityAccessManager: each program that asked has a key with LastUsedTimeStart and LastUsedTimeStop, and
//! while it uses the device the stop time is 0. Only the registry is read; no device is opened. Cheap (a few
//! keys): a worker reads it every 2 seconds.
use crate::startmenu::reg::{HKCU, HKLM, Key};

/// The devices: what the registry calls them.
pub const MIC: &str = "microphone";
pub const CAM: &str = "webcam";

/// A program's name from its key: a packaged app's family name ("Microsoft.WindowsCamera_8wekyb3d8bbwe"), or a
/// desktop program's path with '#' for '\\' ("C:#Program Files#Zoom#bin#Zoom.exe").
pub fn app_name(key: &str, packaged: bool) -> String {
    if packaged {
        let fam = key.split('_').next().unwrap_or(key);
        return fam.rsplit('.').next().filter(|s| !s.is_empty()).unwrap_or(fam).to_string();
    }
    let file = key.rsplit('#').next().unwrap_or(key);
    let stem = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
    stem.to_string()
}

/// In use: it started and has not stopped.
pub fn using(start: u64, stop: u64) -> bool {
    start != 0 && stop == 0
}

fn qword(k: &Key, name: &str) -> u64 {
    use windows::Win32::System::Registry::*;
    let n = crate::util::wide(name);
    let mut v = 0u64;
    let mut size = 8u32;
    let r = unsafe { RegGetValueW(k.raw(), windows::core::PCWSTR::null(), windows::core::PCWSTR(n.as_ptr()), RRF_RT_REG_QWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut size)) };
    if r.is_ok() { v } else { 0 }
}

/// The programs that use `device` now, by name, sorted, each once.
pub fn in_use(device: &str) -> Vec<String> {
    let base = format!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{device}");
    let mut out = vec![];
    for root in [HKCU, HKLM] {
        let Some(k) = Key::open(root, &base) else { continue };
        for name in k.keys() {
            if name == "NonPackaged" {
                let Some(np) = k.sub("NonPackaged") else { continue };
                for p in np.keys() {
                    if let Some(a) = np.sub(&p)
                        && using(qword(&a, "LastUsedTimeStart"), qword(&a, "LastUsedTimeStop"))
                    {
                        out.push(app_name(&p, false));
                    }
                }
            } else if let Some(a) = k.sub(&name)
                && using(qword(&a, "LastUsedTimeStart"), qword(&a, "LastUsedTimeStop"))
            {
                out.push(app_name(&name, true));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_the_rule() {
        assert_eq!(app_name(r"C:#Program Files#Zoom#bin#Zoom.exe", false), "Zoom");
        assert_eq!(app_name("Microsoft.WindowsCamera_8wekyb3d8bbwe", true), "WindowsCamera");
        assert_eq!(app_name("Telegram", false), "Telegram");
        assert!(using(133_000_000_000_000_000, 0));
        assert!(!using(133_000_000_000_000_000, 133_000_000_000_000_500));
        assert!(!using(0, 0));
    }
}
