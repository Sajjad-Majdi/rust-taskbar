//! Native Windows built-in VPN profiles via RAS (`rasapi32.dll`, loaded dynamically).
//!
//! Lists configured phonebook VPN profiles and active RAS connections without spawning processes on every poll.
//! Connecting/disconnecting uses `rasdial.exe` (which honours stored Windows credentials) in `Mode::Apply` only.
//! SAFETY: `Mode::DryRun` never dials or hangs up any VPN connection.
use crate::settings::Mode;
use crate::util::*;
use serde_json::{Value, json};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{PCSTR, PCWSTR};

const ERROR_BUFFER_TOO_SMALL: u32 = 603;
const RAS_MAX_ENTRY_NAME: usize = 256;

#[repr(C)]
#[derive(Clone, Copy)]
struct RasEntryNameW {
    dw_size: u32,
    sz_entry_name: [u16; RAS_MAX_ENTRY_NAME + 1],
    dw_flags: u32,
    sz_phonebook_path: [u16; 261],
}

/// ras.h packs its structures to 4 bytes
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct RasConnW {
    dw_size: u32,
    hrasconn: isize,
    sz_entry_name: [u16; RAS_MAX_ENTRY_NAME + 1],
    sz_device_type: [u16; 17],
    sz_device_name: [u16; 129],
    sz_phonebook: [u16; 260],
    dw_sub_entry: u32,
    guid_entry: [u8; 16],
    dw_flags: u32,
    luid: [u8; 8],
    guid_correlation_id: [u8; 16],
}

type EnumEntriesFn = unsafe extern "system" fn(PCWSTR, PCWSTR, *mut RasEntryNameW, *mut u32, *mut u32) -> u32;
type EnumConnsFn = unsafe extern "system" fn(*mut RasConnW, *mut u32, *mut u32) -> u32;

struct RasApi {
    enum_entries: EnumEntriesFn,
    enum_conns: EnumConnsFn,
}

fn ras_api() -> Option<&'static RasApi> {
    static API: std::sync::OnceLock<Option<RasApi>> = std::sync::OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = LoadLibraryW(windows::core::w!("rasapi32.dll")).ok()?;
        let load = |name: &[u8]| GetProcAddress(lib, PCSTR(name.as_ptr()));
        Some(RasApi {
            enum_entries: std::mem::transmute(load(b"RasEnumEntriesW\0")?),
            enum_conns: std::mem::transmute(load(b"RasEnumConnectionsW\0")?),
        })
    })
    .as_ref()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RasProfile {
    pub name: String,
    pub connected: bool,
}

/// Active RAS connection names (empty when none are connected).
pub fn active_connections() -> Vec<String> {
    let Some(api) = ras_api() else { return vec![] };
    unsafe {
        let mut buf = vec![std::mem::zeroed::<RasConnW>(); 4];
        for e in &mut buf {
            e.dw_size = size_of::<RasConnW>() as u32;
        }
        let mut cb = (buf.len() * size_of::<RasConnW>()) as u32;
        let mut count = 0u32;
        let mut r = (api.enum_conns)(buf.as_mut_ptr(), &mut cb, &mut count);
        if r == ERROR_BUFFER_TOO_SMALL && cb > 0 {
            let need = (cb as usize).div_ceil(size_of::<RasConnW>()).min(64);
            buf = vec![std::mem::zeroed::<RasConnW>(); need];
            for e in &mut buf {
                e.dw_size = size_of::<RasConnW>() as u32;
            }
            cb = (buf.len() * size_of::<RasConnW>()) as u32;
            r = (api.enum_conns)(buf.as_mut_ptr(), &mut cb, &mut count);
        }
        if r != 0 {
            return vec![];
        }
        buf.iter().take((count as usize).min(buf.len())).map(|c| from_wide(&c.sz_entry_name)).filter(|s| !s.is_empty()).collect()
    }
}

/// Configured native Windows VPN profiles (from the user/system RAS phonebook) with live connected state.
pub fn profiles() -> Vec<RasProfile> {
    let Some(api) = ras_api() else { return vec![] };
    let active = active_connections();
    unsafe {
        let mut buf = vec![std::mem::zeroed::<RasEntryNameW>(); 8];
        for e in &mut buf {
            e.dw_size = size_of::<RasEntryNameW>() as u32;
        }
        let mut cb = (buf.len() * size_of::<RasEntryNameW>()) as u32;
        let mut count = 0u32;
        let mut r = (api.enum_entries)(PCWSTR::null(), PCWSTR::null(), buf.as_mut_ptr(), &mut cb, &mut count);
        if r == ERROR_BUFFER_TOO_SMALL && cb > 0 {
            let need = (cb as usize).div_ceil(size_of::<RasEntryNameW>()).min(64);
            buf = vec![std::mem::zeroed::<RasEntryNameW>(); need];
            for e in &mut buf {
                e.dw_size = size_of::<RasEntryNameW>() as u32;
            }
            cb = (buf.len() * size_of::<RasEntryNameW>()) as u32;
            r = (api.enum_entries)(PCWSTR::null(), PCWSTR::null(), buf.as_mut_ptr(), &mut cb, &mut count);
        }
        if r != 0 {
            return vec![];
        }
        let mut out = vec![];
        for e in buf.iter().take((count as usize).min(buf.len())) {
            let name = from_wide(&e.sz_entry_name);
            if name.is_empty() || out.iter().any(|p: &RasProfile| p.name.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let connected = active.iter().any(|a| a.eq_ignore_ascii_case(&name));
            out.push(RasProfile { name, connected });
        }
        out
    }
}

/// Build the `rasdial.exe` command arguments for connecting/disconnecting a named profile.
pub fn rasdial_args(name: &str, on: bool) -> Vec<String> {
    if on { vec![name.to_string()] } else { vec![name.to_string(), "/DISCONNECT".to_string()] }
}

/// Connect or disconnect a native Windows VPN profile.
pub fn set_profile(name: &str, on: bool, mode: Mode) -> Res<Value> {
    if name.trim().is_empty() {
        return Err("empty Windows VPN profile name".into());
    }
    let list = profiles();
    let prof = list.iter().find(|p| p.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("Windows VPN profile \"{name}\" not found"))?;
    let args = rasdial_args(&prof.name, on);
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("run rasdial.exe {}", args.join(" ")), "connected_now": prof.connected}));
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut ch = std::process::Command::new("rasdial.exe")
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("rasdial.exe: {e}"))?;
    let t0 = std::time::Instant::now();
    loop {
        if let Ok(Some(st)) = ch.try_wait() {
            if st.success() {
                return Ok(json!({"ras_vpn": prof.name, "on": on}));
            }
            return Err(format!("Windows VPN {} failed (code {})", if on { "connect" } else { "disconnect" }, st.code().unwrap_or(-1)));
        }
        if t0.elapsed().as_secs() >= 25 {
            let _ = ch.kill();
            let _ = ch.wait();
            return Err("Windows VPN timed out".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasdial_args_and_enumeration_work() {
        assert_eq!(rasdial_args("Work VPN", true), vec!["Work VPN"]);
        assert_eq!(rasdial_args("Work VPN", false), vec!["Work VPN", "/DISCONNECT"]);
        // Safe read-only enumeration on this machine (may return 0 or more profiles, must never panic)
        let list = profiles();
        if let Some(p) = list.first() {
            let r = set_profile(&p.name, !p.connected, Mode::DryRun).unwrap();
            assert_eq!(r["dry_run"], true);
        }
        assert!(set_profile("__nonexistent_rtb_vpn__", true, Mode::DryRun).is_err());
    }
}
