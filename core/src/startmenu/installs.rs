//! What Windows knows about installed programs, without asking Explorer: the uninstall data, the Store packages'
//! folders, the Start menu's shortcuts and when each came. Read only.
use super::reg::{HKCU, HKLM, Key};
use crate::apps::App;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::System::Registry::{KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};

pub const DAY: u64 = 86400;

pub fn now() -> u64 {
    secs(std::time::SystemTime::now())
}
pub fn secs(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// One program in the uninstall data. All text in lower case.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub name: String,
    pub publisher: String,
    pub folder: String,
    pub icon: String,
    /// Unix seconds: the key's time, or the install date when that is a day or more older
    pub came: u64,
}

pub fn programs() -> Vec<Program> {
    let base = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut out = vec![];
    for (root, access) in [(HKCU, KEY_READ), (HKLM, KEY_READ | KEY_WOW64_64KEY), (HKLM, KEY_READ | KEY_WOW64_32KEY)] {
        let Some(k) = Key::open_as(root, base, access) else { continue };
        for id in k.keys() {
            let Some(p) = k.sub(&id) else { continue };
            let name = p.text("", "DisplayName").trim().to_lowercase();
            if name.is_empty() {
                continue;
            }
            let written = p.written();
            let date = day_of(&p.text("", "InstallDate"));
            out.push(Program {
                name,
                publisher: p.text("", "Publisher").trim().to_lowercase(),
                folder: p.text("", "InstallLocation").trim().trim_matches('"').trim_end_matches('\\').to_lowercase(),
                icon: p.text("", "DisplayIcon").split(',').next().unwrap_or("").trim_matches('"').to_lowercase(),
                came: if date > 0 && date + DAY < written { date } else { written },
            });
        }
    }
    out
}

/// "20261219" -> its first second (UTC), 0 when it is no date.
fn day_of(s: &str) -> u64 {
    let s = s.trim();
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return 0;
    }
    let (y, m, d): (i64, i64, i64) = (s[..4].parse().unwrap_or(0), s[4..6].parse().unwrap_or(0), s[6..].parse().unwrap_or(0));
    if y < 1990 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return 0;
    }
    // days since 1970 of a civil date
    let y = if m <= 2 { y - 1 } else { y };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    days.max(0) as u64 * DAY
}

/// The uninstall data of an app: its program lies in the install folder, is the icon, or the names are the same.
pub fn program_of<'a>(app: &App, all: &'a [Program]) -> Option<&'a Program> {
    if app.packaged {
        return None;
    }
    let exe = app.path.to_lowercase();
    let own = !exe.is_empty() && !is_host(&exe);
    // a folder every program shares ("C:\Program Files") says nothing
    let real = |f: &str| f.split('\\').count() >= 3 && ![r"\program files", r"\program files (x86)", r"\programs", r"\windows", r"\system32"].iter().any(|e| f.ends_with(e));
    all.iter()
        .find(|p| own && !p.icon.is_empty() && p.icon == exe)
        .or_else(|| all.iter().filter(|p| own && real(&p.folder) && exe.strip_prefix(p.folder.as_str()).is_some_and(|r| r.starts_with('\\'))).max_by_key(|p| p.folder.len()))
        .or_else(|| {
            let n = app.name.to_lowercase();
            all.iter().find(|p| p.name == n)
        })
}

/// Programs that shortcuts of other apps start: what is known about them says nothing about the app.
pub fn is_host(exe: &str) -> bool {
    const HOSTS: [&str; 24] = [
        "cmd.exe", "powershell.exe", "pwsh.exe", "wsl.exe", "mmc.exe", "explorer.exe", "rundll32.exe", "msiexec.exe", "python.exe", "pythonw.exe", "java.exe", "javaw.exe", "wscript.exe", "cscript.exe", "mshta.exe",
        "chrome_proxy.exe", "msedge_proxy.exe", "conhost.exe", "control.exe", "node.exe", "appvlp.exe", "hh.exe", "update.exe", "launcher.exe",
    ];
    let f = exe.rsplit('\\').next().unwrap_or("");
    HOSTS.iter().any(|h| f.eq_ignore_ascii_case(h))
}

/// A shortcut of the Start menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Shortcut {
    /// its name in lower case: the name of a desktop app in All apps
    pub name: String,
    /// the folders it lies in, outermost first, in lower case
    pub folders: Vec<String>,
    pub made: u64,
}

pub fn start_folders() -> Vec<PathBuf> {
    ["APPDATA", "ProgramData"].iter().filter_map(|v| std::env::var(v).ok()).map(|b| Path::new(&b).join(r"Microsoft\Windows\Start Menu\Programs")).collect()
}

pub fn shortcuts() -> Vec<Shortcut> {
    let mut out = vec![];
    let mut todo: Vec<(PathBuf, Vec<String>)> = start_folders().into_iter().map(|p| (p, vec![])).collect();
    let mut left = 5000;
    while let Some((dir, folders)) = todo.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            left -= 1;
            if left == 0 {
                return out;
            }
            let Ok(kind) = e.file_type() else { continue };
            let p = e.path();
            if kind.is_dir() {
                if folders.len() < 6 {
                    let mut f = folders.clone();
                    f.push(e.file_name().to_string_lossy().to_lowercase());
                    todo.push((p, f));
                }
            } else if p.extension().is_some_and(|x| ["lnk", "url", "appref-ms"].iter().any(|k| x.eq_ignore_ascii_case(k))) {
                let made = e.metadata().ok().and_then(|m| m.created().ok()).map(secs).unwrap_or(0);
                out.push(Shortcut { name: p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default(), folders: folders.clone(), made });
            }
        }
    }
    out
}

/// The family of a packaged app's id, in lower case.
pub fn family(id: &str) -> String {
    id.split('!').next().unwrap_or("").to_lowercase()
}

/// Where each Store package lies: family (lower case) -> folder.
pub fn packages() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(k) = Key::open(HKCU, r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages") else { return out };
    for full in k.keys() {
        // Name_Version_Arch_Resource_Publisher
        let parts: Vec<&str> = full.split('_').collect();
        if parts.len() != 5 || !parts[3].is_empty() && !parts[3].eq_ignore_ascii_case("neutral") {
            continue;
        }
        let root = k.text(&full, "PackageRootFolder");
        if !root.is_empty() {
            out.insert(format!("{}_{}", parts[0], parts[4]).to_lowercase(), root);
        }
    }
    out
}

/// When each Store package came for this user: its data folder is made at the install and stays through updates.
pub fn package_times() -> HashMap<String, u64> {
    let Ok(base) = std::env::var("LOCALAPPDATA") else { return HashMap::new() };
    std::fs::read_dir(Path::new(&base).join("Packages")).into_iter().flatten().flatten().filter_map(|e| Some((e.file_name().to_string_lossy().to_lowercase(), secs(e.metadata().ok()?.created().ok()?)))).collect()
}

/// Everything about when apps came, read once per look at the app list.
#[derive(Clone, Debug, Default)]
pub struct Times {
    pub programs: Vec<Program>,
    pub shortcuts: Vec<Shortcut>,
    pub packages: HashMap<String, u64>,
}

impl Times {
    pub fn read() -> Times {
        Times { programs: programs(), shortcuts: shortcuts(), packages: package_times() }
    }

    /// When the app was installed, as far as it is known. An update renews some of the signs (the uninstall key, a
    /// shortcut) and never all, so the oldest one counts.
    pub fn came(&self, app: &App) -> Option<u64> {
        if app.packaged {
            // what came with the user's profile is part of Windows
            let first = self.packages.values().min().copied().unwrap_or(0);
            return self.packages.get(&family(&app.id)).copied().filter(|t| *t > first + DAY);
        }
        if crate::catalog::is_doc(app) || in_windows(&app.path) {
            return None;
        }
        let name = app.name.to_lowercase();
        let lnk = self.shortcuts.iter().filter(|s| s.name == name && s.made > 0).map(|s| s.made).min();
        let prog = program_of(app, &self.programs).map(|p| p.came).filter(|t| *t > 0);
        lnk.into_iter().chain(prog).min()
    }
}

pub fn in_windows(path: &str) -> bool {
    static WIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let w = WIN.get_or_init(|| format!("{}\\", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase()));
    path.to_lowercase().starts_with(w.as_str())
}

/// Is a file or folder on another computer (or on a drive that is not there)? Nothing is asked over the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    Here,
    Far,
    Gone,
}

pub fn drive_of(path: &str) -> Drive {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    if path.starts_with(r"\\") {
        return Drive::Far;
    }
    if path.as_bytes().get(1) != Some(&b':') {
        return Drive::Gone;
    }
    let w = crate::util::wide(&format!("{}\\", &path[..2]));
    match unsafe { GetDriveTypeW(windows::core::PCWSTR(w.as_ptr())) } {
        4 => Drive::Far,
        0 | 1 => Drive::Gone,
        _ => Drive::Here,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_hosts() {
        assert_eq!(day_of("19700101"), 0);
        assert_eq!(day_of("20261225"), 1_798_156_800);
        assert_eq!(day_of("20240229") + DAY, day_of("20240301"));
        assert_eq!(day_of("12/25/2026"), 0);
        assert!(is_host(r"C:\Windows\System32\CMD.exe") && !is_host(r"C:\x\cmder.exe"));
        assert_eq!(drive_of(r"\\nas\films\a.mp4"), Drive::Far);
        assert_eq!(drive_of("shell:x"), Drive::Gone);
    }

    #[test]
    fn an_update_does_not_make_an_app_new() {
        let app = App { name: "Tuner".into(), id: "tuner".into(), path: r"C:\Program Files\Tuner\tuner.exe".into(), ..Default::default() };
        let prog = |came| Program { name: "tuner 2.1".into(), folder: r"c:\program files\tuner".into(), came, ..Default::default() };
        let lnk = |made| Shortcut { name: "tuner".into(), folders: vec![], made };
        // the key was written again by the update, the shortcut is old
        let t = Times { programs: vec![prog(900 * DAY)], shortcuts: vec![lnk(100 * DAY)], ..Default::default() };
        assert_eq!(t.came(&app), Some(100 * DAY));
        // a program folder every app shares is no sign
        let mut p = prog(5);
        p.folder = r"c:\program files".into();
        assert_eq!(program_of(&app, &[p]), None);
        // Windows' own Store apps came with the profile
        let t = Times { packages: [("a_1".to_string(), 10 * DAY), ("b_1".to_string(), 10 * DAY + 60), ("c_1".to_string(), 40 * DAY)].into(), ..Default::default() };
        let pkg = |id: &str| App { name: id.into(), id: format!("{id}!App"), packaged: true, ..Default::default() };
        assert_eq!((t.came(&pkg("B_1")), t.came(&pkg("C_1"))), (None, Some(40 * DAY)));
    }
}
