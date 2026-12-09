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
    /// 0 best power efficiency, 1 balanced, 2 best performance
    pub power_mode: Option<u8>,
    pub night_light: Option<bool>,
}

/// Read every state (fast; safe to call every few seconds on a worker).
pub fn read() -> Quick {
    let _c = Com::init();
    Quick { airplane: airplane_state(), hotspot: hotspot_state(), energy_saver: energy_saver_state(), power_mode: power_mode_state(), night_light: night_light_state() }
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
// power mode (the Windows 11 power slider) and energy saver

const OVERLAY_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const OVERLAY_BALANCED: GUID = GUID::from_u128(0);
/// Windows 10 "better performance": shown as the performance end of the slider
const OVERLAY_BETTER_PERF: GUID = GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f);
const OVERLAY_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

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

fn power_mode_state() -> Option<u8> {
    let f = powrprof_fn(b"PowerGetEffectiveOverlayScheme\0")?;
    let f: GetOverlayFn = unsafe { std::mem::transmute(f) };
    let mut g = GUID::zeroed();
    (unsafe { f(&mut g) } == 0).then(|| overlay_to_mode(&g))
}

pub fn set_power_mode(m: u8, mode: Mode) -> Res<Value> {
    if m > 2 {
        return Err("power mode is 0 (best power efficiency), 1 (balanced) or 2 (best performance)".into());
    }
    let now = power_mode_state().ok_or("this PC has no power mode slider")?;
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

/// Windows has no public or stable switch for energy saver (battery saver): the Settings toggle talks to a private
/// kernel call. Writing the auto-on threshold would change the user's settings for good, so this only reports.
pub fn set_energy_saver(on: bool, mode: Mode) -> Res<Value> {
    let _ = (on, mode);
    Err("Turn energy saver on in Windows Settings".into())
}

// ---------------------------------------------------------------------------------------------------------------
// night light (state only)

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

fn night_light_state() -> Option<bool> {
    night_light_from(&reg_binary(NIGHT_LIGHT_KEY, "Data")?)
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
    if left == 0 { Ok(()) } else { Err(format!("could not close {exe}")) }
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
    fn bad_input_is_refused() {
        assert!(set_project("nope", Mode::DryRun).is_err());
        assert!(set_a11y("nope", true, Mode::DryRun).is_err());
        assert!(set_power_mode(3, Mode::DryRun).is_err());
        assert!(set_energy_saver(true, Mode::DryRun).unwrap_err().contains("Windows Settings"));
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
