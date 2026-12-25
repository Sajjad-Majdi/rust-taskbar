//! What the menu's settings page says about the PC under each name: the screen, the disk, the picture on the desktop.
//! Only what is true now and can be read without asking the internet; nothing here changes anything.
use super::reg::{HKCU, HKLM, Key};
use super::Fact;
use crate::settings;
use crate::util::{from_wide, wide};
use std::sync::Arc;
use windows::core::PCWSTR;

/// What is read together, each on a thread of its own: a radio or a sound driver that hangs holds nothing else up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Pc,
    Wall,
    Sound,
    Bt,
}
pub const PARTS: [Part; 4] = [Part::Pc, Part::Wall, Part::Sound, Part::Bt];

pub type Facts = Vec<(&'static str, Option<Fact>)>;

/// The tiny picture of the wallpaper is so large; it is drawn smaller.
const THUMB: u32 = 96;

fn line(s: impl Into<String>) -> Option<Fact> {
    let s = s.into();
    (!s.trim().is_empty()).then(|| Fact { line: s, ..Default::default() })
}

pub fn read(p: Part) -> Facts {
    match p {
        Part::Pc => vec![("display", display()), ("keyb", languages()), ("disk", disk()), ("start", startup()), ("defs", browser()), ("upd", update())],
        Part::Wall => vec![("wall", wallpaper())],
        Part::Sound => vec![("sound", sound())],
        Part::Bt => vec![("bt", bluetooth())],
    }
}

fn display() -> Option<Fact> {
    let all = crate::monitors::list();
    let m = all.iter().find(|m| m.primary).or(all.first())?;
    let d = settings::display_mode(&m.device)?;
    let size = format!("{} × {}", d.w, d.h);
    line(if all.len() > 1 { format!("{} screens, {size}", all.len()) } else { format!("{size}, {:.0} %", m.scale() * 100.0) })
}

fn languages() -> Option<Fact> {
    let mut v: Vec<String> = vec![];
    for (_, _, name) in settings::keyboard_layouts() {
        let n = plain(&name).to_string();
        if !v.contains(&n) {
            v.push(n);
        }
    }
    line(v.join(", "))
}

/// Without what stands in brackets at the end: "Persian (Iran)", "Speakers (Realtek(R) Audio)".
fn plain(s: &str) -> &str {
    let s = s.trim();
    match s.find(" (") {
        Some(i) if i > 0 && s.ends_with(')') => &s[..i],
        _ => s,
    }
}

/// Bytes as Windows' own pages say them.
fn size(b: u64) -> String {
    let gb = b as f64 / (1u64 << 30) as f64;
    if gb >= 1000.0 { format!("{:.1} TB", gb / 1024.0) } else if gb >= 10.0 { format!("{gb:.0} GB") } else { format!("{gb:.1} GB") }
}

fn disk() -> Option<Fact> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let d = wide(&format!(r"{}\", std::env::var("SystemDrive").unwrap_or("C:".into())));
    let (mut free, mut all) = (0u64, 0u64);
    unsafe { GetDiskFreeSpaceExW(PCWSTR(d.as_ptr()), Some(&mut free), Some(&mut all), None) }.ok()?;
    if all == 0 {
        return None;
    }
    let mut f = line(format!("{} free of {}", size(free), size(all)))?;
    f.part = Some((1.0 - free as f64 / all as f64) as f32);
    Some(f)
}

/// The app that opens web pages, by the name Windows has for it.
fn browser() -> Option<Fact> {
    use windows::Win32::UI::Shell::*;
    let what = wide("https");
    let mut b = [0u16; 260];
    let mut n = b.len() as u32;
    unsafe { AssocQueryStringW(ASSOCF_IS_PROTOCOL, ASSOCSTR_FRIENDLYAPPNAME, PCWSTR(what.as_ptr()), None, Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n) }.ok().ok()?;
    let name = from_wide(&b);
    let name = name.trim_start_matches("Google ").trim_start_matches("Microsoft ").trim();
    if name.is_empty() { None } else { line(format!("{name} opens web pages")) }
}

/// How many programs start when he signs in: the Run keys, the two Startup folders and the tasks of Store apps, without
/// those that are switched off.
fn startup() -> Option<Fact> {
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const OK: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
    let on = |root, list: &str, name: &str| Key::open(root, &format!(r"{OK}\{list}")).map(|k| k.bytes(name)).is_none_or(|b| b.first().is_none_or(|x| x & 1 == 0));
    let mut n = 0;
    for (root, key, list) in [(HKCU, RUN, "Run"), (HKLM, RUN, "Run"), (HKLM, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "Run32")] {
        if let Some(k) = Key::open(root, key) {
            n += k.names().iter().filter(|x| !x.is_empty() && !k.text("", x).is_empty() && on(root, list, x)).count();
        }
    }
    for (root, var) in [(HKCU, "APPDATA"), (HKLM, "ProgramData")] {
        let Ok(d) = std::env::var(var) else { continue };
        let Ok(dir) = std::fs::read_dir(format!(r"{d}\Microsoft\Windows\Start Menu\Programs\Startup")) else { continue };
        n += dir.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|f| !f.eq_ignore_ascii_case("desktop.ini") && on(root, "StartupFolder", f)).count();
    }
    const APPS: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
    if let Some(all) = Key::open(HKCU, APPS) {
        for app in all.keys() {
            let Some(k) = all.sub(&app) else { continue };
            // 2: on, 4: on by a rule of the PC's owner
            n += k.keys().iter().filter(|t| matches!(settings::reg_dword(HKCU, &format!(r"{APPS}\{app}\{t}"), "State"), Some(2 | 4))).count();
        }
    }
    line(match n {
        0 => "None start with Windows".to_string(),
        1 => "1 starts with Windows".to_string(),
        n => format!("{n} start with Windows"),
    })
}

/// A restart that waits, a pause, else the version: whether there are updates only the internet knows.
fn update() -> Option<Fact> {
    if Key::open(HKLM, r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired").is_some() {
        return line("Restart needed");
    }
    let until = Key::open(HKLM, r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings").map(|k| k.text("", "PauseUpdatesExpiryTime")).unwrap_or_default();
    let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTime() };
    if let Some(s) = paused(&until, &format!("{:04}-{:02}-{:02}T{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)) {
        return line(s);
    }
    let k = Key::open(HKLM, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")?;
    let (v, build) = (k.text("", "DisplayVersion"), k.text("", "CurrentBuild").parse::<u32>().ok()?);
    line(format!("Windows {}{}{v}", if build >= 22000 { 11 } else { 10 }, if v.is_empty() { "" } else { ", version " }))
}

fn paused(until: &str, now: &str) -> Option<String> {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    if until <= now {
        return None;
    }
    let mut d = until.get(..10)?.split('-').skip(1).map(|x| x.parse::<usize>().ok());
    let (m, day) = (d.next()??, d.next()??);
    Some(format!("Paused until {day} {}", MONTHS.get(m.checked_sub(1)?)?))
}

fn wallpaper() -> Option<Fact> {
    let b = settings::background();
    let kind = settings::reg_dword(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers", "BackgroundType");
    let words = match kind {
        _ if b.slideshow => "Slideshow",
        Some(1) => "One colour",
        Some(3) => "Windows spotlight",
        _ if b.current.is_empty() => "One colour",
        _ => "Picture",
    };
    let mut f = line(words)?;
    if words != "One colour" {
        f.pic = crate::icons::picture_thumb(&b.current, THUMB, THUMB).map(|i| Arc::new((i.w, i.h, i.px)));
    }
    Some(f)
}

fn sound() -> Option<Fact> {
    let v = crate::audio::outputs().ok()?;
    line(match v.iter().find(|d| d.default) {
        Some(d) => plain(&d.name),
        None => "No speaker or headphones",
    })
}

/// The device that is connected (None: none is).
fn bluetooth() -> Option<Fact> {
    let mut v: Vec<String> = crate::bt::devices(false).ok()?.into_iter().filter(|d| d.connected && !d.name.is_empty()).map(|d| d.name).collect();
    v.dedup();
    match v.len() {
        0 => None,
        1 => line(v.remove(0)),
        n => line(format!("{n} devices")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_under_a_name() {
        assert_eq!(plain("Speakers (Realtek(R) Audio)"), "Speakers");
        assert_eq!(plain("Persian (Iran)"), "Persian");
        assert_eq!(plain("WH-1000XM4"), "WH-1000XM4");
        assert_eq!((size(451 << 30), size(1907 << 30), size(3 << 30)), ("451 GB".into(), "1.9 TB".into(), "3.0 GB".into()));
        assert_eq!(paused("2027-01-12T09:00:00Z", "2026-12-25T19:30").as_deref(), Some("Paused until 12 January"));
        assert_eq!(paused("2026-01-12T09:00:00Z", "2026-12-25T19:30"), None);
        assert_eq!(paused("", "2026-12-25T19:30"), None);
    }

    #[test]
    fn this_pc_answers() {
        let _c = crate::util::Com::init();
        for p in PARTS {
            let t = std::time::Instant::now();
            let f = read(p);
            println!("{p:?} {} ms", t.elapsed().as_millis());
            for (id, f) in f {
                println!("  {id}: {:?}", f.map(|f| (f.line, f.part, f.pic.map(|p| (p.0, p.1)))));
            }
        }
    }
}
