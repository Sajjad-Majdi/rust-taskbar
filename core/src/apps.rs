//! Installed apps from shell:AppsFolder (what Start's "All apps" lists): name, id (AUMID or a path with a known
//! folder prefix), and the exe path when there is one. Icons: `icons::shell_icon("shell:AppsFolder\<id>")`.
use crate::util::*;
use serde_json::{Value, json};
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, PCWSTR};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct App {
    pub name: String,
    /// parsing name inside AppsFolder: an AUMID ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Chrome") or a
    /// path that may start with a known-folder GUID ("{6D809377-...}\Foo\foo.exe")
    pub id: String,
    /// the id with its known-folder GUID turned into a real path (desktop apps), else empty
    pub path: String,
    /// packaged (Store / MSIX) app
    pub packaged: bool,
    /// a packaged app that runs as a desktop program (Terminal): it can run as administrator, like in Windows' Start
    pub desktop: bool,
}

/// A program pinned by its file, no app of Windows' list: "path:" and the path is its id.
pub const PATH: &str = "path:";

impl App {
    /// Such a program as an app of its own.
    pub fn of_file(id: &str) -> Option<App> {
        let path = id.strip_prefix(PATH)?;
        let name = path.trim_end_matches('\\').rsplit('\\').next().filter(|n| !n.is_empty())?;
        let name = match name.rsplit_once('.') {
            Some((n, e)) if ["exe", "lnk", "bat", "cmd", "msc", "url"].contains(&e.to_lowercase().as_str()) => n,
            _ => name,
        };
        Some(App { name: name.into(), id: id.into(), path: path.into(), packaged: false, desktop: false })
    }
    pub fn json(&self) -> Value {
        json!({"name": self.name, "id": self.id, "path": self.path, "packaged": self.packaged, "desktop": self.desktop})
    }
    /// Grouping key matching `winlist::WinInfo::group`: the AUMID, or the exe path in lower case.
    pub fn group_key(&self) -> String {
        if !self.path.is_empty() { self.path.to_lowercase() } else { self.id.clone() }
    }
    /// What starts it.
    pub fn launch_target(&self) -> String {
        self.id.strip_prefix(PATH).map(String::from).unwrap_or_else(|| format!("shell:AppsFolder\\{}", self.id))
    }
}

/// "{GUID}\rest" -> known folder path + "\rest".
pub fn resolve_known_folder(id: &str) -> Option<String> {
    let close = id.find('}')?;
    if !id.starts_with('{') {
        return None;
    }
    let g = GUID::try_from(&id[1..close]).ok()?;
    unsafe {
        let p = SHGetKnownFolderPath(&g, KF_FLAG_DEFAULT, None).ok()?;
        let base = take_pwstr(p);
        Some(format!("{base}{}", &id[close + 1..]))
    }
}

/// Is `id` an AUMID of a packaged app ("Family_publisherid!App")?
pub fn is_packaged_id(id: &str) -> bool {
    id.contains('!') && id.contains('_') && !id.contains('\\')
}

/// Every app in AppsFolder, sorted by name (case-insensitive). Call with COM initialised.
pub fn list() -> Res<Vec<App>> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).map_err(|e| e.message())?;
        let en: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems).map_err(|e| e.message())?;
        let mut out = vec![];
        loop {
            let mut items: [Option<IShellItem>; 32] = Default::default();
            let mut got = 0u32;
            let hr = en.Next(&mut items, Some(&mut got));
            for it in items.iter().take(got as usize).flatten() {
                let name = it.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_pwstr).unwrap_or_default();
                let id = it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(take_pwstr).unwrap_or_default();
                if name.is_empty() || id.is_empty() {
                    continue;
                }
                let mut path = if id.starts_with('{') {
                    resolve_known_folder(&id).unwrap_or_default()
                } else if id.len() > 2 && id.as_bytes()[1] == b':' {
                    id.clone()
                } else {
                    String::new()
                };
                // a shortcut with its own AUMID ("WinTools.RustFileExplorer"): its exe, so its windows match it
                if path.is_empty() && !is_packaged_id(&id) {
                    use windows::core::Interface;
                    if let Ok(i2) = it.cast::<IShellItem2>() {
                        if let Ok(p) = i2.GetString(&windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath) {
                            let t = take_pwstr(p);
                            if t.to_lowercase().ends_with(".exe") {
                                path = t;
                            }
                        }
                    }
                }
                let packaged = is_packaged_id(&id);
                // System.AppUserModel.HostEnvironment is 1 for a Store app (Calculator); a desktop program inside a package
                // (Terminal, Notepad) has none
                let mut desktop = false;
                if packaged {
                    use windows::core::Interface;
                    const HOST_ENV: windows::Win32::Foundation::PROPERTYKEY = windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 14 };
                    if let Ok(i2) = it.cast::<IShellItem2>() {
                        desktop = !matches!(i2.GetUInt32(&HOST_ENV), Ok(1));
                    }
                }
                out.push(App { packaged, desktop, name, id, path });
            }
            if hr.is_err() || got == 0 {
                break;
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        Ok(out)
    }
}

/// Start an app. `dry`: only say what would run.
pub fn launch(id: &str, dry: bool) -> Res<String> {
    let target = id.strip_prefix(PATH).map(String::from).unwrap_or_else(|| format!("shell:AppsFolder\\{id}"));
    if dry {
        return Ok(format!("would open {target}"));
    }
    let wt = wide(&target);
    let r = unsafe { ShellExecuteW(None, windows::core::w!("open"), PCWSTR(wt.as_ptr()), PCWSTR::null(), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(format!("opened {target}")) } else { Err(format!("could not open {target}")) }
}

/// The target path of a shell link (.lnk), e.g. a Recent-folder entry. Call with COM initialised.
pub fn lnk_target(lnk: &str) -> Option<String> {
    use windows::Win32::System::Com::*;
    unsafe {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = windows::core::Interface::cast(&sl).ok()?;
        let w = wide(lnk);
        pf.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        sl.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..n]);
        if s.is_empty() { None } else { Some(s) }
    }
}

/// Apps installed lately, newest first: (app id, seconds since it was installed). Start's "Recent" shows these
/// (Sajjad 2026-11-29: «فقط اپ های نصب شده اخیر ... نه فایل های اخیر»). When an app came: a desktop app's Start
/// menu shortcut was made (both Start menu folders), a Store app's data folder for this user was made
/// (%LOCALAPPDATA%\Packages\<family>). Read only; a few ms.
pub fn recently_installed(apps: &[App], n: usize) -> Vec<(String, u64)> {
    let mut times: Vec<(String, u64)> = vec![];
    let created = |p: &std::path::Path| p.metadata().ok().and_then(|m| m.created().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    // shortcuts by name (the AppsFolder name of a desktop app is its shortcut's name)
    let mut stack: Vec<std::path::PathBuf> = ["APPDATA", "ProgramData"].iter().filter_map(|v| std::env::var(v).ok()).map(|b| std::path::Path::new(&b).join(r"Microsoft\Windows\Start Menu\Programs")).collect();
    let mut seen = 0;
    'walk: while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 5000 {
                break 'walk;
            }
            let p = e.path();
            if p.is_dir() {
                // Windows' own folders: an update makes their shortcuts again, they are not installed apps
                let n = e.file_name().to_string_lossy().to_lowercase();
                if !["windows powershell", "windows tools", "administrative tools", "accessibility", "accessories", "system tools", "maintenance", "startup"].contains(&n.as_str()) {
                    stack.push(p);
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                if let (Some(stem), Some(t)) = (p.file_stem(), created(&p)) {
                    times.push((format!("lnk:{}", stem.to_string_lossy().to_lowercase()), t));
                }
            }
        }
    }
    if let Ok(la) = std::env::var("LOCALAPPDATA") {
        if let Ok(rd) = std::fs::read_dir(std::path::Path::new(&la).join("Packages")) {
            for e in rd.flatten() {
                if let Some(t) = created(&e.path()) {
                    times.push((format!("pkg:{}", e.file_name().to_string_lossy().to_lowercase()), t));
                }
            }
        }
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    pick_new(apps, &times, now, n)
}

/// The pure part of `recently_installed`: `times` = ("lnk:<shortcut name>" | "pkg:<package family>", made at).
/// Only the last 90 days; the apps Windows itself put there when the user's profile was made (the first day of
/// all the packages) never count; no uninstallers or help links.
pub fn pick_new(apps: &[App], times: &[(String, u64)], now: u64, n: usize) -> Vec<(String, u64)> {
    const WINDOW: u64 = 90 * 86400;
    let first_pkg = times.iter().filter(|(k, _)| k.starts_with("pkg:")).map(|(_, t)| *t).min().unwrap_or(0);
    let mut out: Vec<(String, u64)> = vec![];
    for a in apps {
        let lname = a.name.to_lowercase();
        if ["uninstall", "readme", "read me", "help", "website", "documentation", "release notes"].iter().any(|w| lname.contains(w)) {
            continue;
        }
        let t = if a.packaged {
            let fam = a.id.split('!').next().unwrap_or("").to_lowercase();
            times.iter().find(|(k, _)| k.strip_prefix("pkg:") == Some(fam.as_str())).map(|(_, t)| *t).filter(|t| *t > first_pkg + 86400)
        } else {
            times.iter().filter(|(k, _)| k.strip_prefix("lnk:") == Some(lname.as_str())).map(|(_, t)| *t).min()
        };
        let Some(t) = t else { continue };
        if t > now || now - t > WINDOW || out.iter().any(|(id, _)| *id == a.id) {
            continue;
        }
        out.push((a.id.clone(), now - t));
    }
    out.sort_by_key(|(_, age)| *age);
    out.truncate(n);
    out
}

/// The folder that holds an app's program (desktop apps), for "Open file location".
pub fn app_folder(a: &App) -> Option<String> {
    let p = if a.path.is_empty() { None } else { Some(a.path.clone()) }?;
    std::path::Path::new(&p).parent().map(|x| x.to_string_lossy().into_owned())
}

/// An app's jump list "Recent" items (what Windows shows on a taskbar button's right-click): (name, path), newest
/// first. `id`: the app's AppUserModelID (its AppsFolder id). Apps without one have none here.
pub fn recent_items(id: &str, n: u32) -> Vec<(String, String)> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::IObjectArray;
    let mut out = vec![];
    if id.is_empty() {
        return out;
    }
    unsafe {
        let Ok(adl) = CoCreateInstance::<_, IApplicationDocumentLists>(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER) else { return out };
        let w = wide(id);
        if adl.SetAppID(PCWSTR(w.as_ptr())).is_err() {
            return out;
        }
        let Ok(arr) = adl.GetList::<IObjectArray>(ADLT_RECENT, n) else { return out };
        let count = arr.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(item) = arr.GetAt::<IShellItem>(i) else { continue };
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default();
            let path = item.GetDisplayName(SIGDN_FILESYSPATH).map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default();
            if !path.is_empty() {
                out.push((name, path));
            }
        }
    }
    out
}

/// How Windows uninstalls `app` (what Start's "Uninstall" does): a Store app's package is removed for this user;
/// a desktop app runs its own uninstaller (found in the Uninstall registry keys); when none is found, the
/// Installed apps page opens. Returns what was done.
pub fn uninstall(app: &App, dry: bool) -> Res<String> {
    if app.packaged {
        let pfn = app.id.split('!').next().unwrap_or("").to_string();
        if dry {
            return Ok(format!("would remove the package {pfn}"));
        }
        use windows::Management::Deployment::*;
        let pm = PackageManager::new().map_err(|e| e.message())?;
        let pkgs = pm.FindPackagesByUserSecurityIdPackageFamilyName(&windows::core::HSTRING::new(), &windows::core::HSTRING::from(pfn.as_str())).map_err(|e| e.message())?;
        let full = pkgs.into_iter().next().and_then(|p| p.Id().ok()).and_then(|i| i.FullName().ok()).ok_or("this app's package was not found")?;
        let r = pm.RemovePackageAsync(&full).map_err(|e| e.message())?.get().map_err(|e| e.message())?;
        let err = r.ExtendedErrorCode().map(|c| c.0).unwrap_or(0);
        if err != 0 {
            return Err(format!("Windows could not remove {} ({err:#x}); some built-in apps cannot be removed", app.name));
        }
        return Ok(format!("removed {}", app.name));
    }
    let cmd = uninstall_command(app);
    if dry {
        return Ok(match &cmd {
            Some(c) => format!("would run {c}"),
            None => "would open Installed apps".into(),
        });
    }
    match cmd {
        Some(c) => {
            // "exe" args, or a bare command line (MsiExec.exe /X{...})
            let (exe, mut args) = split_command(&c);
            // an MSI entry often says /I, which opens "repair or remove": /X is the uninstall
            if exe.to_ascii_lowercase().trim_end_matches(".exe").ends_with("msiexec") && args.get(..2).is_some_and(|a| a.eq_ignore_ascii_case("/i")) {
                args.replace_range(..2, "/X");
            }
            let (we, wa) = (wide(&exe), wide(&args));
            let r = unsafe { ShellExecuteW(None, windows::core::w!("open"), PCWSTR(we.as_ptr()), PCWSTR(wa.as_ptr()), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
            if r.0 as isize > 32 { Ok(format!("started {}'s uninstaller", app.name)) } else { Err(format!("could not start {}'s uninstaller", app.name)) }
        }
        None => {
            let u = wide("ms-settings:appsfeatures");
            unsafe { ShellExecuteW(None, windows::core::w!("open"), PCWSTR(u.as_ptr()), PCWSTR::null(), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
            Ok("opened Installed apps".into())
        }
    }
}

/// The uninstaller of a desktop app: the Uninstall key whose install folder holds the exe, whose icon is the exe,
/// or (last) whose name matches.
pub fn uninstall_command(app: &App) -> Option<String> {
    use windows::Win32::System::Registry::*;
    let exe = app.path.to_lowercase();
    let dir = std::path::Path::new(&exe).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let name = app.name.to_lowercase();
    let mut by_name = None;
    let roots = [(HKEY_CURRENT_USER, KEY_READ), (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY)];
    for (root, access) in roots {
        let base = wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall");
        let mut hk = HKEY::default();
        if unsafe { RegOpenKeyExW(root, PCWSTR(base.as_ptr()), Some(0), access, &mut hk) }.is_err() {
            continue;
        }
        let mut i = 0u32;
        loop {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            if unsafe { RegEnumKeyExW(hk, i, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) }.is_err() {
                break;
            }
            i += 1;
            let sub = String::from_utf16_lossy(&buf[..len as usize]);
            let get = |v: &str| -> String {
                let (k, n) = (wide(&sub), wide(v));
                let mut b = vec![0u16; 2048];
                let mut sz = (b.len() * 2) as u32;
                let ok = unsafe { RegGetValueW(hk, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut sz)) }.is_ok();
                if ok { from_wide(&b) } else { String::new() }
            };
            let un = get("UninstallString");
            if un.is_empty() {
                continue;
            }
            let loc = get("InstallLocation").trim_matches('"').trim_end_matches('\\').to_lowercase();
            let icon = get("DisplayIcon").split(',').next().unwrap_or("").trim_matches('"').to_lowercase();
            let dn = get("DisplayName").to_lowercase();
            // a generic folder ("C:\Program Files", "D:") would match every app under it
            let generic = loc.len() <= 3 || loc.ends_with(r"\program files") || loc.ends_with(r"\program files (x86)") || loc.ends_with(r"\programs") || loc.split('\\').count() < 3;
            let loc_hit = !loc.is_empty() && (dir == loc || (!generic && dir.starts_with(&format!("{loc}\\"))));
            let path_hit = !exe.is_empty() && ((!icon.is_empty() && icon == exe) || loc_hit);
            if path_hit {
                unsafe {
                    let _ = RegCloseKey(hk);
                }
                return Some(un);
            }
            if by_name.is_none() && !dn.is_empty() && dn == name {
                by_name = Some(un);
            }
        }
        unsafe {
            let _ = RegCloseKey(hk);
        }
    }
    by_name
}

/// Open files with a Store app (its program file cannot be started directly). Call with COM initialised.
pub fn open_files_with(aumid: &str, paths: &[String]) -> Res<()> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::*;
    let em = |e: windows::core::Error| e.message();
    unsafe {
        let mut ids: Vec<*const ITEMIDLIST> = vec![];
        for p in paths {
            let w = wide(p);
            let mut id: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(windows::core::PCWSTR(w.as_ptr()), None, &mut id, 0, None).is_ok() && !id.is_null() {
                ids.push(id);
            }
        }
        let r = (|| -> Res<()> {
            if ids.is_empty() {
                return Err("no such file".into());
            }
            let items = SHCreateShellItemArrayFromIDLists(&ids).map_err(em)?;
            let mgr: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL).map_err(em)?;
            let w = wide(aumid);
            mgr.ActivateForFile(windows::core::PCWSTR(w.as_ptr()), &items, windows::core::PCWSTR::null()).map_err(em)?;
            Ok(())
        })();
        for id in ids {
            CoTaskMemFree(Some(id as *const _));
        }
        r
    }
}

/// "C:\x\un.exe" /S  ->  (C:\x\un.exe, /S);  MsiExec.exe /X{..}  ->  (MsiExec.exe, /X{..})
fn split_command(c: &str) -> (String, String) {
    let c = c.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (rest[..end].to_string(), rest[end + 1..].trim().to_string());
        }
    }
    // an unquoted path with spaces: up to ".exe"
    if let Some(p) = c.to_ascii_lowercase().find(".exe") {
        return (c[..p + 4].to_string(), c[p + 4..].trim().to_string());
    }
    match c.split_once(' ') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (c.to_string(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packaged_ids() {
        assert!(is_packaged_id("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
        assert!(!is_packaged_id("Chrome"));
        assert!(!is_packaged_id("{6D809377-6AF0-444B-8957-A3773F02200E}\\a_b\\x!.exe"));
    }
    #[test]
    fn known_folder_paths() {
        let _c = Com::init();
        // FOLDERID_System
        let p = resolve_known_folder("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\notepad.exe").unwrap();
        assert!(p.to_lowercase().ends_with("\\system32\\notepad.exe"), "{p}");
        assert!(resolve_known_folder("Chrome").is_none());
    }
    #[test]
    fn newly_installed_apps() {
        let app = |name: &str, id: &str, packaged: bool| App { name: name.into(), id: id.into(), packaged, ..Default::default() };
        let apps = vec![
            app("Telegram", "Telegram.TelegramDesktop", false),
            app("Uninstall Telegram", "u", false),
            app("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", true),
            app("Claude", "Claude_pzs8sxrjxfjjc!Claude", true),
            app("Old Tool", "old", false),
            app("Never", "never", false),
        ];
        let day = 86400;
        let now = 1_000 * day;
        let times = vec![
            ("lnk:telegram".to_string(), now - 2 * day),
            ("lnk:uninstall telegram".to_string(), now - 2 * day),
            // made with the profile, like every built-in package: not new
            ("pkg:microsoft.windowscalculator_8wekyb3d8bbwe".to_string(), now - 10 * day),
            ("pkg:microsoft.windowsstore_8wekyb3d8bbwe".to_string(), now - 10 * day),
            ("pkg:claude_pzs8sxrjxfjjc".to_string(), now - 3600),
            ("lnk:old tool".to_string(), now - 200 * day),
        ];
        let v = pick_new(&apps, &times, now, 4);
        assert_eq!(v, vec![("Claude_pzs8sxrjxfjjc!Claude".to_string(), 3600), ("Telegram.TelegramDesktop".to_string(), 2 * day)]);
        assert_eq!(pick_new(&apps, &times, now, 1).len(), 1);
        // reads this PC (read only)
        let _ = recently_installed(&apps, 4);
    }
}

#[cfg(test)]
mod recent_tests {
    #[test]
    fn jump_list_recent_reads() {
        let _c = crate::util::Com::init();
        // read only: whatever this PC has (may be empty)
        for id in ["Chrome", "Microsoft.Windows.Explorer", "Microsoft.VisualStudioCode", "Telegram.TelegramDesktop"] {
            let v = super::recent_items(id, 5);
            println!("{id}: {v:?}");
        }
    }
}
