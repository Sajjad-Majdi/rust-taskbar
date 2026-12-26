//! The other Quick Settings tiles (round 5): airplane mode, mobile hotspot, power mode / energy saver, night light
//! (state), project (Win+P modes), accessibility. Every change takes `Mode`; DryRun never calls the changing API.
//!
//! How each piece works:
//! - airplane: the Windows RadioManagement COM object (the same one the Settings toggle uses); falls back to
//!   "every WinRT radio is off" when the COM object is missing.
//! - hotspot: WinRT NetworkOperatorTetheringManager on the internet connection profile.
//! - power mode: powrprof overlay scheme (the Windows 11 power slider), loaded by name at run time.
//! - energy saver: read only (SystemStatusFlag). Windows has no public switch for it.
//! - night light: read from the CloudStore blob Windows keeps for it. Read only.
//! - project: display topology (QueryDisplayConfig / SetDisplayConfig).
//! - accessibility: process list, SystemParametersInfo and HKCU values.
use crate::settings::Mode;
use crate::util::*;
use serde_json::{Value, json};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::core::{GUID, PCWSTR};

fn dry(would: impl Into<String>) -> Res<Value> {
    Ok(json!({"dry_run": true, "would": would.into()}))
}

fn onoff(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quick {
    /// None = no such feature on this PC
    pub airplane: Option<bool>,
    pub hotspot: Option<bool>,
    pub energy_saver: Option<bool>,
    /// 0 best power efficiency (or ASUS Silent), 1 balanced (or ASUS Performance), 2 best performance (or ASUS Turbo)
    pub power_mode: Option<u8>,
    /// true when ASUS ROG/TUF ATKACPI thermal policy + power plans are used (`Silent` / `Performance` / `Turbo`)
    pub power_asus: bool,
    pub night_light: Option<bool>,
}

/// Read every state (fast; safe to call every few seconds on a worker).
pub fn read() -> Quick {
    let _c = Com::init();
    let (power_mode, power_asus) = power_mode_state();
    Quick { airplane: airplane_state(), hotspot: hotspot_state(), energy_saver: energy_saver_state(), power_mode, power_asus, night_light: night_light_state() }
}

// ---------------------------------------------------------------------------------------------------------------
// airplane mode

const CLSID_RADIO_MANAGER: GUID = GUID::from_u128(0x581333F6_28DB_41BE_BC7A_FF201F12F3F6);
const IID_RADIO_MANAGER: GUID = GUID::from_u128(0xDB3AFBFB_08E6_46C6_AA70_BF9A34C30AB7);

/// Vtable of IRadioManager (undocumented but stable since Windows 8): after IUnknown come IsRMSupported,
/// GetUIRadioInstanceCount, GetUIRadioInstance, GetSystemRadioState, SetSystemRadioState, Refresh, OnHardwareSlideSwitchChanged.
#[repr(C)]
struct RadioManagerVtbl {
    query_interface: usize,
    add_ref: usize,
    release: usize,
    is_rm_supported: usize,
    ui_radio_instance_count: usize,
    ui_radio_instance: usize,
    get_system_radio_state: unsafe extern "system" fn(*mut core::ffi::c_void, *mut i32, *mut i32, *mut i32) -> windows::core::HRESULT,
    set_system_radio_state: unsafe extern "system" fn(*mut core::ffi::c_void, i32) -> windows::core::HRESULT,
}

/// Run `f` on a live IRadioManager (None when the object is not there).
fn with_radio_manager<T>(f: impl FnOnce(*mut core::ffi::c_void, &RadioManagerVtbl) -> T) -> Option<T> {
    use windows::Win32::System::Com::*;
    use windows::core::{IUnknown, Interface};
    unsafe {
        let unk: IUnknown = CoCreateInstance(&CLSID_RADIO_MANAGER, None, CLSCTX_ALL).ok()?;
        let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
        if unk.query(&IID_RADIO_MANAGER, &mut p).is_err() || p.is_null() {
            return None;
        }
        // `p` is one more reference to the same object: wrap it so it is released on drop.
        let holder = IUnknown::from_raw(p);
        let vt = &**(p as *const *const RadioManagerVtbl);
        let r = f(p, vt);
        drop(holder);
        Some(r)
    }
}

/// Windows' own airplane flag: true = airplane mode on. (Radio manager state 0 = radios disabled.)
fn airplane_via_manager() -> Option<bool> {
    with_radio_manager(|p, vt| {
        let (mut a, mut b, mut c) = (-1i32, -1i32, -1i32);
        let hr = unsafe { (vt.get_system_radio_state)(p, &mut a, &mut b, &mut c) };
        hr.is_ok().then_some(a == 0)
    })
    .flatten()
}

fn airplane_state() -> Option<bool> {
    if let Some(v) = airplane_via_manager() {
        return Some(v);
    }
    let r = crate::settings::radios().ok()?;
    (!r.is_empty()).then(|| r.iter().all(|(_, on)| !on))
}

pub fn set_airplane(on: bool, mode: Mode) -> Res<Value> {
    let _c = Com::init();
    let now = airplane_state().ok_or("this PC has no radios")?;
    if mode == Mode::DryRun {
        return dry(format!("turn airplane mode {} (now {})", onoff(on), onoff(now)));
    }
    let via = with_radio_manager(|p, vt| unsafe { (vt.set_system_radio_state)(p, if on { 0 } else { 1 }) });
    match via {
        Some(hr) if hr.is_ok() => return Ok(json!({"airplane": on})),
        _ => {}
    }
    // fallback: switch every radio by hand
    use windows::Devices::Radios::*;
    let list = Radio::GetRadiosAsync().map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    let access = Radio::RequestAccessAsync().map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    if access != RadioAccessStatus::Allowed {
        return Err(format!("Windows did not allow radio control ({access:?})"));
    }
    let want = if on { RadioState::Off } else { RadioState::On };
    let mut failed = 0;
    for r in list {
        match r.SetStateAsync(want).and_then(|o| o.get()) {
            Ok(RadioAccessStatus::Allowed) => {}
            _ => failed += 1,
        }
    }
    if failed == 0 { Ok(json!({"airplane": on})) } else { Err(format!("{failed} radio(s) refused the change")) }
}

// ---------------------------------------------------------------------------------------------------------------
// mobile hotspot

fn tether_manager() -> Option<windows::Networking::NetworkOperators::NetworkOperatorTetheringManager> {
    use windows::Networking::Connectivity::NetworkInformation;
    use windows::Networking::NetworkOperators::*;
    let profile = NetworkInformation::GetInternetConnectionProfile().ok()?;
    if NetworkOperatorTetheringManager::GetTetheringCapabilityFromConnectionProfile(&profile).ok()? != TetheringCapability::Enabled {
        return None;
    }
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile).ok()
}

fn hotspot_state() -> Option<bool> {
    use windows::Networking::NetworkOperators::TetheringOperationalState;
    let m = tether_manager()?;
    Some(m.TetheringOperationalState().ok()? == TetheringOperationalState::On)
}

pub fn set_hotspot(on: bool, mode: Mode) -> Res<Value> {
    use windows::Networking::NetworkOperators::*;
    let _c = Com::init();
    let m = tether_manager().ok_or("mobile hotspot is not available here (no internet connection to share)")?;
    let now = m.TetheringOperationalState().map(|s| s == TetheringOperationalState::On).unwrap_or(false);
    if mode == Mode::DryRun {
        return dry(format!("turn the mobile hotspot {} (now {})", onoff(on), onoff(now)));
    }
    if now == on {
        return Ok(json!({"hotspot": on}));
    }
    let res = if on { m.StartTetheringAsync() } else { m.StopTetheringAsync() }.map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    let st = res.Status().map_err(|e| e.message())?;
    if st == TetheringOperationStatus::Success { Ok(json!({"hotspot": on})) } else { Err(format!("hotspot change failed ({})", st.0)) }
}

// ---------------------------------------------------------------------------------------------------------------
// power mode (ASUS ROG/TUF ATKACPI + power plans when present, otherwise Windows 11 power slider) and energy saver

const OVERLAY_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const OVERLAY_BALANCED: GUID = GUID::from_u128(0);
/// Windows 10 "better performance": shown as the performance end of the slider
const OVERLAY_BETTER_PERF: GUID = GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f);
const OVERLAY_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

const ASUS_IOCTL: u32 = 0x0022_240C;
const ASUS_DEVID_THERMAL_POLICY: u32 = 0x0012_0075;
const ASUS_DSTS_PRESENT: u32 = 0x0001_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AsusPower {
    silent: Option<GUID>,
    performance: Option<GUID>,
    turbo: Option<GUID>,
}

fn overlay_guid(m: u8) -> GUID {
    match m {
        0 => OVERLAY_EFFICIENCY,
        1 => OVERLAY_BALANCED,
        _ => OVERLAY_PERFORMANCE,
    }
}

fn overlay_to_mode(g: &GUID) -> u8 {
    if *g == OVERLAY_EFFICIENCY {
        0
    } else if *g == OVERLAY_PERFORMANCE || *g == OVERLAY_BETTER_PERF {
        2
    } else {
        1
    }
}

fn parse_guid_str(s: &str) -> Option<GUID> {
    let s = s.trim().trim_start_matches('{').trim_end_matches('}');
    let mut parts = s.split('-');
    let d1 = u32::from_str_radix(parts.next()?, 16).ok()?;
    let d2 = u16::from_str_radix(parts.next()?, 16).ok()?;
    let d3 = u16::from_str_radix(parts.next()?, 16).ok()?;
    let d4a = parts.next()?;
    let d4b = parts.next()?;
    if parts.next().is_some() || d4a.len() != 4 || d4b.len() != 12 {
        return None;
    }
    let mut d4 = [0u8; 8];
    d4[0] = u8::from_str_radix(&d4a[0..2], 16).ok()?;
    d4[1] = u8::from_str_radix(&d4a[2..4], 16).ok()?;
    for i in 0..6 {
        d4[2 + i] = u8::from_str_radix(&d4b[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(GUID::from_values(d1, d2, d3, d4))
}

fn asus_ioctl(in_buf: &[u8]) -> Option<u32> {
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::IO::DeviceIoControl;
    unsafe {
        let h = CreateFileW(
            windows::core::w!(r"\\.\ATKACPI"),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;
        let mut out = [0u8; 16];
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            ASUS_IOCTL,
            Some(in_buf.as_ptr() as *const _),
            in_buf.len() as u32,
            Some(out.as_mut_ptr() as *mut _),
            out.len() as u32,
            Some(&mut ret),
            None,
        );
        let _ = CloseHandle(h);
        if ok.is_ok() && ret >= 4 {
            Some(u32::from_le_bytes([out[0], out[1], out[2], out[3]]))
        } else {
            None
        }
    }
}

fn asus_thermal_supported() -> bool {
    let mut buf = [0u8; 12];
    buf[0..4].copy_from_slice(b"DSTS");
    buf[4..8].copy_from_slice(&4u32.to_le_bytes());
    buf[8..12].copy_from_slice(&ASUS_DEVID_THERMAL_POLICY.to_le_bytes());
    asus_ioctl(&buf).is_some_and(|v| (v & ASUS_DSTS_PRESENT) != 0)
}

fn asus_set_thermal_policy(policy: u32) -> Result<(), String> {
    let mut buf = [0u8; 16];
    buf[0..4].copy_from_slice(b"DEVS");
    buf[4..8].copy_from_slice(&8u32.to_le_bytes());
    buf[8..12].copy_from_slice(&ASUS_DEVID_THERMAL_POLICY.to_le_bytes());
    buf[12..16].copy_from_slice(&policy.to_le_bytes());
    match asus_ioctl(&buf) {
        Some(v) if v != 0 && v != 0xFFFF_FFFE => Ok(()),
        Some(v) => Err(format!("ASUS thermal policy rejected ({v:#x})")),
        None => Err("ASUS ATKACPI device unavailable".into()),
    }
}

fn reg_read_sz(hk: HKEY, name: PCWSTR) -> Option<String> {
    let mut ty = REG_NONE;
    let mut len = 0u32;
    unsafe {
        if RegQueryValueExW(hk, name, None, Some(&mut ty), None, Some(&mut len)) != ERROR_SUCCESS || len < 2 {
            return None;
        }
        if ty != REG_SZ && ty != REG_EXPAND_SZ {
            return None;
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        if RegQueryValueExW(hk, name, None, None, Some(buf.as_mut_ptr() as *mut u8), Some(&mut len)) != ERROR_SUCCESS {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

fn find_asus_schemes() -> Option<AsusPower> {
    let mut root = HKEY::default();
    let base = windows::core::w!(r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes");
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, base, Some(0), KEY_READ, &mut root) } != ERROR_SUCCESS {
        return None;
    }
    let mut ap = AsusPower { silent: None, performance: None, turbo: None };
    let mut idx = 0u32;
    loop {
        let mut name = [0u16; 128];
        let mut nlen = name.len() as u32;
        let rc = unsafe { RegEnumKeyExW(root, idx, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut nlen, None, None, None, None) };
        if rc != ERROR_SUCCESS {
            break;
        }
        idx += 1;
        let key_str = String::from_utf16_lossy(&name[..nlen as usize]);
        let Some(guid) = parse_guid_str(&key_str) else { continue };
        let mut sub = HKEY::default();
        let sub_w: Vec<u16> = name[..nlen as usize].iter().copied().chain(std::iter::once(0)).collect();
        if unsafe { RegOpenKeyExW(root, PCWSTR(sub_w.as_ptr()), Some(0), KEY_READ, &mut sub) } == ERROR_SUCCESS {
            if let Some(fname) = reg_read_sz(sub, windows::core::w!("FriendlyName")) {
                match fname.trim().to_ascii_lowercase().as_str() {
                    "silent" => ap.silent = Some(guid),
                    "performance" => ap.performance = Some(guid),
                    "turbo" => ap.turbo = Some(guid),
                    _ => {}
                }
            }
            unsafe { let _ = RegCloseKey(sub); }
        }
    }
    unsafe { let _ = RegCloseKey(root); }
    let count = usize::from(ap.silent.is_some()) + usize::from(ap.performance.is_some()) + usize::from(ap.turbo.is_some());
    (count >= 2).then_some(ap)
}

fn asus_power() -> Option<AsusPower> {
    static ASUS: std::sync::OnceLock<Option<AsusPower>> = std::sync::OnceLock::new();
    *ASUS.get_or_init(|| asus_thermal_supported().then(find_asus_schemes).flatten())
}

fn active_power_scheme() -> Option<GUID> {
    use windows::Win32::System::Power::PowerGetActiveScheme;
    unsafe {
        let mut ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut ptr) == ERROR_SUCCESS && !ptr.is_null() {
            let g = *ptr;
            let _ = LocalFree(Some(HLOCAL(ptr as *mut _)));
            Some(g)
        } else {
            None
        }
    }
}

fn asus_mode_for_scheme(ap: &AsusPower, active: Option<GUID>) -> u8 {
    if active.is_some() && active == ap.silent {
        0
    } else if active.is_some() && active == ap.turbo {
        2
    } else {
        1
    }
}

/// ASUS ROG/TUF ATKACPI `0x00120075` policy values: `2` Silent, `0` Performance, `1` Turbo.
fn asus_acpi_for_mode(m: u8) -> u32 {
    match m {
        0 => 2,
        1 => 0,
        _ => 1,
    }
}

type GetOverlayFn = unsafe extern "system" fn(*mut GUID) -> u32;
type SetOverlayFn = unsafe extern "system" fn(GUID) -> u32;

fn powrprof_fn(name: &[u8]) -> Option<unsafe extern "system" fn() -> isize> {
    use windows::Win32::System::LibraryLoader::*;
    static LIB: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    let h = *LIB.get_or_init(|| unsafe { LoadLibraryW(windows::core::w!("powrprof.dll")).map(|m| m.0 as isize).unwrap_or(0) });
    if h == 0 {
        return None;
    }
    unsafe { GetProcAddress(windows::Win32::Foundation::HMODULE(h as *mut _), windows::core::PCSTR(name.as_ptr())) }
}

fn power_mode_state() -> (Option<u8>, bool) {
    if let Some(ap) = asus_power() {
        return (Some(asus_mode_for_scheme(&ap, active_power_scheme())), true);
    }
    let Some(f) = powrprof_fn(b"PowerGetEffectiveOverlayScheme\0") else { return (None, false) };
    let f: GetOverlayFn = unsafe { std::mem::transmute(f) };
    let mut g = GUID::zeroed();
    let mode = (unsafe { f(&mut g) } == 0).then(|| overlay_to_mode(&g));
    (mode, false)
}

pub fn set_power_mode(m: u8, mode: Mode) -> Res<Value> {
    if m > 2 {
        return Err("power mode is 0 (best power efficiency), 1 (balanced) or 2 (best performance)".into());
    }
    if let Some(ap) = asus_power() {
        let now = asus_mode_for_scheme(&ap, active_power_scheme());
        let names = ["silent", "performance", "turbo"];
        if mode == Mode::DryRun {
            return dry(format!("set ASUS power mode to {} (now {})", names[m as usize], names[now.min(2) as usize]));
        }
        asus_set_thermal_policy(asus_acpi_for_mode(m))?;
        if let Some(g) = [ap.silent, ap.performance, ap.turbo][m as usize] {
            use windows::Win32::System::Power::PowerSetActiveScheme;
            let rc = unsafe { PowerSetActiveScheme(None, Some(&g)) };
            if rc != ERROR_SUCCESS {
                return Err(format!("ASUS power plan change failed ({})", rc.0));
            }
        }
        return Ok(json!({"power_mode": m, "asus": true}));
    }
    let now = power_mode_state().0.ok_or("this PC has no power mode slider")?;
    let name = ["best power efficiency", "balanced", "best performance"][m as usize];
    if mode == Mode::DryRun {
        return dry(format!("set the power mode to {name} (now {})", ["best power efficiency", "balanced", "best performance"][now.min(2) as usize]));
    }
    let f = powrprof_fn(b"PowerSetActiveOverlayScheme\0").ok_or("this Windows has no power mode slider")?;
    let f: SetOverlayFn = unsafe { std::mem::transmute(f) };
    let r = unsafe { f(overlay_guid(m)) };
    if r == 0 { Ok(json!({"power_mode": m})) } else { Err(format!("power mode change failed ({r})")) }
}

fn energy_saver_state() -> Option<bool> {
    use windows::Win32::System::Power::*;
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    Some(s.SystemStatusFlag == 1)
}

const GUID_SUBGROUP_BATTERY: GUID = GUID::from_u128(0xe73a048d_bf27_4f12_9731_8b2076e8891f);
const GUID_ESBATTTHRESHOLD: GUID = GUID::from_u128(0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4);

/// The user's own "turn on at x %" (and the power plan it came from) while the switch here holds another value
/// (kept on disk so a crash, sign-out or plug-in still gives it back).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SavedEs {
    scheme: Option<GUID>,
    value: u32,
}

fn es_file() -> std::path::PathBuf {
    data_dir().join("energy-saver.json")
}

fn parse_es_saved(s: &str) -> Option<SavedEs> {
    let t = s.trim();
    if let Ok(v) = t.parse::<u32>() {
        return (v < 100).then_some(SavedEs { scheme: None, value: v });
    }
    let j: Value = serde_json::from_str(t).ok()?;
    let value = j["value"].as_u64()? as u32;
    if value >= 100 {
        return None;
    }
    let scheme = j["scheme"].as_str().and_then(|h| u128::from_str_radix(h, 16).ok()).map(GUID::from_u128);
    Some(SavedEs { scheme, value })
}

fn format_es_saved(scheme: &GUID, value: u32) -> String {
    json!({"scheme": format!("{:032x}", scheme.to_u128()), "value": value}).to_string()
}

fn es_saved() -> Option<SavedEs> {
    parse_es_saved(&std::fs::read_to_string(es_file()).ok()?)
}

/// (on battery power or not, percent left), None on a PC without a battery.
fn battery_now() -> Option<(bool, u32)> {
    let mut s = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut s) }.ok()?;
    (s.BatteryFlag != 128 && s.BatteryFlag != 255).then_some((s.ACLineStatus == 0, (s.BatteryLifePercent as u32).min(100)))
}

/// A power plan's "turn energy saver on at x %" on battery: read, and set when `to` is given.
/// Uses `target` when given, otherwise the active plan; reapplies the active plan when it was changed.
fn es_threshold_on(target: Option<GUID>, to: Option<u32>) -> Option<(GUID, u32)> {
    use windows::Win32::System::Power::*;
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        let active = if PowerGetActiveScheme(None, &mut p) == ERROR_SUCCESS && !p.is_null() {
            let g = *p;
            let _ = windows::Win32::Foundation::LocalFree(Some(HLOCAL(p as *mut _)));
            Some(g)
        } else {
            None
        };
        let scheme = target.or(active)?;
        let mut cur = 20u32;
        if PowerReadDCValueIndex(None, Some(&scheme), Some(&GUID_SUBGROUP_BATTERY), Some(&GUID_ESBATTTHRESHOLD), &mut cur) != 0 {
            return None;
        }
        if let Some(v) = to {
            if PowerWriteDCValueIndex(None, &scheme, Some(&GUID_SUBGROUP_BATTERY), Some(&GUID_ESBATTTHRESHOLD), v) != 0 {
                return None;
            }
            if active == Some(scheme) {
                let _ = PowerSetActiveScheme(None, Some(&scheme));
            }
        }
        Some((scheme, cur))
    }
}

/// Turn energy saver on or off where Windows allows it: on battery, through the plan's own "turn on at x %"
/// (100 = now). The user's value is kept and comes back (`settle_energy_saver`, `restore_energy_saver`).
/// Err when not possible (desktop, or plugged in where DC threshold has no effect): the caller opens Windows' page.
pub fn set_energy_saver(on: bool, mode: Mode) -> Res<Value> {
    const NO: &str = "Turn energy saver on in Windows Settings";
    let (on_battery, left) = battery_now().ok_or(NO)?;
    if !on_battery {
        return Err(NO.into());
    }
    if mode == Mode::DryRun {
        return dry(format!("turn energy saver {} (now {})", onoff(on), onoff(energy_saver_state() == Some(true))));
    }
    let (scheme, cur) = es_threshold_on(None, None).ok_or(NO)?;
    if es_saved().is_none() && cur < 100 {
        write_atomic(&es_file(), format_es_saved(&scheme, cur).as_bytes())?;
    }
    if on {
        es_threshold_on(Some(scheme), Some(100)).ok_or(NO)?;
    } else if let Some(saved) = es_saved() {
        if saved.value >= left {
            // the user's own value would turn it on again at once: just under the charge there is, until it charged
            es_threshold_on(Some(scheme), Some(left.saturating_sub(1))).ok_or(NO)?;
        } else {
            restore_energy_saver();
        }
    } else {
        // user's own setting was 100 %: lower just enough to turn it off without inventing a different default
        es_threshold_on(Some(scheme), Some(left.saturating_sub(1))).ok_or(NO)?;
    }
    Ok(json!({"energy_saver": on}))
}

/// Put the user's saved "turn on at x %" value back unconditionally and forget the file.
/// Called on clean exit, on next startup, from `rtb-guard` after a crash, and on AC plug-in.
pub fn restore_energy_saver() {
    let Some(saved) = es_saved() else { return };
    let ok = es_threshold_on(saved.scheme, Some(saved.value)).is_some()
        || (saved.scheme.is_some() && es_threshold_on(None, Some(saved.value)).is_some());
    if ok {
        let _ = std::fs::remove_file(es_file());
    }
}

/// Give the user's saved "turn on at x %" back once plugged in, once Windows turns energy saver off, or after "off"
/// once the battery is above that threshold again. Called with every full status read; does nothing if nothing is kept.
pub fn settle_energy_saver() {
    let Some(saved) = es_saved() else { return };
    let Some((on_battery, left)) = battery_now() else {
        restore_energy_saver();
        return;
    };
    if !on_battery {
        restore_energy_saver();
        return;
    }
    match es_threshold_on(saved.scheme, None).or_else(|| es_threshold_on(None, None)) {
        Some((_, 100)) => {
            if energy_saver_state() == Some(false) {
                restore_energy_saver();
            }
        }
        Some((_, cur)) if cur == saved.value => {
            let _ = std::fs::remove_file(es_file());
        }
        Some((_, _)) if left > saved.value => {
            restore_energy_saver();
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------------------------
// night light (CloudStore read + toggle)

const NIGHT_LIGHT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";

fn reg_binary(key: &str, name: &str) -> Option<Vec<u8>> {
    let (k, n) = (wide(key), wide(name));
    let mut buf = vec![0u8; 1024];
    let mut sz = buf.len() as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut sz)) };
    (r == ERROR_SUCCESS).then(|| {
        buf.truncate(sz as usize);
        buf
    })
}

/// The blob has a fixed header; byte 18 is 0x15 while night light is on and 0x13 while it is off.
fn night_light_from(data: &[u8]) -> Option<bool> {
    match data.get(18)? {
        0x15 => Some(true),
        0x13 => Some(false),
        _ => None,
    }
}

/// Pure CloudStore `bluelightreductionstate` toggle: updates byte 18 (`0x13` <-> `0x15`), inserts/removes the 2-byte
/// `0x10 0x00` enabled marker at offset 23, and bumps the protobuf timestamp varint bytes `[10..15]` so Windows
/// applies the new state immediately. Returns `None` if `data` does not match the known CloudStore layout.
pub fn toggle_night_light_blob(data: &[u8], on: bool) -> Option<Vec<u8>> {
    let cur = night_light_from(data)?;
    if data.len() < 26 {
        return None;
    }
    if cur == on {
        return Some(data.to_vec());
    }
    let mut out = if on {
        // Off (len N, byte 18 == 0x13) -> On (len N+2, byte 18 == 0x15, insert [0x10, 0x00] at 23)
        let mut v = Vec::with_capacity(data.len() + 2);
        v.extend_from_slice(&data[..23]);
        v.push(0x10);
        v.push(0x00);
        v.extend_from_slice(&data[23..]);
        v[18] = 0x15;
        v
    } else {
        // On (len N, byte 18 == 0x15, bytes 23..25 == [0x10, 0x00]) -> Off (len N-2, byte 18 == 0x13)
        if data.get(23..25) != Some(&[0x10, 0x00]) {
            return None;
        }
        let mut v = Vec::with_capacity(data.len() - 2);
        v.extend_from_slice(&data[..23]);
        v.extend_from_slice(&data[25..]);
        v[18] = 0x13;
        v
    };
    // Increment the 5-byte CloudStore protobuf timestamp varint at offsets 10..15 so Explorer/Shell accepts it.
    for i in 10..15 {
        if out[i] < 0xFF {
            out[i] += 1;
            break;
        } else {
            out[i] = 0x80;
        }
    }
    Some(out)
}

/// Night light now (None: this PC has none, or a form of the data that is not known).
pub fn night_light() -> Option<bool> {
    night_light_state()
}

fn night_light_state() -> Option<bool> {
    night_light_from(&reg_binary(NIGHT_LIGHT_KEY, "Data")?)
}

/// Toggle Windows Night Light via CloudStore registry blob. Falls back with `Err` if unsupported.
pub fn set_night_light(on: bool, mode: Mode) -> Res<Value> {
    let data = reg_binary(NIGHT_LIGHT_KEY, "Data").ok_or("night light state is not available")?;
    let cur = night_light_from(&data).ok_or("unsupported night light state format")?;
    if mode == Mode::DryRun {
        return dry(format!("turn night light {} (now {})", onoff(on), onoff(cur)));
    }
    let next = toggle_night_light_blob(&data, on).ok_or("unsupported night light state format")?;
    let k = wide(NIGHT_LIGHT_KEY);
    let n = wide("Data");
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), Some(0), KEY_SET_VALUE, &mut hk) != ERROR_SUCCESS {
            return Err("could not open night light registry key".into());
        }
        let r = RegSetValueExW(hk, PCWSTR(n.as_ptr()), Some(0), REG_BINARY, Some(&next));
        let _ = RegCloseKey(hk);
        if r != ERROR_SUCCESS {
            return Err(format!("could not update night light ({})", r.0));
        }
    }
    Ok(json!({"night_light": on}))
}

// ---------------------------------------------------------------------------------------------------------------
// project (Win+P)

fn topology_name(t: windows::Win32::Devices::Display::DISPLAYCONFIG_TOPOLOGY_ID) -> Option<&'static str> {
    use windows::Win32::Devices::Display::*;
    match t {
        DISPLAYCONFIG_TOPOLOGY_INTERNAL => Some("pc"),
        DISPLAYCONFIG_TOPOLOGY_CLONE => Some("duplicate"),
        DISPLAYCONFIG_TOPOLOGY_EXTEND => Some("extend"),
        DISPLAYCONFIG_TOPOLOGY_EXTERNAL => Some("second"),
        _ => None,
    }
}

/// "pc" (PC screen only), "duplicate", "extend", "second" (second screen only); and the current one.
pub fn project_mode() -> Option<String> {
    use windows::Win32::Devices::Display::*;
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut np, &mut nm) != ERROR_SUCCESS {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        let mut topo = DISPLAYCONFIG_TOPOLOGY_ID(0);
        if QueryDisplayConfig(QDC_DATABASE_CURRENT, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), Some(&mut topo)) != ERROR_SUCCESS {
            return None;
        }
        topology_name(topo).map(str::to_string)
    }
}

pub fn set_project(what: &str, mode: Mode) -> Res<Value> {
    use windows::Win32::Devices::Display::*;
    let flag = match what {
        "pc" => SDC_TOPOLOGY_INTERNAL,
        "duplicate" => SDC_TOPOLOGY_CLONE,
        "extend" => SDC_TOPOLOGY_EXTEND,
        "second" => SDC_TOPOLOGY_EXTERNAL,
        _ => return Err("project mode is pc, duplicate, extend or second".into()),
    };
    if mode == Mode::DryRun {
        return dry(format!("project to \"{what}\" (now {})", project_mode().unwrap_or_else(|| "unknown".into())));
    }
    let r = unsafe { SetDisplayConfig(None, None, SDC_APPLY | flag) };
    if r == 0 { Ok(json!({"project": what})) } else { Err(format!("project change failed ({r})")) }
}

// ---------------------------------------------------------------------------------------------------------------
// accessibility

#[derive(Clone, Debug, Default, PartialEq)]
pub struct A11y {
    pub magnifier: bool,
    pub narrator: bool,
    pub live_captions: bool,
    pub sticky_keys: bool,
    pub color_filters: bool,
    pub mono_audio: bool,
}

const COLOR_KEY: &str = r"Software\Microsoft\ColorFiltering";
const MONO_KEY: &str = r"Software\Microsoft\Multimedia\Audio";

/// (lower-case exe name, pid) of every running process.
fn processes() -> Vec<(String, u32)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = vec![];
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            out.push((from_wide(&e.szExeFile).to_lowercase(), e.th32ProcessID));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

fn sticky_flags() -> Option<u32> {
    use windows::Win32::UI::Accessibility::STICKYKEYS;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut sk = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, ..Default::default() };
    unsafe { SystemParametersInfoW(SPI_GETSTICKYKEYS, sk.cbSize, Some(&mut sk as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()?;
    Some(sk.dwFlags.0)
}

pub fn a11y() -> A11y {
    use windows::Win32::UI::Accessibility::SKF_STICKYKEYSON;
    let procs = processes();
    let has = |n: &str| procs.iter().any(|(p, _)| p == n);
    A11y {
        magnifier: has("magnify.exe"),
        narrator: has("narrator.exe"),
        live_captions: has("livecaptions.exe"),
        sticky_keys: sticky_flags().is_some_and(|f| f & SKF_STICKYKEYSON.0 != 0),
        color_filters: crate::settings::reg_dword(HKEY_CURRENT_USER, COLOR_KEY, "Active") == Some(1),
        mono_audio: crate::settings::reg_dword(HKEY_CURRENT_USER, MONO_KEY, "AccessibilityMonoMixState") == Some(1),
    }
}

fn set_reg_dword(key: &str, name: &str, v: u32) -> Res<()> {
    let (k, n) = (wide(key), wide(name));
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), REG_DWORD.0, Some(&v as *const _ as *const _), 4) };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("registry write {key}\\{name}: {}", r.0)) }
}

fn broadcast(what: &str) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let w = wide(what);
    let mut r = 0usize;
    unsafe {
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w.as_ptr() as isize), SMTO_ABORTIFHUNG, 500, Some(&mut r));
    }
}

/// Start a Windows accessibility tool from System32 (ShellExecute, as the Run box does).
fn start_tool(exe: &str) -> Res<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let path = format!(r"{root}\System32\{exe}");
    if !std::path::Path::new(&path).is_file() {
        return Err(format!("{exe} is not installed on this Windows"));
    }
    let w = wide(&path);
    let r = unsafe { ShellExecuteW(None, windows::core::w!("open"), PCWSTR(w.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(()) } else { Err(format!("could not start {exe}")) }
}

/// Close a tool: WM_CLOSE to every window of its process, then end the process if it stays.
fn stop_tool(exe: &str) -> Res<()> {
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let pids: Vec<u32> = processes().into_iter().filter(|(n, _)| n == exe).map(|(_, p)| p).collect();
    if pids.is_empty() {
        return Ok(());
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let pids = unsafe { &*(l.0 as *const Vec<u32>) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pids.contains(&pid) {
            let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        windows::core::BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&pids as *const _ as isize));
    }
    let mut left = 0;
    for pid in pids {
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) else {
                left += 1;
                continue;
            };
            if WaitForSingleObject(h, 1200) != WAIT_OBJECT_0 && (TerminateProcess(h, 0).is_err() || WaitForSingleObject(h, 1500) != WAIT_OBJECT_0) {
                left += 1;
            }
            let _ = CloseHandle(h);
        }
    }
    if left == 0 || !processes().iter().any(|(n, _)| n == exe) {
        return Ok(());
    }
    // Magnifier and Narrator may touch every window, so no normal app may close them: Windows' own keys do
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let keys: &[VIRTUAL_KEY] = match exe {
        "magnify.exe" => &[VK_LWIN, VK_ESCAPE],
        "narrator.exe" => &[VK_LCONTROL, VK_LWIN, VK_RETURN],
        _ => return Err(format!("could not close {exe}")),
    };
    let key = |vk: VIRTUAL_KEY, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if vk == VK_LWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, dwExtraInfo: crate::winkey::OWN_TAG, ..Default::default() } } }
    };
    let seq: Vec<INPUT> = keys.iter().map(|k| key(*k, false)).chain(keys.iter().rev().map(|k| key(*k, true))).collect();
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(150));
        if !processes().iter().any(|(n, _)| n == exe) {
            return Ok(());
        }
    }
    Err(format!("could not close {exe}"))
}

/// `what`: "magnifier" | "narrator" | "live_captions" | "sticky_keys" | "color_filters" | "mono_audio"
pub fn set_a11y(what: &str, on: bool, mode: Mode) -> Res<Value> {
    use windows::Win32::UI::Accessibility::{SKF_STICKYKEYSON, STICKYKEYS};
    use windows::Win32::UI::WindowsAndMessaging::*;
    const WHATS: [&str; 6] = ["magnifier", "narrator", "live_captions", "sticky_keys", "color_filters", "mono_audio"];
    if !WHATS.contains(&what) {
        return Err(format!("unknown accessibility feature (use one of: {})", WHATS.join(", ")));
    }
    if mode == Mode::DryRun {
        let note = match what {
            "color_filters" => " (writes HKCU ColorFiltering Active)",
            "mono_audio" => " (writes HKCU AccessibilityMonoMixState; a sign-out may be needed)",
            "sticky_keys" => " (SystemParametersInfo)",
            _ => "",
        };
        return dry(format!("turn {what} {}{note}", onoff(on)));
    }
    let exe = match what {
        "magnifier" => Some(("Magnify.exe", "magnify.exe")),
        "narrator" => Some(("Narrator.exe", "narrator.exe")),
        "live_captions" => Some(("LiveCaptions.exe", "livecaptions.exe")),
        _ => None,
    };
    if let Some((file, lower)) = exe {
        let running = processes().iter().any(|(n, _)| n == lower);
        if on && !running {
            start_tool(file)?;
        } else if !on && running {
            stop_tool(lower)?;
        }
        return Ok(json!({what: on}));
    }
    match what {
        "sticky_keys" => {
            let flags = sticky_flags().ok_or("could not read the sticky keys setting")?;
            let new = if on { flags | SKF_STICKYKEYSON.0 } else { flags & !SKF_STICKYKEYSON.0 };
            let mut sk = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, dwFlags: windows::Win32::UI::Accessibility::STICKYKEYS_FLAGS(new) };
            unsafe { SystemParametersInfoW(SPI_SETSTICKYKEYS, sk.cbSize, Some(&mut sk as *mut _ as *mut _), SPIF_SENDCHANGE | SPIF_UPDATEINIFILE) }.map_err(|e| e.message())?;
        }
        "color_filters" => {
            // Windows keeps the filter kind in FilterType (0 = greyscale); give it a value before the first use
            if on && crate::settings::reg_dword(HKEY_CURRENT_USER, COLOR_KEY, "FilterType").is_none() {
                set_reg_dword(COLOR_KEY, "FilterType", 0)?;
            }
            set_reg_dword(COLOR_KEY, "Active", on as u32)?;
            broadcast("ColorFiltering");
        }
        _ => {
            set_reg_dword(MONO_KEY, "AccessibilityMonoMixState", on as u32)?;
            broadcast("Audio");
        }
    }
    Ok(json!({what: on}))
}

// ---------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_light_layout() {
        let mut d = vec![0u8; 40];
        assert_eq!(night_light_from(&d), None);
        d[18] = 0x15;
        assert_eq!(night_light_from(&d), Some(true));
        d[18] = 0x13;
        assert_eq!(night_light_from(&d), Some(false));
        assert_eq!(night_light_from(&d[..10]), None);
        // Round-trip toggle off -> on -> off
        let on_blob = toggle_night_light_blob(&d, true).expect("off->on");
        assert_eq!(night_light_from(&on_blob), Some(true));
        assert_eq!(on_blob.len(), d.len() + 2);
        assert_eq!(&on_blob[23..25], &[0x10, 0x00]);
        let off_blob = toggle_night_light_blob(&on_blob, false).expect("on->off");
        assert_eq!(night_light_from(&off_blob), Some(false));
        assert_eq!(off_blob.len(), d.len());
        assert_eq!(toggle_night_light_blob(&d[..10], true), None);
    }

    #[test]
    fn energy_saver_saved_format_and_legacy() {
        let g = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
        let s = format_es_saved(&g, 20);
        assert_eq!(parse_es_saved(&s), Some(SavedEs { scheme: Some(g), value: 20 }));
        assert_eq!(parse_es_saved("30\n"), Some(SavedEs { scheme: None, value: 30 }));
        assert_eq!(parse_es_saved("100"), None);
        assert_eq!(parse_es_saved(r#"{"value":100}"#), None);
    }

    #[test]
    fn overlay_mapping() {
        assert_eq!(overlay_to_mode(&OVERLAY_EFFICIENCY), 0);
        assert_eq!(overlay_to_mode(&OVERLAY_BALANCED), 1);
        assert_eq!(overlay_to_mode(&OVERLAY_PERFORMANCE), 2);
        for m in 0..3 {
            assert_eq!(overlay_to_mode(&overlay_guid(m)), m);
        }
    }

    #[test]
    fn asus_guid_and_mode_mapping() {
        let s = parse_guid_str("64a64f24-65b9-4b56-befd-5ec1eaced9b3").unwrap();
        assert_eq!(s, GUID::from_u128(0x64a64f24_65b9_4b56_befd_5ec1eaced9b3));
        let p = parse_guid_str("{27fa6203-3987-4dcc-918d-748559d549ec}").unwrap();
        assert_eq!(p, GUID::from_u128(0x27fa6203_3987_4dcc_918d_748559d549ec));
        let t = parse_guid_str("6fecc5ae-f350-48a5-b669-b472cb895ccf").unwrap();
        assert!(parse_guid_str("not-a-guid").is_none());
        let ap = AsusPower { silent: Some(s), performance: Some(p), turbo: Some(t) };
        assert_eq!(asus_mode_for_scheme(&ap, Some(s)), 0);
        assert_eq!(asus_mode_for_scheme(&ap, Some(p)), 1);
        assert_eq!(asus_mode_for_scheme(&ap, Some(t)), 2);
        assert_eq!(asus_mode_for_scheme(&ap, None), 1);
        assert_eq!(asus_acpi_for_mode(0), 2);
        assert_eq!(asus_acpi_for_mode(1), 0);
        assert_eq!(asus_acpi_for_mode(2), 1);
    }

    #[test]
    fn bad_input_is_refused() {
        assert!(set_project("nope", Mode::DryRun).is_err());
        assert!(set_a11y("nope", true, Mode::DryRun).is_err());
        assert!(set_power_mode(3, Mode::DryRun).is_err());
        match set_energy_saver(true, Mode::DryRun) {
            Ok(v) => assert_eq!(v["dry_run"], true),
            Err(e) => assert!(e.contains("Windows Settings"), "{e}"),
        }
        match set_night_light(true, Mode::DryRun) {
            Ok(v) => assert_eq!(v["dry_run"], true),
            Err(e) => assert!(!e.is_empty()),
        }
    }

    /// Read-only probe of this PC plus every setter in DryRun. Nothing may change.
    #[test]
    fn reads_and_dry_runs_change_nothing() {
        let _c = Com::init();
        let t = std::time::Instant::now();
        let q = read();
        println!("QUICK read() took {:?}: {q:?}", t.elapsed());
        let t = std::time::Instant::now();
        let q2 = read();
        println!("QUICK read() 2nd took {:?}", t.elapsed());
        let t = std::time::Instant::now();
        let a = a11y();
        println!("QUICK a11y() took {:?}: {a:?}", t.elapsed());
        let p = project_mode();
        println!("QUICK project_mode: {p:?}");
        println!("QUICK airplane via radio manager: {:?}, via WinRT radios: {:?}", airplane_via_manager(), crate::settings::radios());
        for r in [
            set_airplane(!q.airplane.unwrap_or(false), Mode::DryRun),
            set_hotspot(!q.hotspot.unwrap_or(false), Mode::DryRun),
            set_power_mode(2, Mode::DryRun),
            set_project("extend", Mode::DryRun),
            set_a11y("magnifier", true, Mode::DryRun),
            set_a11y("narrator", true, Mode::DryRun),
            set_a11y("live_captions", true, Mode::DryRun),
            set_a11y("sticky_keys", true, Mode::DryRun),
            set_a11y("color_filters", true, Mode::DryRun),
            set_a11y("mono_audio", true, Mode::DryRun),
        ] {
            println!("QUICK dry: {r:?}");
            if let Ok(v) = &r {
                assert_eq!(v["dry_run"], true);
            }
        }
        assert_eq!(read(), q2);
        assert_eq!(a11y(), a);
        assert_eq!(project_mode(), p);
    }
}
