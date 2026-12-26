//! Settings and quick actions: read the state, and change it only in `Mode::Apply`.
//!
//! SAFETY: every setter takes `Mode`; `Mode::DryRun` validates and says what it would do, and never calls the
//! changing API. Tests and probes use only DryRun. Windscribe connects and disconnects only on the user's own click
//! (Sajjad 2026-11-28, through its CLI, in the background); agents and tests never apply it (hub rule).
use crate::util::*;
use serde_json::{Value, json};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    DryRun,
    Apply,
}

impl Mode {
    pub fn from_flag(apply: bool) -> Mode {
        if apply { Mode::Apply } else { Mode::DryRun }
    }
}

fn dry(would: impl Into<String>) -> Res<Value> {
    Ok(json!({"dry_run": true, "would": would.into()}))
}

// ---------------------------------------------------------------------------------------------------------------
// catalogue for search ("Persian and English names find the same thing")

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// on/off control in the result row
    Toggle,
    /// 0..100 slider
    Slider,
    /// a picker (list) in place
    Picker,
    /// no API: opens the exact ms-settings page (↗)
    Link,
    /// one-shot action (power): first Enter asks, second does it
    Action,
}

pub struct Setting {
    pub id: &'static str,
    pub en: &'static str,
    pub fa: &'static str,
    /// more words that find it (both languages)
    pub words: &'static [&'static str],
    pub uri: &'static str,
    pub kind: Kind,
    pub admin: bool,
}

macro_rules! s {
    ($id:expr, $en:expr, $fa:expr, [$($w:expr),*], $uri:expr, $k:ident) => {
        Setting { id: $id, en: $en, fa: $fa, words: &[$($w),*], uri: $uri, kind: Kind::$k, admin: false }
    };
}

pub const CATALOG: &[Setting] = &[
    s!("dark", "Dark mode", "حالت تاریک", ["dark", "light", "theme", "تم", "تاریک", "روشن"], "ms-settings:colors", Toggle),
    s!("volume", "Volume", "صدا", ["vol", "sound", "volume", "بلندی", "صدا"], "ms-settings:sound", Slider),
    s!("mute", "Mute", "بی‌صدا", ["mute", "silent", "قطع صدا", "بیصدا"], "ms-settings:sound", Toggle),
    s!("output", "Sound output", "خروجی صدا", ["speaker", "headphones", "output", "بلندگو", "هدفون"], "ms-settings:sound", Picker),
    s!("brightness", "Brightness", "روشنایی", ["bright", "screen", "نور", "روشنایی"], "ms-settings:display", Slider),
    s!("wifi", "Wi-Fi", "وای‌فای", ["wifi", "wi-fi", "wireless", "internet", "وایفای", "اینترنت"], "ms-settings:network-wifi", Toggle),
    s!("bluetooth", "Bluetooth", "بلوتوث", ["bt", "bluetooth", "بلوتوث"], "ms-settings:bluetooth", Toggle),
    s!("airplane", "Airplane mode", "حالت پرواز", ["airplane", "flight", "پرواز"], "ms-settings:network-airplanemode", Link),
    s!("proxy", "Proxy", "پروکسی", ["proxy", "پراکسی", "پروکسی"], "ms-settings:network-proxy", Toggle),
    s!("vpn", "VPN", "وی‌پی‌ان", ["vpn", "v2ray", "windscribe", "فیلترشکن"], "ms-settings:network-vpn", Toggle),
    s!("resolution", "Display resolution", "وضوح صفحه", ["resolution", "display", "screen", "رزولوشن", "وضوح"], "ms-settings:display", Picker),
    s!("scale", "Display scale", "اندازه نمایش", ["scale", "dpi", "zoom", "بزرگنمایی"], "ms-settings:display", Link),
    s!("wallpaper", "Wallpaper", "تصویر پس‌زمینه", ["wallpaper", "background", "والپیپر", "پس زمینه"], "ms-settings:personalization-background", Picker),
    s!("powerplan", "Power plan", "طرح انرژی", ["power", "performance", "battery", "انرژی", "باتری"], "ms-settings:powersleep", Picker),
    s!("nightlight", "Night light", "نور شب", ["night", "blue light", "شب"], "ms-settings:nightlight", Link),
    s!("focus", "Focus", "تمرکز", ["focus", "do not disturb", "dnd", "مزاحم نشوید"], "ms-settings:focus", Link),
    s!("batterysaver", "Battery saver", "صرفه‌جویی باتری", ["saver", "battery", "باتری"], "ms-settings:batterysaver", Link),
    s!("keyboard", "Keyboard language", "زبان کیبورد", ["language", "keyboard", "layout", "زبان", "کیبورد"], "ms-settings:regionlanguage", Toggle),
    s!("notifications", "Notifications", "اعلان‌ها", ["notification", "اعلان"], "ms-settings:notifications", Link),
    s!("defaultapps", "Default apps", "برنامه‌های پیش‌فرض", ["default", "پیش فرض"], "ms-settings:defaultapps", Link),
    s!("apps", "Installed apps", "برنامه‌های نصب‌شده", ["uninstall", "apps", "حذف برنامه"], "ms-settings:appsfeatures", Link),
    s!("storage", "Storage", "فضای ذخیره‌سازی", ["disk", "storage", "space", "دیسک", "فضا"], "ms-settings:storagesense", Link),
    s!("update", "Windows Update", "به‌روزرسانی ویندوز", ["update", "آپدیت", "بروزرسانی"], "ms-settings:windowsupdate", Link),
    s!("datetime", "Date and time", "تاریخ و ساعت", ["date", "time", "clock", "تاریخ", "ساعت"], "ms-settings:dateandtime", Link),
    s!("mouse", "Mouse", "ماوس", ["mouse", "cursor", "ماوس"], "ms-settings:mousetouchpad", Link),
    s!("printers", "Printers", "چاپگرها", ["printer", "پرینتر", "چاپگر"], "ms-settings:printers", Link),
    s!("about", "About this PC", "درباره این رایانه", ["about", "pc name", "specs", "مشخصات"], "ms-settings:about", Link),
    s!("lock", "Lock", "قفل", ["lock", "قفل"], "", Action),
    s!("sleep", "Sleep", "خواب", ["sleep", "خواب"], "", Action),
    s!("restart", "Restart", "راه‌اندازی دوباره", ["restart", "reboot", "ری استارت", "ریستارت"], "", Action),
    s!("shutdown", "Shut down", "خاموش کردن", ["shutdown", "shut down", "power off", "خاموش"], "", Action),
    s!("signout", "Sign out", "خروج از حساب", ["sign out", "log off", "logout", "خروج"], "", Action),
];

pub fn find(id: &str) -> Option<&'static Setting> {
    CATALOG.iter().find(|s| s.id == id).or_else(|| crate::setcat::find(id))
}

/// Open a settings page (the ↗ link).
pub fn open_uri(uri: &str, mode: Mode) -> Res<Value> {
    if !uri.starts_with("ms-settings:") {
        return Err("only ms-settings: pages".into());
    }
    if mode == Mode::DryRun {
        return dry(format!("open {uri}"));
    }
    let w = wide(uri);
    let r = unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, windows::core::w!("open"), PCWSTR(w.as_ptr()), PCWSTR::null(), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(json!({"opened": uri})) } else { Err(format!("could not open {uri}")) }
}

// ---------------------------------------------------------------------------------------------------------------
// registry helpers (HKCU)

pub fn reg_dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let (k, n) = (wide(key), wide(name));
    let mut v = 0u32;
    let mut sz = 4u32;
    let r = unsafe { RegGetValueW(root, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut sz)) };
    (r == ERROR_SUCCESS).then_some(v)
}

pub fn reg_string(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (k, n) = (wide(key), wide(name));
    let mut b = vec![0u16; 2048];
    let mut sz = (b.len() * 2) as u32;
    let r = unsafe { RegGetValueW(root, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut sz)) };
    (r == ERROR_SUCCESS).then(|| from_wide(&b))
}

pub(crate) fn reg_set_dword(key: &str, name: &str, v: u32) -> Res<()> {
    let (k, n) = (wide(key), wide(name));
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), REG_DWORD.0, Some(&v as *const _ as *const _), 4) };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("registry write {key}\\{name}: {}", r.0)) }
}

fn reg_set_string(key: &str, name: &str, v: &str) -> Res<()> {
    let (k, n, w) = (wide(key), wide(name), wide(v));
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), REG_SZ.0, Some(w.as_ptr() as *const _), (w.len() * 2) as u32) };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("registry write {key}\\{name}: {}", r.0)) }
}

pub(crate) fn broadcast_setting(what: &str) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let w = wide(what);
    let mut r = 0usize;
    unsafe {
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w.as_ptr() as isize), SMTO_ABORTIFHUNG, 500, Some(&mut r));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// dark mode and accent

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// (apps dark, system dark)
pub fn dark_mode() -> (bool, bool) {
    let apps = reg_dword(HKEY_CURRENT_USER, PERSONALIZE, "AppsUseLightTheme").unwrap_or(1) == 0;
    let sys = reg_dword(HKEY_CURRENT_USER, PERSONALIZE, "SystemUsesLightTheme").unwrap_or(1) == 0;
    (apps, sys)
}

pub fn set_dark_mode(on: bool, mode: Mode) -> Res<Value> {
    let (apps, sys) = dark_mode();
    if mode == Mode::DryRun {
        return dry(format!("turn dark mode {} (now apps {}, system {})", if on { "on" } else { "off" }, if apps { "dark" } else { "light" }, if sys { "dark" } else { "light" }));
    }
    let v = if on { 0 } else { 1 };
    reg_set_dword(PERSONALIZE, "AppsUseLightTheme", v)?;
    reg_set_dword(PERSONALIZE, "SystemUsesLightTheme", v)?;
    broadcast_setting("ImmersiveColorSet");
    Ok(json!({"dark": on}))
}

/// Windows accent colour as 0xRRGGBB (DWM AccentColor is stored as 0xAABBGGRR).
pub fn windows_accent() -> Option<u32> {
    let v = reg_dword(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\DWM", "AccentColor")?;
    let (r, g, b) = (v & 0xFF, (v >> 8) & 0xFF, (v >> 16) & 0xFF);
    Some((r << 16) | (g << 8) | b)
}

// ---------------------------------------------------------------------------------------------------------------
// battery and power plan

#[derive(Clone, Debug, Default)]
pub struct Battery {
    pub present: bool,
    pub percent: u32,
    pub charging: bool,
    pub on_ac: bool,
    /// seconds left, when Windows knows
    pub seconds_left: Option<u32>,
    pub saver: bool,
}

pub fn battery() -> Battery {
    use windows::Win32::System::Power::*;
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() {
        return Battery::default();
    }
    let present = s.BatteryFlag & 128 == 0 && s.BatteryFlag != 255;
    Battery {
        present,
        percent: if s.BatteryLifePercent <= 100 { s.BatteryLifePercent as u32 } else { 0 },
        charging: s.BatteryFlag & 8 != 0,
        on_ac: s.ACLineStatus == 1,
        seconds_left: (s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime),
        saver: s.SystemStatusFlag == 1,
    }
}

/// "3 h 20 m"
pub fn format_duration(secs: u32) -> String {
    let (h, m) = (secs / 3600, (secs % 3600) / 60);
    if h > 0 { format!("{h} h {m} m") } else { format!("{m} m") }
}

#[derive(Clone, Debug)]
pub struct PowerPlan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

fn plan_name(g: &windows::core::GUID) -> String {
    use windows::Win32::System::Power::*;
    unsafe {
        let mut sz = 0u32;
        let _ = PowerReadFriendlyName(None, Some(g), None, None, None, &mut sz);
        if sz == 0 {
            return String::new();
        }
        let mut b = vec![0u8; sz as usize];
        if PowerReadFriendlyName(None, Some(g), None, None, Some(b.as_mut_ptr()), &mut sz) != ERROR_SUCCESS {
            return String::new();
        }
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        from_wide(&w)
    }
}

pub fn power_plans() -> Vec<PowerPlan> {
    use windows::Win32::System::Power::*;
    let mut out = vec![];
    unsafe {
        let mut act: *mut windows::core::GUID = std::ptr::null_mut();
        let active = if PowerGetActiveScheme(None, &mut act) == ERROR_SUCCESS && !act.is_null() {
            let g = *act;
            let _ = LocalFree(Some(HLOCAL(act as *mut _)));
            Some(g)
        } else {
            None
        };
        for i in 0..32 {
            let mut g = windows::core::GUID::zeroed();
            let mut sz = size_of::<windows::core::GUID>() as u32;
            if PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some(&mut g as *mut _ as *mut u8), &mut sz) != ERROR_SUCCESS {
                break;
            }
            out.push(PowerPlan { guid: format!("{g:?}"), name: plan_name(&g), active: Some(g) == active });
        }
    }
    out
}

pub fn set_power_plan(guid_or_name: &str, mode: Mode) -> Res<Value> {
    use windows::Win32::System::Power::*;
    let plans = power_plans();
    let p = plans.iter().find(|p| p.guid.eq_ignore_ascii_case(guid_or_name) || p.name.eq_ignore_ascii_case(guid_or_name)).ok_or("no such power plan")?;
    if mode == Mode::DryRun {
        return dry(format!("make \"{}\" the active power plan", p.name));
    }
    let g = windows::core::GUID::try_from(p.guid.as_str()).map_err(|_| "bad guid")?;
    let r = unsafe { PowerSetActiveScheme(None, Some(&g)) };
    if r == ERROR_SUCCESS { Ok(json!({"power_plan": p.name})) } else { Err(format!("power plan change failed: {}", r.0)) }
}

// ---------------------------------------------------------------------------------------------------------------
// keyboard language (the فا / ENG mark)

/// The layout in use where the user types: the focused child's thread (a Store app or a console lives in a frame
/// of another process, whose own layout says nothing), else the front window's.
fn layout_in_front() -> isize {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let fg = GetForegroundWindow();
        let tid = if fg.is_invalid() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let mut gi = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if tid != 0 && GetGUIThreadInfo(tid, &mut gi).is_ok() && !gi.hwndFocus.is_invalid() {
            let t2 = GetWindowThreadProcessId(gi.hwndFocus, None);
            let h = GetKeyboardLayout(t2).0 as isize;
            if t2 != 0 && h != 0 {
                return h;
            }
        }
        GetKeyboardLayout(tid).0 as isize
    }
}

/// Language of the foreground window's keyboard layout: (LANGID, mark "فا" / "ENG" / short code).
pub fn keyboard_language() -> (u16, String) {
    let lang = (layout_in_front() as usize & 0xFFFF) as u16;
    (lang, lang_mark(lang))
}

pub fn lang_mark(lang: u16) -> String {
    match lang & 0x3FF {
        0x29 => "فا".into(),
        0x09 => "ENG".into(),
        0x01 => "ع".into(),
        0x07 => "DEU".into(),
        0x0C => "FRA".into(),
        0x1F => "TUR".into(),
        _ => {
            // Windows' own three letters ("ESN", "RUS"); the number only for a language it does not know
            use windows::Win32::Globalization::*;
            let mut loc = [0u16; 85];
            let mut name = [0u16; 16];
            let got = unsafe { LCIDToLocaleName(lang as u32, Some(&mut loc), 0) } > 0 && unsafe { GetLocaleInfoEx(PCWSTR(loc.as_ptr()), LOCALE_SABBREVLANGNAME, Some(&mut name)) } > 1;
            if got { from_wide(&name).to_uppercase() } else { format!("{lang:04X}") }
        }
    }
}

/// Installed keyboard layouts: (HKL as isize, language id, "Persian (Iran)" style name), in Windows' order.
pub fn keyboard_layouts() -> Vec<(isize, u16, String)> {
    use windows::Win32::Globalization::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let mut v = vec![HKL::default(); 32];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut v)) } as usize;
    v[..n.min(32)]
        .iter()
        .map(|h| {
            let lang = (h.0 as usize & 0xFFFF) as u16;
            let mut name = [0u16; 128];
            let mut loc = [0u16; 85];
            let got = unsafe { LCIDToLocaleName(lang as u32, Some(&mut loc), 0) };
            let display = if got > 0 {
                let k = unsafe { GetLocaleInfoEx(PCWSTR(loc.as_ptr()), LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut name)) };
                if k > 1 { from_wide(&name) } else { String::new() }
            } else {
                String::new()
            };
            (h.0 as isize, lang, if display.is_empty() { lang_mark(lang) } else { display })
        })
        .collect()
}

/// Switch the input language of window `target` (and its focused child) to layout `hkl`, the way the language
/// list does it. The window keeps its own layout, as Windows does per app.
pub fn set_keyboard_layout(target: isize, hkl: isize, mode: Mode) -> Res<Value> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    if mode == Mode::DryRun {
        return dry(format!("switch window {target:#x} to layout {hkl:#x}"));
    }
    unsafe {
        let top = HWND(target as *mut _);
        let tid = GetWindowThreadProcessId(top, None);
        let mut gi = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let focus = if tid != 0 && GetGUIThreadInfo(tid, &mut gi).is_ok() && !gi.hwndFocus.is_invalid() { gi.hwndFocus } else { top };
        let _ = PostMessageW(Some(focus), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl));
        if focus != top {
            let _ = PostMessageW(Some(top), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl));
        }
    }
    Ok(json!({"keyboard": lang_mark((hkl as usize & 0xFFFF) as u16)}))
}

/// Switch the foreground window to the next installed layout (what a click on the mark does).
pub fn next_keyboard_language(mode: Mode) -> Res<Value> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let (cur, mark) = keyboard_language();
    let mut v = vec![HKL::default(); 16];
    let n = unsafe { GetKeyboardLayoutList(Some(&mut v)) } as usize;
    let list = &v[..n.min(16)];
    if list.len() < 2 {
        return Err("only one keyboard layout is installed".into());
    }
    // the layout itself first: two layouts of one language would otherwise be left and entered forever
    let now = layout_in_front();
    let i = list.iter().position(|h| h.0 as isize == now).or_else(|| list.iter().position(|h| (h.0 as usize & 0xFFFF) as u16 == cur)).unwrap_or(0);
    let next = list[(i + 1) % list.len()];
    let next_mark = lang_mark((next.0 as usize & 0xFFFF) as u16);
    if mode == Mode::DryRun {
        return dry(format!("switch keyboard from {mark} to {next_mark}"));
    }
    unsafe {
        let fg = GetForegroundWindow();
        PostMessageW(Some(fg), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(next.0 as isize)).map_err(|e| e.message())?;
    }
    Ok(json!({"keyboard": next_mark}))
}

// ---------------------------------------------------------------------------------------------------------------
// system proxy (the shield) and VPNs

const INET: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

#[derive(Clone, Debug, Default)]
pub struct Proxy {
    pub enabled: bool,
    pub server: String,
    pub pac: String,
    pub bypass: String,
}

impl Proxy {
    /// shield on: a proxy or a PAC script is in use
    pub fn on(&self) -> bool {
        self.enabled || !self.pac.is_empty()
    }
    /// points at this PC (v2rayN, Clash and friends)
    pub fn local(&self) -> bool {
        let s = self.server.to_lowercase();
        s.contains("127.0.0.1") || s.contains("localhost") || s.contains("[::1]")
    }
}

pub fn proxy() -> Proxy {
    Proxy {
        enabled: reg_dword(HKEY_CURRENT_USER, INET, "ProxyEnable").unwrap_or(0) != 0,
        server: reg_string(HKEY_CURRENT_USER, INET, "ProxyServer").unwrap_or_default(),
        pac: reg_string(HKEY_CURRENT_USER, INET, "AutoConfigURL").unwrap_or_default(),
        bypass: reg_string(HKEY_CURRENT_USER, INET, "ProxyOverride").unwrap_or_default(),
    }
}

/// Turn the system proxy on (to `server`, or the last one) or off. Never run by tests.
pub fn set_proxy(on: bool, server: Option<&str>, mode: Mode) -> Res<Value> {
    use windows::Win32::Networking::WinInet::*;
    let cur = proxy();
    let srv = server.map(|s| s.to_string()).unwrap_or(cur.server.clone());
    if on && srv.is_empty() {
        return Err("no proxy server known".into());
    }
    if mode == Mode::DryRun {
        return dry(if on { format!("turn the system proxy on ({srv})") } else { "turn the system proxy off".into() });
    }
    if on {
        reg_set_string(INET, "ProxyServer", &srv)?;
    }
    reg_set_dword(INET, "ProxyEnable", on as u32)?;
    unsafe {
        let _ = InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0);
        let _ = InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0);
    }
    Ok(json!({"proxy": on, "server": srv}))
}

/// Running processes by exe name (lower case).
pub fn running(names: &[&str]) -> Vec<String> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = vec![];
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = from_wide(&e.szExeFile).to_lowercase();
            if names.contains(&n.as_str()) && !out.contains(&n) {
                out.push(n);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Network adapters that are up: (name, description).
pub fn adapters_up() -> Vec<(String, String)> {
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::Networking::WinSock::AF_UNSPEC;
    let mut out = vec![];
    unsafe {
        let mut sz = 16 * 1024u32;
        let mut buf = vec![0u8; sz as usize];
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut r = GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr() as *mut _), &mut sz);
        if r == ERROR_BUFFER_OVERFLOW.0 {
            buf = vec![0u8; sz as usize];
            r = GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr() as *mut _), &mut sz);
        }
        if r != 0 {
            return out;
        }
        let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            if a.OperStatus == windows::Win32::NetworkManagement::Ndis::IfOperStatusUp {
                out.push((a.FriendlyName.to_string().unwrap_or_default(), a.Description.to_string().unwrap_or_default()));
            }
            p = a.Next;
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct Vpn {
    pub id: &'static str,
    pub name: &'static str,
    pub installed_running: bool,
    pub connected: bool,
    pub detail: String,
    /// false: the app has no switch of its own without administrator rights; its tile opens the app
    pub can_switch: bool,
    /// its program (opened when it cannot be switched from here); empty for v2rayN and Windscribe
    pub app: String,
}

/// Known VPN / proxy tools: v2rayN (its switch = the system proxy it set), Windscribe, and the others in vpn.rs
/// (OpenVPN, WireGuard, WARP, Proton VPN, NordVPN) when installed. Cheap (one process walk, one adapter list): the
/// bar reads it every few seconds, so each tile follows its app.
pub fn vpns() -> Vec<Vpn> {
    let mut names = vec!["v2rayn.exe", "windscribe.exe", "windscribeservice.exe"];
    names.extend(crate::vpn::proc_names());
    let run = running(&names);
    let px = proxy();
    let ups = adapters_up();
    let ws_adapter = ups.iter().find(|(n, d)| n.to_lowercase().contains("windscribe") || d.to_lowercase().contains("windscribe"));
    vec![
        Vpn {
            id: "v2rayn",
            name: "v2rayN",
            installed_running: run.iter().any(|n| n == "v2rayn.exe"),
            connected: px.enabled && px.local(),
            detail: if px.enabled { px.server.clone() } else { "system proxy off".into() },
            can_switch: true,
            app: String::new(),
        },
    ]
    .into_iter()
    .chain(std::path::Path::new(WINDSCRIBE_DIR).join("windscribe-cli.exe").is_file().then(|| Vpn {
            id: "windscribe",
            name: "Windscribe",
            installed_running: run.iter().any(|n| n.starts_with("windscribe")),
            connected: ws_adapter.is_some(),
            detail: ws_adapter.map(|(n, _)| n.clone()).unwrap_or_default(),
            can_switch: true,
            app: String::new(),
        }))
    .chain(crate::vpn::detect(&|p| std::path::Path::new(p).is_file(), &run, &ups))
    .collect()
}

const WINDSCRIBE_DIR: &str = r"C:\Program Files\Windscribe";

/// Run Windscribe's own CLI hidden (no window, no input: with an open input it waits forever) and give its output.
/// It is stopped after `wait_s` seconds.
fn windscribe_cli(args: &[&str], wait_s: u64) -> Res<String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::path::Path::new(WINDSCRIBE_DIR).join("windscribe-cli.exe");
    if !exe.is_file() {
        return Err("Windscribe is not installed".into());
    }
    // the answer goes to a file: a pipe kept open by a child of the CLI would block the read forever
    let out_path = std::env::temp_dir().join(format!("rtb-windscribe-{}-{}.txt", std::process::id(), args.join("-")));
    let file = std::fs::File::create(&out_path).map_err(|e| format!("windscribe-cli: {e}"))?;
    let mut ch = Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::from(file)).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW).spawn().map_err(|e| format!("windscribe-cli: {e}"))?;
    let t0 = std::time::Instant::now();
    loop {
        match ch.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed().as_secs() < wait_s => std::thread::sleep(std::time::Duration::from_millis(100)),
            _ => {
                let _ = ch.kill();
                return Err(format!("windscribe-cli {} did not finish in {wait_s} s", args.join(" ")));
            }
        }
    }
    let mut out = String::new();
    if let Ok(mut f) = std::fs::File::open(&out_path) {
        let _ = f.read_to_string(&mut out);
    }
    let _ = std::fs::remove_file(&out_path);
    Ok(out)
}

/// Parse `windscribe-cli status` output (handles both older `Login state`/`Connect state:` and newer `Login:`/`Connection:`).
pub fn windscribe_ready(out: &str) -> bool {
    out.lines().any(|l| {
        let t = l.trim_start();
        t.starts_with("Login state") || t.starts_with("Login:") || t.starts_with("Connect state") || t.starts_with("Connection:")
    })
}

pub fn windscribe_connected(out: &str) -> bool {
    out.lines().any(|l| {
        let t = l.trim_start();
        if let Some(rest) = t.strip_prefix("Connect state:").or_else(|| t.strip_prefix("Connection:")) {
            let v = rest.trim();
            v.starts_with("Connected") && !v.starts_with("Disconnected")
        } else {
            false
        }
    })
}

/// Connect or disconnect Windscribe in the background (its window stays closed). Windscribe itself is started
/// first when it is not running.
fn set_windscribe(on: bool, mode: Mode) -> Res<Value> {
    if mode == Mode::DryRun {
        return dry(format!("{} Windscribe", if on { "connect" } else { "disconnect" }));
    }
    if running(&["windscribe.exe"]).is_empty() {
        if !on {
            // not running: nothing is connected through it
            return Ok(json!({"windscribe": false}));
        }
        let exe = std::path::Path::new(WINDSCRIBE_DIR).join("Windscribe.exe");
        std::process::Command::new(exe).spawn().map_err(|e| format!("Windscribe: {e}"))?;
        // the CLI talks to the running app
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if windscribe_cli(&["status"], 5).is_ok_and(|s| windscribe_ready(&s)) {
                break;
            }
        }
    }
    let out = windscribe_cli(&[if on { "connect" } else { "disconnect" }], 60)?;
    // the CLI may answer before the tunnel is up or down: wait up to 15 s for the state to settle
    let mut connected = !on;
    for _ in 0..15 {
        let st = windscribe_cli(&["status"], 8).unwrap_or_default();
        connected = windscribe_connected(&st);
        if connected == on {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    if connected != on {
        let why = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no answer").trim().to_string();
        return Err(format!("Windscribe did not {}: {why}", if on { "connect" } else { "disconnect" }));
    }
    Ok(json!({"windscribe": on}))
}

pub fn set_vpn(id: &str, on: bool, mode: Mode) -> Res<Value> {
    match id {
        "v2rayn" => set_proxy(on, None, mode),
        "windscribe" => set_windscribe(on, mode),
        other => crate::vpn::set(other, on, mode),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wi-Fi and Bluetooth radios, Wi-Fi connection

#[derive(Clone, Debug, Default)]
pub struct WifiNow {
    pub ssid: String,
    /// 0..100
    pub signal: u32,
    pub connected: bool,
    pub interfaces: u32,
}

pub fn wifi() -> WifiNow {
    use windows::Win32::NetworkManagement::WiFi::*;
    let mut out = WifiNow::default();
    unsafe {
        let mut h = HANDLE::default();
        let mut ver = 0u32;
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return out;
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            let l = &*list;
            out.interfaces = l.dwNumberOfItems;
            let items = std::slice::from_raw_parts(l.InterfaceInfo.as_ptr(), l.dwNumberOfItems as usize);
            for it in items {
                let mut sz = 0u32;
                let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
                if WlanQueryInterface(h, &it.InterfaceGuid, wlan_intf_opcode_current_connection, None, &mut sz, &mut data, None) == 0 && !data.is_null() {
                    let c = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                    if c.isState == wlan_interface_state_connected {
                        let s = &c.wlanAssociationAttributes.dot11Ssid;
                        out.ssid = String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(32)]).into_owned();
                        out.signal = c.wlanAssociationAttributes.wlanSignalQuality;
                        out.connected = true;
                    }
                    WlanFreeMemory(data);
                }
                if out.connected {
                    break;
                }
            }
            WlanFreeMemory(list as *const _);
        }
        WlanCloseHandle(h, None);
    }
    // with Location services off the WLAN query is denied: the connected network comes from the connection
    // manager then (wlan::state's fallback)
    if !out.connected && out.interfaces > 0 {
        if let Some(n) = crate::wlan::state().networks.into_iter().find(|n| n.connected) {
            out.ssid = n.ssid;
            out.signal = n.signal;
            out.connected = true;
        }
    }
    out
}

/// Visible Wi-Fi networks: (ssid, signal 0..100, secured, connected), strongest first.
pub fn wifi_networks() -> Vec<(String, u32, bool, bool)> {
    use windows::Win32::NetworkManagement::WiFi::*;
    let mut out: Vec<(String, u32, bool, bool)> = vec![];
    unsafe {
        let mut h = HANDLE::default();
        let mut ver = 0u32;
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return out;
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            let l = &*list;
            let items = std::slice::from_raw_parts(l.InterfaceInfo.as_ptr(), l.dwNumberOfItems as usize);
            for it in items {
                let mut nl: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
                if WlanGetAvailableNetworkList(h, &it.InterfaceGuid, 0, None, &mut nl) == 0 && !nl.is_null() {
                    let n = &*nl;
                    for net in std::slice::from_raw_parts(n.Network.as_ptr(), n.dwNumberOfItems as usize) {
                        let s = &net.dot11Ssid;
                        let ssid = String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(32)]).into_owned();
                        if ssid.is_empty() || out.iter().any(|o| o.0 == ssid) {
                            continue;
                        }
                        out.push((ssid, net.wlanSignalQuality, net.bSecurityEnabled.as_bool(), net.dwFlags & 1 != 0));
                    }
                    WlanFreeMemory(nl as *const _);
                }
            }
            WlanFreeMemory(list as *const _);
        }
        WlanCloseHandle(h, None);
    }
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

/// Radio states: (kind "WiFi"/"Bluetooth"/..., on). Uses Windows.Devices.Radios.
pub fn radios() -> Res<Vec<(String, bool)>> {
    use windows::Devices::Radios::*;
    let list = Radio::GetRadiosAsync().map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    let mut out = vec![];
    for r in list {
        let kind = match r.Kind() {
            Ok(RadioKind::WiFi) => "WiFi",
            Ok(RadioKind::Bluetooth) => "Bluetooth",
            Ok(RadioKind::MobileBroadband) => "MobileBroadband",
            Ok(RadioKind::FM) => "FM",
            _ => "Other",
        };
        out.push((kind.to_string(), r.State().map(|s| s == RadioState::On).unwrap_or(false)));
    }
    Ok(out)
}

/// Turn the Wi-Fi or Bluetooth radio on/off. `kind` = "wifi" | "bluetooth".
pub fn set_radio(kind: &str, on: bool, mode: Mode) -> Res<Value> {
    use windows::Devices::Radios::*;
    let want = match kind {
        "wifi" => RadioKind::WiFi,
        "bluetooth" => RadioKind::Bluetooth,
        _ => return Err("radio kind is wifi or bluetooth".into()),
    };
    let list = Radio::GetRadiosAsync().map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    let r = list.into_iter().find(|r| r.Kind().ok() == Some(want)).ok_or(format!("no {kind} radio"))?;
    let now = r.State().map(|s| s == RadioState::On).unwrap_or(false);
    if mode == Mode::DryRun {
        return dry(format!("turn {kind} {} (now {})", if on { "on" } else { "off" }, if now { "on" } else { "off" }));
    }
    let access = Radio::RequestAccessAsync().map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    if access != RadioAccessStatus::Allowed {
        return Err(format!("Windows did not allow radio control ({access:?})"));
    }
    let res = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    if res == RadioAccessStatus::Allowed { Ok(json!({kind: on})) } else { Err(format!("{kind} change refused ({res:?})")) }
}

// ---------------------------------------------------------------------------------------------------------------
// brightness (laptop panels through WMI; external monitors usually say "not supported")

fn wmi() -> Res<windows::Win32::System::Wmi::IWbemServices> {
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Wmi::*;
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        let svc = loc.ConnectServer(&windows::core::BSTR::from("ROOT\\WMI"), &windows::core::BSTR::new(), &windows::core::BSTR::new(), &windows::core::BSTR::new(), 0, &windows::core::BSTR::new(), None).map_err(|e| e.message())?;
        let _ = CoSetProxyBlanket(&svc, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE);
        Ok(svc)
    }
}

fn wmi_first(svc: &windows::Win32::System::Wmi::IWbemServices, class: &str) -> Res<windows::Win32::System::Wmi::IWbemClassObject> {
    use windows::Win32::System::Wmi::*;
    unsafe {
        let q = windows::core::BSTR::from(format!("SELECT * FROM {class}"));
        let en = svc.ExecQuery(&windows::core::BSTR::from("WQL"), &q, WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).map_err(|e| e.message())?;
        let mut objs = [None];
        let mut n = 0u32;
        let _ = en.Next(2000, &mut objs, &mut n);
        objs[0].take().filter(|_| n == 1).ok_or_else(|| "brightness is not supported on this display".to_string())
    }
}

/// Brightness 0..100 of the built-in panel (WMI), falling back to external monitors via DDC/CI.
pub fn brightness() -> Option<u32> {
    use windows::Win32::System::Variant::*;
    let wmi_val = (|| -> Option<u32> {
        unsafe {
            let svc = wmi().ok()?;
            let o = wmi_first(&svc, "WmiMonitorBrightness").ok()?;
            let mut v = VARIANT::default();
            o.Get(windows::core::w!("CurrentBrightness"), 0, &mut v, None, None).ok()?;
            let b = VariantToUInt32(&v).ok();
            let _ = VariantClear(&mut v);
            b
        }
    })();
    wmi_val.or_else(crate::ddc::brightness)
}

pub fn set_brightness(level: u32, mode: Mode) -> Res<Value> {
    use windows::Win32::System::Variant::*;
    let wmi_cur = (|| -> Option<u32> {
        unsafe {
            let svc = wmi().ok()?;
            let o = wmi_first(&svc, "WmiMonitorBrightness").ok()?;
            let mut v = VARIANT::default();
            o.Get(windows::core::w!("CurrentBrightness"), 0, &mut v, None, None).ok()?;
            let b = VariantToUInt32(&v).ok();
            let _ = VariantClear(&mut v);
            b
        }
    })();
    let Some(cur) = wmi_cur else {
        return crate::ddc::set_brightness(level, mode);
    };
    let level = level.min(100);
    if mode == Mode::DryRun {
        return dry(format!("set brightness from {cur} to {level}"));
    }
    unsafe {
        let svc = wmi()?;
        let inst = wmi_first(&svc, "WmiMonitorBrightnessMethods")?;
        let mut path = VARIANT::default();
        inst.Get(windows::core::w!("__PATH"), 0, &mut path, None, None).map_err(|e| e.message())?;
        let path_b = windows::core::BSTR::from(take_pwstr(VariantToStringAlloc(&path).map_err(|e| e.message())?));
        let mut class = None;
        svc.GetObject(&windows::core::BSTR::from("WmiMonitorBrightnessMethods"), Default::default(), None, Some(&mut class), None).map_err(|e| e.message())?;
        let class = class.ok_or("no class")?;
        let mut in_def = None;
        class.GetMethod(windows::core::w!("WmiSetBrightness"), 0, &mut in_def, std::ptr::null_mut()).map_err(|e| e.message())?;
        let args = in_def.ok_or("no method")?.SpawnInstance(0).map_err(|e| e.message())?;
        // WMI takes a uint32 argument as VT_I4 (a VT_UI4 is refused as a type mismatch: the slider did nothing)
        let vt = VARIANT::from(0i32);
        let vb = VARIANT::from(level as u8);
        args.Put(windows::core::w!("Timeout"), 0, &vt, 0).map_err(|e| e.message())?;
        args.Put(windows::core::w!("Brightness"), 0, &vb, 0).map_err(|e| e.message())?;
        svc.ExecMethod(&path_b, &windows::core::BSTR::from("WmiSetBrightness"), Default::default(), None, &args, None, None).map_err(|e| e.message())?;
    }
    Ok(json!({"brightness": level}))
}

// ---------------------------------------------------------------------------------------------------------------
// display resolution and wallpaper

#[derive(Clone, Debug)]
pub struct DisplayMode {
    pub device: String,
    pub w: u32,
    pub h: u32,
    pub hz: u32,
}

fn devmode() -> windows::Win32::Graphics::Gdi::DEVMODEW {
    windows::Win32::Graphics::Gdi::DEVMODEW { dmSize: size_of::<windows::Win32::Graphics::Gdi::DEVMODEW>() as u16, ..Default::default() }
}

pub fn display_mode(device: &str) -> Option<DisplayMode> {
    use windows::Win32::Graphics::Gdi::*;
    let d = wide(device);
    let mut dm = devmode();
    unsafe { EnumDisplaySettingsExW(PCWSTR(d.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm, ENUM_DISPLAY_SETTINGS_FLAGS(0)) }.as_bool().then(|| DisplayMode { device: device.into(), w: dm.dmPelsWidth, h: dm.dmPelsHeight, hz: dm.dmDisplayFrequency })
}

/// Resolutions the display offers (each size once, its highest refresh rate), biggest first.
pub fn display_modes(device: &str) -> Vec<DisplayMode> {
    use windows::Win32::Graphics::Gdi::*;
    let d = wide(device);
    let mut out: Vec<DisplayMode> = vec![];
    let mut i = 0;
    loop {
        let mut dm = devmode();
        if !unsafe { EnumDisplaySettingsExW(PCWSTR(d.as_ptr()), ENUM_DISPLAY_SETTINGS_MODE(i), &mut dm, ENUM_DISPLAY_SETTINGS_FLAGS(0)) }.as_bool() {
            break;
        }
        i += 1;
        if dm.dmBitsPerPel < 32 {
            continue;
        }
        match out.iter_mut().find(|m| m.w == dm.dmPelsWidth && m.h == dm.dmPelsHeight) {
            Some(m) => m.hz = m.hz.max(dm.dmDisplayFrequency),
            None => out.push(DisplayMode { device: device.into(), w: dm.dmPelsWidth, h: dm.dmPelsHeight, hz: dm.dmDisplayFrequency }),
        }
    }
    out.sort_by(|a, b| (b.w * b.h).cmp(&(a.w * a.h)));
    out
}

/// Change resolution. DryRun asks Windows whether the mode would work (CDS_TEST changes nothing).
/// The UI shows "Keep? Revert 15" after an Apply and calls this again with the old size.
pub fn set_resolution(device: &str, w: u32, h: u32, mode: Mode) -> Res<Value> {
    use windows::Win32::Graphics::Gdi::*;
    let modes = display_modes(device);
    let m = modes.iter().find(|m| m.w == w && m.h == h).ok_or("this display does not offer that resolution")?;
    let d = wide(device);
    let mut dm = devmode();
    dm.dmPelsWidth = w;
    dm.dmPelsHeight = h;
    dm.dmDisplayFrequency = m.hz;
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    let flags = if mode == Mode::DryRun { CDS_TEST } else { CDS_TYPE(0) };
    let r = unsafe { ChangeDisplaySettingsExW(PCWSTR(d.as_ptr()), Some(&dm), None, flags, None) };
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("set {device} to {w} x {h} @ {} Hz", m.hz), "windows_test": if r == DISP_CHANGE_SUCCESSFUL { "ok" } else { "refused" }}));
    }
    if r == DISP_CHANGE_SUCCESSFUL { Ok(json!({"resolution": [w, h]})) } else { Err(format!("resolution change failed ({})", r.0)) }
}

/// Wallpaper path per monitor (IDesktopWallpaper).
pub fn wallpapers() -> Vec<(String, String)> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    let mut out = vec![];
    unsafe {
        let Ok(dw) = CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) else { return out };
        let n = dw.GetMonitorDevicePathCount().unwrap_or(0);
        for i in 0..n {
            let Ok(id) = dw.GetMonitorDevicePathAt(i) else { continue };
            let wp = dw.GetWallpaper(PCWSTR(id.0)).map(take_pwstr).unwrap_or_default();
            out.push((take_pwstr(id), wp));
        }
    }
    out
}

pub fn set_wallpaper(path: &str, mode: Mode) -> Res<Value> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    if !std::path::Path::new(path).is_file() {
        return Err("no such picture".into());
    }
    if mode == Mode::DryRun {
        return dry(format!("set wallpaper to {path}"));
    }
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let w = wide(path);
        dw.SetWallpaper(PCWSTR::null(), PCWSTR(w.as_ptr())).map_err(|e| e.message())?;
        // one picture from now on: a running slideshow stops (Windows' own setting: 0 = picture, 2 = slideshow)
        let mut ww = w.clone();
        use windows::Win32::UI::WindowsAndMessaging::*;
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(ww.as_mut_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers");
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), Some(0), KEY_SET_VALUE, &mut hk).is_ok() {
            let zero = 0u32.to_le_bytes();
            let name = wide("BackgroundType");
            let _ = RegSetValueExW(hk, PCWSTR(name.as_ptr()), Some(0), REG_DWORD, Some(&zero));
            let _ = RegCloseKey(hk);
        }
    }
    Ok(json!({"wallpaper": path}))
}

/// The desktop background: the picture now, the last pictures Windows kept, slideshow or one picture, the
/// slideshow folder, slideshow interval in ms, and how the picture fits (0 center, 1 tile, 2 stretch, 3 fit, 4 fill, 5 span).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Background {
    pub current: String,
    pub history: Vec<String>,
    pub slideshow: bool,
    pub folder: String,
    pub position: u32,
    pub slideshow_tick_ms: u32,
}

/// Read the background (IDesktopWallpaper + Windows' own picture history). Call with COM initialised.
pub fn background() -> Background {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    let mut b = Background { position: 4, slideshow_tick_ms: 1_800_000, ..Default::default() };
    let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers";
    for i in 0..5 {
        if let Some(p) = reg_string(HKEY_CURRENT_USER, key, &format!("BackgroundHistoryPath{i}")) {
            if std::path::Path::new(&p).is_file() && !b.history.iter().any(|x: &String| x.eq_ignore_ascii_case(&p)) {
                b.history.push(p);
            }
        }
    }
    unsafe {
        let Ok(dw) = CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) else { return b };
        if let Ok(id) = dw.GetMonitorDevicePathAt(0) {
            b.current = dw.GetWallpaper(PCWSTR(id.0)).map(take_pwstr).unwrap_or_default();
            let _ = take_pwstr(id);
        }
        b.position = dw.GetPosition().map(|p| p.0 as u32).unwrap_or(4);
        // the status flag is not always set for a running slideshow; Windows' own setting says it too
        b.slideshow = dw.GetStatus().is_ok_and(|s| s.0 & DSS_SLIDESHOW.0 != 0) || reg_dword(HKEY_CURRENT_USER, key, "BackgroundType") == Some(2);
        if let Ok(arr) = dw.GetSlideshow() {
            if let Ok(item) = arr.GetItemAt(0) {
                b.folder = item.GetDisplayName(SIGDN_FILESYSPATH).map(take_pwstr).unwrap_or_default();
            }
        }
        let mut opts = DESKTOP_SLIDESHOW_OPTIONS(0);
        let mut tick = 0u32;
        if dw.GetSlideshowOptions(&mut opts, &mut tick).is_ok() && tick > 0 {
            b.slideshow_tick_ms = tick;
        }
    }
    b
}

/// How the picture fits the screen.
pub fn set_wallpaper_position(pos: u32, mode: Mode) -> Res<Value> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    if pos > 5 {
        return Err("position 0-5".into());
    }
    if mode == Mode::DryRun {
        return dry(format!("set the wallpaper position to {pos}"));
    }
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).map_err(|e| e.message())?;
        dw.SetPosition(DESKTOP_WALLPAPER_POSITION(pos as i32)).map_err(|e| e.message())?;
    }
    Ok(json!({"position": pos}))
}

/// A slideshow of the pictures in `folder`.
pub fn set_slideshow(folder: &str, mode: Mode) -> Res<Value> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    if !std::path::Path::new(folder).is_dir() {
        return Err("no such folder".into());
    }
    if mode == Mode::DryRun {
        return dry(format!("slideshow of {folder}"));
    }
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let w = wide(folder);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).map_err(|e| e.message())?;
        let arr: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item).map_err(|e| e.message())?;
        dw.SetSlideshow(&arr).map_err(|e| e.message())?;
    }
    Ok(json!({"slideshow": folder}))
}

/// Set the slideshow picture-change interval in milliseconds, preserving shuffle and other options.
pub fn set_slideshow_interval(tick_ms: u32, mode: Mode) -> Res<Value> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    if tick_ms < 10_000 {
        return Err("slideshow interval too small".into());
    }
    if mode == Mode::DryRun {
        return dry(format!("set slideshow interval to {tick_ms} ms"));
    }
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let mut opts = DESKTOP_SLIDESHOW_OPTIONS(0);
        let mut cur = 0u32;
        let _ = dw.GetSlideshowOptions(&mut opts, &mut cur);
        dw.SetSlideshowOptions(opts, tick_ms).map_err(|e| e.message())?;
    }
    Ok(json!({"slideshow_tick_ms": tick_ms}))
}

/// The slideshow's next picture.
pub fn next_wallpaper(mode: Mode) -> Res<Value> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    if mode == Mode::DryRun {
        return dry("next slideshow picture");
    }
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).map_err(|e| e.message())?;
        dw.AdvanceSlideshow(PCWSTR::null(), DSD_FORWARD).map_err(|e| e.message())?;
    }
    Ok(json!({"next": true}))
}

/// Windows' own picker for one file of the given kinds (`spec` like "*.exe;*.lnk"); blocking, run it on a worker
/// thread with COM.
pub fn pick_file(name: &str, spec: &str) -> Option<String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = d.GetOptions().ok()?;
        // FOS_NODEREFERENCELINKS: a picked shortcut stays a shortcut (its own icon and arguments)
        d.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_NODEREFERENCELINKS).ok()?;
        let (n, sp) = (wide(name), wide(spec));
        let f = [COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(sp.as_ptr()) }];
        let _ = d.SetFileTypes(&f);
        d.Show(None).ok()?;
        let item = d.GetResult().ok()?;
        item.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take_pwstr)
    }
}

/// Windows' own picker for one picture or one folder (blocking: run it on a worker thread with COM).
pub fn pick_path(folder: bool) -> Option<String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = d.GetOptions().ok()?;
        d.SetOptions(opts | FOS_FORCEFILESYSTEM | if folder { FOS_PICKFOLDERS } else { FILEOPENDIALOGOPTIONS(0) }).ok()?;
        if !folder {
            let name = wide("Pictures");
            let spec = wide("*.jpg;*.jpeg;*.png;*.bmp;*.webp;*.jfif");
            let f = [COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }];
            let _ = d.SetFileTypes(&f);
        }
        d.Show(None).ok()?;
        let item = d.GetResult().ok()?;
        item.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take_pwstr)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// power actions

fn enable_shutdown_privilege() {
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::*;
    unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok).is_err() {
            return;
        }
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid).is_ok() {
            let tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
            let _ = AdjustTokenPrivileges(tok, false, Some(&tp), 0, None, None);
        }
        let _ = CloseHandle(tok);
    }
}

/// lock | sleep | restart | shutdown | signout
pub fn power_action(what: &str, mode: Mode) -> Res<Value> {
    use windows::Win32::System::Shutdown::*;
    if !["lock", "sleep", "hibernate", "switch", "restart", "shutdown", "signout"].contains(&what) {
        return Err("unknown power action".into());
    }
    if mode == Mode::DryRun {
        return dry(what.to_string());
    }
    unsafe {
        match what {
            "lock" => LockWorkStation().map_err(|e| e.message())?,
            // back to the sign-in screen, this session stays: what Windows' own Switch user does
            "switch" => windows::Win32::System::RemoteDesktop::WTSDisconnectSession(None, windows::Win32::System::RemoteDesktop::WTS_CURRENT_SESSION, false).map_err(|e| e.message())?,
            "hibernate" => {
                enable_shutdown_privilege();
                if !windows::Win32::System::Power::SetSuspendState(true, false, false) {
                    return Err("hibernate failed".into());
                }
            }
            "sleep" => {
                enable_shutdown_privilege();
                if !windows::Win32::System::Power::SetSuspendState(false, false, false) {
                    return Err("sleep failed".into());
                }
            }
            "restart" | "shutdown" => {
                enable_shutdown_privilege();
                let f = if what == "restart" { EWX_REBOOT } else { EWX_POWEROFF };
                ExitWindowsEx(f, SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED).map_err(|e| e.message())?;
            }
            _ => ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_MAJOR_OTHER).map_err(|e| e.message())?,
        }
    }
    Ok(json!({"done": what}))
}

// ---------------------------------------------------------------------------------------------------------------

/// Does Windows wait for a restart to finish updates, and can this PC hibernate? Read only.
pub fn power_state() -> (bool, bool) {
    use windows::Win32::System::Registry::*;
    let k = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired");
    let mut h = HKEY::default();
    let due = unsafe {
        let ok = RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(k.as_ptr()), Some(0), KEY_READ, &mut h).is_ok();
        if ok {
            let _ = RegCloseKey(h);
        }
        ok
    };
    (due, reg_dword(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Power", "HibernateEnabled") == Some(1))
}

/// The user's account picture (a file Windows keeps), if he has one.
pub fn account_picture() -> Option<String> {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let me = std::env::var("USERPROFILE").ok()?.to_lowercase();
    let dir = std::path::Path::new(&std::env::var("PUBLIC").ok()?).join("AccountPictures");
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let sid = e.file_name().to_string_lossy().into_owned();
        let home = reg_string(HKEY_LOCAL_MACHINE, &format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}"), "ProfileImagePath");
        if home.is_none_or(|h| h.to_lowercase() != me) {
            continue;
        }
        let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\{sid}");
        for n in ["Image192", "Image208", "Image96", "Image240", "Image64"] {
            if let Some(p) = reg_string(HKEY_LOCAL_MACHINE, &key, n).filter(|p| std::path::Path::new(p).is_file()) {
                return Some(p);
            }
        }
    }
    None
}

/// Windows' "Animation effects" switch.
pub fn animations_on() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    on.as_bool()
}

/// Everything the status island and quick panel show, read-only. Call with COM initialised.
pub fn probe() -> Value {
    let tr = std::env::var("RTB_TRACE").is_ok();
    let t0 = std::time::Instant::now();
    let step = |n: &str| if tr { eprintln!("{:>7.1} ms {n}", t0.elapsed().as_secs_f64() * 1000.0) };
    let (apps_dark, sys_dark) = dark_mode();
    let b = battery();
    let (lang, mark) = keyboard_language();
    let px = proxy();
    step("basic");
    let wf = wifi();
    step("wifi");
    let primary = crate::monitors::list().into_iter().next();
    let vp = vpns();
    step("vpns");
    let ra = radios();
    step("radios");
    let br = brightness();
    step("brightness");
    let wp = wallpapers();
    step("wallpapers");
    let snd = crate::audio::probe();
    step("sound");
    let plans = power_plans();
    step("plans");
    json!({
        "dark": {"apps": apps_dark, "system": sys_dark},
        "accent": windows_accent().map(|c| format!("#{c:06X}")),
        "battery": {"present": b.present, "percent": b.percent, "charging": b.charging, "on_ac": b.on_ac, "left": b.seconds_left.map(format_duration), "saver": b.saver},
        "power_plans": plans.iter().map(|p| json!({"name": p.name, "guid": p.guid, "active": p.active})).collect::<Vec<_>>(),
        "keyboard": {"lang": format!("{lang:04X}"), "mark": mark},
        "proxy": {"on": px.on(), "enabled": px.enabled, "server": px.server, "pac": px.pac, "local": px.local()},
        "vpns": vp.iter().map(|v| json!({"id": v.id, "name": v.name, "running": v.installed_running, "connected": v.connected, "detail": v.detail, "can_switch": v.can_switch})).collect::<Vec<_>>(),
        "wifi": {"connected": wf.connected, "ssid": wf.ssid, "signal": wf.signal, "interfaces": wf.interfaces},
        "radios": ra.map(|v| v.iter().map(|(k, on)| json!({"kind": k, "on": on})).collect::<Vec<_>>()).unwrap_or_default(),
        "brightness": br,
        "display": primary.as_ref().and_then(|m| display_mode(&m.device)).map(|d| json!({"device": d.device, "w": d.w, "h": d.h, "hz": d.hz})),
        "wallpapers": wp.iter().map(|(m, p)| json!({"monitor": m, "path": p})).collect::<Vec<_>>(),
        "sound": snd,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalogue_ids_unique_and_links_valid() {
        let mut ids: Vec<&str> = CATALOG.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), CATALOG.len());
        for s in CATALOG {
            assert!(s.uri.is_empty() || s.uri.starts_with("ms-settings:"), "{}", s.id);
            assert!(!s.fa.is_empty() && !s.en.is_empty());
        }
    }
    #[test]
    fn marks_and_durations() {
        assert_eq!(lang_mark(0x0429), "فا");
        assert_eq!(lang_mark(0x0409), "ENG");
        assert_eq!(lang_mark(0x0809), "ENG");
        assert_eq!(format_duration(12000), "3 h 20 m");
        assert_eq!(format_duration(300), "5 m");
    }
    #[test]
    fn proxy_flags() {
        let p = Proxy { enabled: true, server: "127.0.0.1:10808".into(), ..Default::default() };
        assert!(p.on() && p.local());
        let p = Proxy { pac: "http://x/pac".into(), ..Default::default() };
        assert!(p.on() && !p.local());
        assert!(!Proxy::default().on());
    }
    #[test]
    fn windscribe_status_parser_handles_old_and_new_cli() {
        let old_on = "Login state: Logged in\nConnect state: Connected: Best Location\n";
        let old_off = "Login state: Logged in\nConnect state: Disconnected\n";
        let new_on = "Login:       Logged in\nConnection:  Connected to Seattle - Cobain\n";
        let new_off = "Login:       Logged in\nConnection:  Disconnected\n";
        assert!(windscribe_ready(old_on) && windscribe_connected(old_on));
        assert!(windscribe_ready(old_off) && !windscribe_connected(old_off));
        assert!(windscribe_ready(new_on) && windscribe_connected(new_on));
        assert!(windscribe_ready(new_off) && !windscribe_connected(new_off));
        assert!(!windscribe_ready("") && !windscribe_connected(""));
    }
    #[test]
    fn windscribe_status_is_read_without_a_window() {
        // read only: `status` never connects
        if std::path::Path::new(WINDSCRIBE_DIR).join("windscribe-cli.exe").is_file() && !running(&["windscribe.exe"]).is_empty() {
            let t0 = std::time::Instant::now();
            let out = windscribe_cli(&["status"], 15).unwrap();
            assert!(windscribe_ready(&out), "{out}");
            assert!(t0.elapsed().as_secs() < 15);
        }
    }

    /// Every setter in DryRun: reads only. (Run on the real PC: nothing may change.)
    #[test]
    fn dry_runs_change_nothing() {
        let _c = Com::init();
        let before = (dark_mode(), proxy().enabled, crate::audio::volume().ok().map(|v| (v.level, v.muted)));
        assert!(set_dark_mode(!before.0.0, Mode::DryRun).unwrap()["dry_run"].as_bool().unwrap());
        assert!(set_proxy(!before.1, Some("127.0.0.1:1"), Mode::DryRun).unwrap()["dry_run"].as_bool().unwrap());
        let _ = crate::audio::set_volume(1, Mode::DryRun);
        let _ = crate::audio::set_mute(true, Mode::DryRun);
        let _ = set_radio("wifi", false, Mode::DryRun);
        let _ = set_radio("bluetooth", false, Mode::DryRun);
        let _ = set_brightness(1, Mode::DryRun);
        assert!(power_action("shutdown", Mode::DryRun).unwrap()["dry_run"].as_bool().unwrap());
        assert!(set_vpn("windscribe", true, Mode::DryRun).unwrap()["dry_run"].as_bool().unwrap());
        assert_eq!((dark_mode(), proxy().enabled, crate::audio::volume().ok().map(|v| (v.level, v.muted))), before);
    }

    /// Run by hand only (`cargo test -p rtbcore set_brightness_to_its_own_value -- --ignored`): sets the panel to the
    /// brightness it already has, so the screen does not change, and proves WmiSetBrightness accepts the call.
    #[test]
    #[ignore]
    fn set_brightness_to_its_own_value() {
        let Some(b) = brightness() else { return };
        set_brightness(b, Mode::Apply).unwrap();
        assert_eq!(brightness(), Some(b));
    }
}

#[cfg(test)]
mod background_tests {
    #[test]
    fn background_reads() {
        let _c = crate::util::Com::init();
        let b = super::background();
        println!("BG {b:?}");
        assert!(b.position <= 5);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// open at sign-in (the dock menu): the user's Run key, switched on and off the way Task Manager does it
// (StartupApproved), so an app's own entry is never deleted

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_OK: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// Names of the user's Run values whose command starts this program.
fn run_entries(exe: &str) -> Vec<String> {
    let exe = exe.to_lowercase();
    let mut out = vec![];
    if exe.is_empty() {
        return out;
    }
    unsafe {
        let k = wide(RUN);
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), Some(0), KEY_READ, &mut hk).is_err() {
            return out;
        }
        for i in 0..512u32 {
            let mut name = vec![0u16; 512];
            let mut nl = name.len() as u32;
            let mut data = vec![0u8; 8192];
            let mut dl = data.len() as u32;
            let mut ty = 0u32;
            let r = RegEnumValueW(hk, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut nl, None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut dl));
            if r == ERROR_MORE_DATA {
                continue;
            }
            if r != ERROR_SUCCESS {
                break;
            }
            if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 {
                continue;
            }
            let w: Vec<u16> = data[..dl as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            if from_wide(&w).to_lowercase().contains(&exe) {
                out.push(String::from_utf16_lossy(&name[..nl as usize]));
            }
        }
        let _ = RegCloseKey(hk);
    }
    out
}

/// Not switched off in Task Manager (no StartupApproved value means on; an odd first byte means off).
pub(crate) fn run_approved(name: &str) -> bool {
    let (k, n) = (wide(RUN_OK), wide(name));
    let mut b = [0u8; 12];
    let mut sz = b.len() as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr() as *mut _), Some(&mut sz)) };
    r != ERROR_SUCCESS || b[0] & 1 == 0
}

/// Does this program start when the user signs in (from the user's Run key)?
pub fn starts_at_signin(exe: &str) -> bool {
    run_entries(exe).iter().any(|n| run_approved(n))
}

/// Start this program at sign-in, or stop it. An app's own Run entry is only marked on or off (like Task Manager);
/// a new entry (named `name`) is added only to switch on a program that has none.
pub fn set_start_at_signin(exe: &str, name: &str, on: bool, mode: Mode) -> Res<Value> {
    if !exe.to_lowercase().ends_with(".exe") || !std::path::Path::new(exe).is_file() {
        return Err("not a program".into());
    }
    let mut names = run_entries(exe);
    if mode == Mode::DryRun {
        return dry(format!("{} {exe} at sign-in ({names:?})", if on { "start" } else { "do not start" }));
    }
    if names.is_empty() {
        if !on {
            return Ok(json!({"startup": false}));
        }
        let name: String = name.chars().filter(|c| !['\\', '/'].contains(c)).collect();
        let name = if name.trim().is_empty() { "App".to_string() } else { name };
        reg_set_string(RUN, &name, &format!("\"{exe}\""))?;
        names.push(name);
    }
    let mut bytes = [0u8; 12];
    bytes[0] = if on { 2 } else { 3 };
    for n in &names {
        let (k, nn) = (wide(RUN_OK), wide(n));
        let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(nn.as_ptr()), REG_BINARY.0, Some(bytes.as_ptr() as *const _), bytes.len() as u32) };
        if r != ERROR_SUCCESS {
            return Err(format!("registry write {n}: {}", r.0));
        }
    }
    Ok(json!({"startup": on, "names": names}))
}
