//! Do Not Disturb / Focus Assist (G11): read and toggle Windows Quiet Hours / Do Not Disturb via WNF
//! (`ntdll.dll`: `NtQueryWnfStateData` / `NtUpdateWnfStateData` on `WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED`).
//!
//! Sub-microsecond kernel query (zero idle overhead); gracefully returns `None` / `Err` if WNF is unavailable.
//! SAFETY: `set()` takes `Mode`; `Mode::DryRun` never modifies Windows' Focus Assist state.
use crate::settings::Mode;
use crate::util::Res;
use serde_json::{Value, json};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::PCSTR;

/// `WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED` (`{0xA3BF1C75, 0x0D83063E}`)
const WNF_QUIET_HOURS: [u32; 2] = [0xA3BF_1C75, 0x0D83_063E];

type NtQueryWnfFn = unsafe extern "system" fn(
    state_name: *const [u32; 2],
    type_id: *const core::ffi::c_void,
    explicit_scope: *const core::ffi::c_void,
    change_stamp: *mut u32,
    buffer: *mut core::ffi::c_void,
    buffer_size: *mut u32,
) -> i32;

type NtUpdateWnfFn = unsafe extern "system" fn(
    state_name: *const [u32; 2],
    buffer: *const core::ffi::c_void,
    length: u32,
    type_id: *const core::ffi::c_void,
    explicit_scope: *const core::ffi::c_void,
    matching_change_stamp: u32,
    check_stamp: u32,
) -> i32;

struct WnfApi {
    query: NtQueryWnfFn,
    update: NtUpdateWnfFn,
}

fn wnf_api() -> Option<&'static WnfApi> {
    static API: std::sync::OnceLock<Option<WnfApi>> = std::sync::OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = LoadLibraryW(windows::core::w!("ntdll.dll")).ok()?;
        let q = GetProcAddress(lib, PCSTR(b"NtQueryWnfStateData\0".as_ptr()))?;
        let u = GetProcAddress(lib, PCSTR(b"NtUpdateWnfStateData\0".as_ptr()))?;
        Some(WnfApi { query: std::mem::transmute(q), update: std::mem::transmute(u) })
    })
    .as_ref()
}

/// Read the raw Windows Focus Assist / Do Not Disturb profile: `0` = Off, `1` = Priority only (DND), `2` = Alarms only.
pub fn profile() -> Option<u8> {
    let api = wnf_api()?;
    let mut stamp = 0u32;
    let mut val = 0u32;
    let mut sz = size_of::<u32>() as u32;
    let st = unsafe { (api.query)(&WNF_QUIET_HOURS, std::ptr::null(), std::ptr::null(), &mut stamp, &mut val as *mut u32 as *mut _, &mut sz) };
    if st < 0 {
        return None;
    }
    if sz == 0 {
        return Some(0);
    }
    Some((val & 0xFF) as u8)
}

/// Whether Windows Do Not Disturb / Focus Assist is currently active (`profile() > 0`).
pub fn is_on() -> Option<bool> {
    profile().map(|p| p > 0)
}

/// Enable or disable Do Not Disturb (switches between profile 0 = Off and 1 = Priority only / DND).
pub fn set(on: bool, mode: Mode) -> Res<Value> {
    let cur = is_on().ok_or("Do not disturb state is not available")?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("turn do not disturb {} (now {})", if on { "on" } else { "off" }, if cur { "on" } else { "off" })}));
    }
    let api = wnf_api().ok_or("WNF not available")?;
    let val: u32 = if on { 1 } else { 0 };
    let st = unsafe { (api.update)(&WNF_QUIET_HOURS, &val as *const u32 as *const _, size_of::<u32>() as u32, std::ptr::null(), std::ptr::null(), 0, 0) };
    if st < 0 {
        return Err(format!("could not update Do Not Disturb (0x{:08x})", st as u32));
    }
    Ok(json!({"dnd": on}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wnf_and_dry_run_changes_nothing() {
        let p = profile();
        let on = is_on();
        assert_eq!(on, p.map(|v| v > 0));
        match set(!on.unwrap_or(false), Mode::DryRun) {
            Ok(v) => assert_eq!(v["dry_run"], true),
            Err(e) => assert!(!e.is_empty()),
        }
        assert_eq!(profile(), p);
    }
}
