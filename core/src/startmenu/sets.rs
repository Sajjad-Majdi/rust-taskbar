//! The settings of the menu. Search finds them all; some stand on the settings page. Real states; a change is made only
//! with `Mode::Apply`.
use super::{Ctl, Set};
use crate::settings::{self, Mode};
use crate::util::Res;
use std::collections::HashMap;

/// What stands on the settings page. The tiles: switched every day.
pub const TILES: [&str; 4] = ["dark", "night", "bt", "dnd"];
/// The sliders (the menu adds its own icon size).
pub const SLIDERS: [&str; 2] = ["bright", "mspeed"];
/// The cells that open Windows' own page: first what he sees, hears and types with, then the PC itself.
pub const CELLS: [&str; 8] = ["display", "wall", "sound", "keyb", "disk", "start", "defs", "upd"];
/// The taskbar's own settings: the menu opens them, not Windows.
pub const BAR: &str = "bar";

struct Def {
    id: &'static str,
    name: &'static str,
    words: &'static str,
    kind: Kind,
    /// its page of Windows Settings: opened when there is no switch, or when it does not work here
    page: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Switch,
    Slider,
    Page,
    Power,
}
use Kind::*;

const fn d(id: &'static str, name: &'static str, words: &'static str, kind: Kind, page: &'static str) -> Def {
    Def { id, name, words, kind, page }
}

const DEFS: &[Def] = &[
    d("dark", "Dark theme", "light appearance mode color colour حالت تاریک تیره روشن تم پوسته رنگ", Switch, "ms-settings:colors"),
    d("night", "Night light", "blue light warm eyes نور شب آبی گرم چشم", Switch, "ms-settings:nightlight"),
    d("bright", "Brightness", "screen light dim روشنایی نور صفحه نمایش", Slider, "ms-settings:display"),
    d("bt", "Bluetooth", "headphones devices pair بلوتوث هدفون دستگاه", Switch, "ms-settings:bluetooth"),
    d("dnd", "Do not disturb", "notifications focus quiet silent مزاحم نشوید اعلان تمرکز سکوت بی‌صدا", Switch, "ms-settings:notifications"),
    d("mspeed", "Mouse speed", "pointer cursor touchpad سرعت ماوس موس نشانگر اشاره‌گر", Slider, "ms-settings:mousetouchpad"),
    d("hidden", "Show hidden files", "explorer folder options فایل مخفی پنهان پوشه", Switch, "ms-settings:developers"),
    d("display", "Display", "screen resolution scale monitor refresh نمایشگر صفحه مانیتور وضوح رزولوشن", Page, "ms-settings:display"),
    d("wall", "Wallpaper", "background desktop picture والپیپر تصویر زمینه پس‌زمینه دسکتاپ", Page, "ms-settings:personalization-background"),
    d("keyb", "Keyboard and language", "persian farsi layout input کیبورد صفحه‌کلید زبان فارسی", Page, "ms-settings:regionlanguage"),
    d("defs", "Default apps", "browser open with برنامه پیش‌فرض مرورگر", Page, "ms-settings:defaultapps"),
    d("disk", "Storage", "space disk clean فضای ذخیره‌سازی دیسک حافظه پاکسازی", Page, "ms-settings:storagesense"),
    d("upd", "Windows Update", "restart version آپدیت به‌روزرسانی بروزرسانی ویندوز", Page, "ms-settings:windowsupdate"),
    d(BAR, "Taskbar settings", "start bar islands icons نوار وظیفه تسک‌بار تنظیمات نوار", Page, ""),
    d("all", "All settings", "control system همه تنظیمات سیستم", Page, "ms-settings:"),
    d("clock", "Date and time", "timezone calendar تاریخ ساعت زمان منطقه تقویم", Page, "ms-settings:dateandtime"),
    d("user", "Your account", "sign in password picture حساب کاربری رمز عکس اکانت", Page, "ms-settings:yourinfo"),
    d("print", "Printers", "scanner چاپگر پرینتر اسکنر چاپ", Page, "ms-settings:printers"),
    d("mic", "Microphone", "sound input record میکروفون ورودی صدا ضبط", Page, "ms-settings:sound-defaultinputproperties"),
    d("fonts", "Fonts", "typeface فونت قلم", Page, "ms-settings:fonts"),
    d("vpn", "Network and VPN", "internet proxy wifi شبکه اینترنت پروکسی وای‌فای فیلترشکن", Page, "ms-settings:network-status"),
    d("sound", "Sound output", "speaker headphones volume صدا خروجی بلندگو هدفون", Page, "ms-settings:sound"),
    d("battery", "Power and battery", "sleep energy screen off باتری نیرو انرژی خواب خاموشی", Page, "ms-settings:powersleep"),
    d("start", "Startup apps", "login boot استارتاپ راه‌اندازی اجرای خودکار", Page, "ms-settings:startupapps"),
    d("p-lock", "Lock", "screen قفل", Power, ""),
    d("p-sleep", "Sleep", "suspend خواب", Power, ""),
    d("p-restart", "Restart", "reboot راه‌اندازی مجدد ریستارت", Power, ""),
    d("p-off", "Shut down", "turn off power shutdown خاموش کردن", Power, ""),
    d("p-out", "Sign out", "log off logout خروج از حساب", Power, ""),
];

/// What Windows says now. Missing: not known, or not possible on this PC.
pub type States = HashMap<&'static str, Ctl>;

/// The switches and sliders in the order of the page.
pub fn live() -> impl Iterator<Item = &'static str> {
    DEFS.iter().filter(|d| matches!(d.kind, Switch | Slider)).map(|d| d.id)
}

/// The list as the menu shows it. A switch whose state is not known is a row that opens its page.
pub fn list(states: &States) -> Vec<Set> {
    DEFS.iter()
        .map(|d| Set {
            id: d.id,
            name: d.name,
            words: d.words,
            ctl: match d.kind {
                Power => Ctl::Power,
                Page => Ctl::Page,
                _ => states.get(d.id).copied().unwrap_or(Ctl::Page),
            },
        })
        .collect()
}

pub fn page(id: &str) -> Option<&'static str> {
    DEFS.iter().find(|d| d.id == id).map(|d| d.page).filter(|p| !p.is_empty())
}

/// Is this page of Windows Settings one of the menu's own rows?
pub fn has_page(uri: &str) -> bool {
    DEFS.iter().any(|d| d.page == uri)
}

pub fn from_id(id: &str) -> Option<&'static str> {
    DEFS.iter().find(|d| d.id == id).map(|d| d.id)
}

/// The states that cost nothing to ask: the registry and one system call.
pub fn quick_states() -> States {
    [read("dark"), read("night"), read("dnd"), read("mspeed"), read("hidden")].into_iter().flatten().collect()
}

/// One state. Bluetooth and brightness may take long (a radio driver, a monitor's cable): not on the menu's queue.
pub fn read(id: &str) -> Option<(&'static str, Ctl)> {
    let id = from_id(id)?;
    let c = match id {
        "dark" => {
            let (apps, system) = settings::dark_mode();
            Ctl::Switch(apps && system)
        }
        "night" => Ctl::Switch(crate::quick::night_light()?),
        "dnd" => Ctl::Switch(crate::dnd_focus::is_on()?),
        "hidden" => Ctl::Switch(crate::setcat::toggle_state("hiddenfiles")?),
        "mspeed" => Ctl::Slider((mouse_speed()? as f32 - 1.0) / 19.0),
        "bt" => Ctl::Switch(settings::radios().ok()?.into_iter().find(|r| r.0 == "Bluetooth")?.1),
        "bright" => Ctl::Slider(settings::brightness()?.min(100) as f32 / 100.0),
        _ => return None,
    };
    Some((id, c))
}

pub fn switch(id: &str, on: bool, mode: Mode) -> Res<()> {
    match id {
        "dark" => settings::set_dark_mode(on, mode),
        "night" => crate::quick::set_night_light(on, mode),
        "dnd" => crate::dnd_focus::set(on, mode),
        "hidden" => crate::setcat::set_toggle("hiddenfiles", on, mode),
        "bt" => settings::set_radio("bluetooth", on, mode),
        _ => Err(format!("{id} is not a switch")),
    }
    .map(|_| ())
}

pub fn slide(id: &str, v: f32, mode: Mode) -> Res<()> {
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { return Err("not a number".into()) };
    match id {
        "bright" => {
            // the built-in panel and the monitors on a cable are two ways; one of them is enough
            let level = (v * 100.0).round() as u32;
            let first = settings::set_brightness(level, mode);
            // without a built-in panel the first way already went to the monitors
            if first.as_ref().is_ok_and(|r| !r["ddc_monitors"].is_null()) {
                return Ok(());
            }
            let second = crate::ddc::set_brightness(level, mode);
            first.or(second).map(|_| ())
        }
        "mspeed" => set_mouse_speed((v * 19.0).round() as u32 + 1, mode),
        _ => Err(format!("{id} is not a slider")),
    }
}

/// Windows' pointer speed, 1..=20 (10 is the usual one).
fn mouse_speed() -> Option<u32> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut v = 0u32;
    unsafe { SystemParametersInfoW(SPI_GETMOUSESPEED, 0, Some(&mut v as *mut _ as *mut _), Default::default()) }.ok()?;
    (1..=20).contains(&v).then_some(v)
}

fn set_mouse_speed(v: u32, mode: Mode) -> Res<()> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    if mode == Mode::DryRun {
        return Ok(());
    }
    // the value itself stands in the pointer
    unsafe { SystemParametersInfoW(SPI_SETMOUSESPEED, 0, Some(v.clamp(1, 20) as usize as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) }.map_err(|e| e.message())
}

/// The name `settings::power_action` has for a power row.
pub fn power_name(id: &str) -> Option<&'static str> {
    Some(match id.strip_prefix("p-").unwrap_or(id) {
        "lock" => "lock",
        "sleep" => "sleep",
        "restart" => "restart",
        "off" | "shutdown" => "shutdown",
        "out" | "signout" => "signout",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_list_as_the_design_page() {
        let p: serde_json::Value = serde_json::from_str(include_str!("page-fixture.json")).unwrap();
        let states: States = live().map(|id| (id, if ["bright", "mspeed"].contains(&id) { Ctl::Slider(0.5) } else { Ctl::Switch(true) })).collect();
        let mine = list(&states);
        let theirs = p["sets"].as_array().unwrap();
        assert_eq!(mine.len(), theirs.len());
        for (m, t) in mine.iter().zip(theirs) {
            let c = match m.ctl {
                Ctl::Switch(_) => "sw",
                Ctl::Slider(_) => "sl",
                Ctl::Page => "go",
                Ctl::Power => "act",
            };
            assert_eq!((m.id, m.name, c), (t[0].as_str().unwrap(), t[1].as_str().unwrap(), t[2].as_str().unwrap()));
            assert!(m.words.starts_with(t[3].as_str().unwrap()), "{}: the page's words first", m.id);
            assert!(m.words.chars().any(|c| c > '\u{0600}'), "{}: Persian words too", m.id);
            assert_eq!(page(m.id).is_none(), m.ctl == Ctl::Power || m.id == BAR);
        }
        // what stands on the page is there, each of its kind
        let is = |id: &str, f: fn(&Ctl) -> bool| mine.iter().any(|s| s.id == id && f(&s.ctl));
        assert!(TILES.iter().all(|i| is(i, |c| matches!(c, Ctl::Switch(_)))) && SLIDERS.iter().all(|i| is(i, |c| matches!(c, Ctl::Slider(_)))));
        assert!(CELLS.iter().chain(&[BAR, "all"]).all(|i| is(i, |c| *c == Ctl::Page)));
        // not known here: a row that opens its page
        assert!(list(&States::new()).iter().all(|s| matches!(s.ctl, Ctl::Page | Ctl::Power)));
    }

    #[test]
    fn dry_changes_nothing() {
        let before = quick_states();
        for id in live() {
            // some have no hardware here; none may change anything
            let _ = switch(id, true, Mode::DryRun);
            let _ = slide(id, 0.2, Mode::DryRun);
        }
        assert_eq!(quick_states(), before);
        assert!(switch("disk", true, Mode::DryRun).is_err() && slide("bright", f32::NAN, Mode::DryRun).is_err());
        let names: Vec<_> = ["p-lock", "p-sleep", "p-restart", "p-off", "p-out", "x"].map(power_name).into();
        assert_eq!(names, [Some("lock"), Some("sleep"), Some("restart"), Some("shutdown"), Some("signout"), None]);
    }
}
