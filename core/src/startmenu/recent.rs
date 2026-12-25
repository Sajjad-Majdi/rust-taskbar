//! Recent: opened files and folders, opened apps and new apps in one list by time. Read only.
use super::installs::{self, DAY, Drive, drive_of};
use super::reg::{HKCU, Key, unix};
use super::store::Seen;
use super::{Item, Recent, RecentKind};
use crate::util::wide;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How many the list holds.
pub const MOST: usize = 60;
/// "Recently added" ends by itself after this.
pub const NEW: u64 = 7 * DAY;

#[derive(Clone, Debug, PartialEq)]
pub struct OpenedFile {
    pub path: String,
    pub folder: bool,
    pub when: u64,
}

pub fn folder() -> Option<PathBuf> {
    std::env::var("APPDATA").ok().map(|a| Path::new(&a).join(r"Microsoft\Windows\Recent"))
}

/// What was read from the shortcuts before: only new or changed ones are opened again.
#[derive(Default)]
pub struct Files {
    links: HashMap<PathBuf, (SystemTime, Option<(String, bool)>)>,
    lists: HashMap<PathBuf, (SystemTime, Vec<(String, u64)>)>,
}

impl Files {
    /// Windows' Recent folder and the lists the shell keeps for its and the apps' recent files. Nothing on another
    /// computer is touched. COM is needed.
    pub fn read(&mut self) -> Vec<OpenedFile> {
        let Some(dir) = folder() else { return vec![] };
        // path in lower case -> (path, folder if known, when)
        let mut all: HashMap<String, (String, Option<bool>, u64)> = HashMap::new();
        let mut add = |path: &str, folder: Option<bool>, when: u64| {
            let p = path.trim_end_matches('\\');
            let e = all.entry(p.to_lowercase()).or_insert((p.to_string(), folder, 0));
            e.1 = e.1.or(folder);
            e.2 = e.2.max(when);
        };
        let link = Link::new();
        let mut seen = std::collections::HashSet::new();
        for (p, t) in listing(&dir, "lnk") {
            seen.insert(p.clone());
            let known = self.links.get(&p).filter(|x| x.0 == t).map(|x| x.1.clone());
            let target = known.unwrap_or_else(|| link.as_ref().and_then(|l| l.target(&p)));
            if let Some((path, folder)) = &target {
                add(path, Some(*folder), installs::secs(t));
            }
            self.links.insert(p, (t, target));
        }
        self.links.retain(|p, _| seen.contains(p));
        seen.clear();
        for (p, t) in listing(&dir.join("AutomaticDestinations"), "automaticDestinations-ms") {
            seen.insert(p.clone());
            if self.lists.get(&p).is_none_or(|x| x.0 != t) {
                self.lists.insert(p.clone(), (t, crate::jumplist::opened_files(&p)));
            }
            for (path, when) in &self.lists[&p].1 {
                add(path, None, *when);
            }
        }
        self.lists.retain(|p, _| seen.contains(p));

        let mut v: Vec<(String, Option<bool>, u64)> = all.into_values().filter(|x| x.2 > 0 && !crate::search::junk(&format!("{}\\", x.0)) && !program(&x.0)).collect();
        v.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        let mut out = vec![];
        for (path, folder, when) in v {
            // the newest that are still there; the older ones are not even looked at
            if out.len() >= MOST * 2 {
                break;
            }
            let folder = match drive_of(&path) {
                Drive::Gone => continue,
                Drive::Far => folder.unwrap_or_else(|| Path::new(&path).extension().is_none()),
                Drive::Here => match std::fs::metadata(&path) {
                    Ok(m) => m.is_dir(),
                    Err(_) => continue,
                },
            };
            out.push(OpenedFile { path, folder, when });
        }
        out
    }
}

/// Programs and shortcuts are not files somebody worked on.
fn program(path: &str) -> bool {
    let p = path.to_lowercase();
    ["exe", "lnk", "msi", "url", "msix", "appx", "msixbundle", "appref-ms", "library-ms", "searchconnector-ms"].iter().any(|e| p.ends_with(&format!(".{e}")))
}

fn listing(dir: &Path, ext: &str) -> Vec<(PathBuf, SystemTime)> {
    let ok = |p: &Path| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext));
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| (e.path(), e)).filter(|(p, _)| ok(p)).filter_map(|(p, e)| Some((p, e.metadata().ok()?.modified().ok()?))).collect()
}

/// One link object for all shortcuts.
struct Link(windows::Win32::UI::Shell::IShellLinkW, windows::Win32::System::Com::IPersistFile);

impl Link {
    fn new() -> Option<Link> {
        use windows::Win32::System::Com::*;
        let l: windows::Win32::UI::Shell::IShellLinkW = unsafe { CoCreateInstance(&windows::Win32::UI::Shell::ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let f = windows::core::Interface::cast(&l).ok()?;
        Some(Link(l, f))
    }
    /// (path, is it a folder) as the shortcut holds them: the target itself is not asked.
    fn target(&self, lnk: &Path) -> Option<(String, bool)> {
        use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
        use windows::Win32::System::Com::STGM_READ;
        let w = wide(&lnk.to_string_lossy());
        let mut b = [0u16; 1024];
        let mut d = WIN32_FIND_DATAW::default();
        unsafe {
            self.1.Load(windows::core::PCWSTR(w.as_ptr()), STGM_READ).ok()?;
            self.0.GetPath(&mut b, &mut d, 0).ok()?;
        }
        let p = crate::util::from_wide(&b);
        (!p.is_empty()).then_some((p, d.dwFileAttributes & 0x10 != 0))
    }
}

/// When Windows saw programs started: (app id or program path, Unix seconds). From Explorer's own counts.
pub fn started() -> Vec<(String, u64)> {
    let mut out = vec![];
    let Some(k) = Key::open(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist") else { return out };
    for g in k.keys() {
        let Some(c) = k.sub(&format!(r"{g}\Count")) else { continue };
        for n in c.names() {
            let b = c.bytes(&n);
            // version 5 of the record: the number of starts at 4, the last one at 60
            if b.len() != 72 {
                continue;
            }
            let num = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            let when = unix((num(64) as u64) << 32 | num(60) as u64);
            let name = rot13(&n);
            if num(4) > 0 && when > 0 && !name.starts_with("UEME_") {
                out.push((name, when));
            }
        }
    }
    out
}

fn rot13(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' => ((c as u8 - b'a' + 13) % 26 + b'a') as char,
            'A'..='Z' => ((c as u8 - b'A' + 13) % 26 + b'A') as char,
            _ => c,
        })
        .collect()
}

/// The last start of each app: `list` holds ids and program paths. A path counts only for the one app that is it.
pub fn last_starts<'a>(items: &[Item], list: impl Iterator<Item = (&'a str, u64)>) -> HashMap<String, u64> {
    let ids: HashMap<String, &str> = items.iter().map(|i| (i.app.id.to_lowercase(), i.app.id.as_str())).collect();
    let mut paths: HashMap<String, Option<&str>> = HashMap::new();
    for i in items.iter().filter(|i| !i.app.path.is_empty() && !installs::is_host(&i.app.path)) {
        paths.entry(i.app.path.to_lowercase()).and_modify(|x| *x = None).or_insert(Some(i.app.id.as_str()));
    }
    let mut out: HashMap<String, u64> = HashMap::new();
    for (what, when) in list {
        let w = what.to_lowercase();
        let w = w.strip_prefix("path:").unwrap_or(&w);
        if let Some(id) = ids.get(w).copied().or_else(|| paths.get(w).copied().flatten()) {
            let e = out.entry(id.to_string()).or_insert(0);
            *e = (*e).max(when);
        }
    }
    out
}

/// The name of an item in the list of hidden ones.
pub fn key(k: &RecentKind) -> String {
    match k {
        RecentKind::App(id) => format!("a:{id}"),
        RecentKind::File { path, .. } => format!("f:{}", path.to_lowercase()),
    }
}

/// A new app that was not opened since it came.
pub fn is_new(s: Option<&Seen>, last: u64, now: u64) -> Option<u64> {
    let added = s?.added;
    (added > 0 && added <= now && now - added < NEW && last <= added).then_some(added)
}

/// The list. `fav`: a favourite app is left out, unless it is new.
pub fn list(items: &[Item], starts: &HashMap<String, u64>, seen: &BTreeMap<String, Seen>, files: &[OpenedFile], hidden: &BTreeMap<String, u64>, fav: impl Fn(&str) -> bool, now: u64) -> Vec<Recent> {
    let mut out: Vec<Recent> = vec![];
    for i in items {
        let id = &i.app.id;
        let last = starts.get(id).copied().unwrap_or(0);
        let new = is_new(seen.get(id), last, now).filter(|_| !i.extra);
        if new.is_none() && (last == 0 || fav(id)) {
            continue;
        }
        out.push(Recent { kind: RecentKind::App(id.clone()), name: i.app.name.clone(), place: String::new(), when: new.unwrap_or(last), fresh: new.is_some() });
    }
    for f in files {
        let p = Path::new(&f.path);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.path.clone());
        out.push(Recent { kind: RecentKind::File { path: f.path.clone(), folder: f.folder }, name, place: place(p), when: f.when, fresh: false });
    }
    // away until it is used again
    out.retain(|r| hidden.get(&key(&r.kind)).is_none_or(|at| r.when > *at));
    out.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.name.cmp(&b.name)));
    out.truncate(MOST);
    out
}

/// The name of the folder something lies in ("Documents", "D:").
pub fn place(p: &Path) -> String {
    let Some(d) = p.parent() else { return String::new() };
    d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.to_string_lossy().trim_end_matches('\\').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::App;
    use crate::startmenu::Cat;

    fn item(id: &str, path: &str) -> Item {
        Item { app: App { name: id.to_uppercase(), id: id.into(), path: path.into(), ..Default::default() }, cat: Cat::Tool, hand: false, extra: false, used: 0.0 }
    }

    #[test]
    fn one_list_by_time() {
        let now = 1000 * DAY;
        let items = [item("used", ""), item("fav", ""), item("new", ""), item("newfav", ""), item("opened", ""), item("old", ""), item("never", "")];
        let starts: HashMap<String, u64> = [("used".to_string(), now - 50), ("fav".to_string(), now - 10), ("opened".to_string(), now - 60)].into();
        let seen = |added| Seen { name: String::new(), added };
        let seen: BTreeMap<String, Seen> = [("used".to_string(), seen(0)), ("new".to_string(), seen(now - DAY)), ("newfav".to_string(), seen(now - 2 * DAY)), ("opened".to_string(), seen(now - DAY)), ("old".to_string(), seen(now - 8 * DAY))].into();
        let file = |path: &str, when| OpenedFile { path: path.into(), folder: false, when };
        let files = [file(r"D:\Films\holiday.mp4", now - 55), file(r"D:\list.txt", now - 5)];
        let get = |hidden: &BTreeMap<String, u64>| list(&items, &starts, &seen, &files, hidden, |id| id.contains("fav"), now);
        let v = get(&BTreeMap::new());
        let names: Vec<(&str, &str, bool)> = v.iter().map(|r| (r.name.as_str(), r.place.as_str(), r.fresh)).collect();
        assert_eq!(names, [("list.txt", "D:", false), ("USED", "", false), ("holiday.mp4", "Films", false), ("OPENED", "", false), ("NEW", "", true), ("NEWFAV", "", true)]);
        // taken out: away until it is used again
        let mut hidden: BTreeMap<String, u64> = [(key(&v[1].kind), now - 50), (key(&v[2].kind), now - 56)].into();
        assert_eq!(get(&hidden).len(), 5);
        hidden.insert(key(&v[4].kind), now);
        assert_eq!(get(&hidden).len(), 4);
    }

    #[test]
    fn windows_counts_belong_to_one_app() {
        let items = [item("Chrome", r"C:\x\chrome.exe"), item("{6D}\\a.exe", r"C:\p\a.exe"), item("n1", r"C:\w\cmd.exe"), item("t1", r"C:\t\t.exe"), item("t2", r"C:\t\t.exe")];
        let v = last_starts(&items, [("chrome", 5), (r"path:C:\X\chrome.exe", 9), (r"{6d}\A.EXE", 3), (r"C:\w\cmd.exe", 7), (r"C:\t\t.exe", 8), ("other", 1)].into_iter());
        assert_eq!(v, [("Chrome".to_string(), 9), ("{6D}\\a.exe".to_string(), 3)].into());
        assert_eq!(rot13("HRZR_PGYFRFFVBA"), "UEME_CTLSESSION");
    }
}
