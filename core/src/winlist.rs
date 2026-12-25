//! Open app windows, the way a taskbar sees them, kept live by events (no polling).
//!
//! - Which windows: visible, not cloaked (DWMWA_CLOAKED: other virtual desktops, suspended UWP frames), not tool
//!   windows, not owned (dialogs), unless WS_EX_APPWINDOW asks for a button.
//! - Grouping: AppUserModelID from the window's property store (SHGetPropertyStoreForWindow), else the packaged
//!   process's AUMID, else the exe path (lower case).
//! - Events: SetWinEventHook (out of context, passive) for create/destroy/show/hide/cloak/title/foreground/
//!   minimize/move; a shell hook window (RegisterShellHookWindow) for HSHELL_FLASH = "asks for attention".
use crate::util::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, Default)]
pub struct WinInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub class: String,
    pub aumid: String,
    pub exe: String,
    /// grouping key: AUMID, else exe path (lower case)
    pub group: String,
    pub monitor: isize,
    pub minimized: bool,
    /// maximized (a change is told like a new title: the bar's islands go away over a maximized app)
    pub maximized: bool,
    pub attention: bool,
    /// opening order (smaller = opened earlier); windows found at start keep Z order
    pub seq: u64,
    /// when it was last in front (a rising number, 0: not yet seen there)
    pub used: u64,
}

impl WinInfo {
    pub fn json(&self) -> Value {
        json!({
            "hwnd": self.hwnd, "pid": self.pid, "title": self.title, "class": self.class, "aumid": self.aumid,
            "exe": self.exe, "group": self.group, "monitor": self.monitor, "minimized": self.minimized,
            "maximized": self.maximized, "attention": self.attention, "seq": self.seq,
        })
    }
}

/// Classes that never get a button.
const SKIP_CLASSES: &[&str] = &["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow", "RustTaskbarOwner", "RustTaskbarShellHook"];

pub fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut _ as *mut _, 4) }.is_ok() && v != 0
}

/// Does this window get a taskbar button?
pub fn is_app_window(h: HWND) -> bool {
    app_window_rule(h, true)
}

fn app_window_rule(h: HWND, check_cloak: bool) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || (check_cloak && cloaked(h)) {
            return false;
        }
        let cls = class_name(h);
        if SKIP_CLASSES.contains(&cls.as_str()) || cls.starts_with("RustTaskbar") {
            return false;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_APPWINDOW.0 != 0 {
            return true;
        }
        if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
            return false;
        }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        if GetWindowTextLengthW(h) == 0 {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            if r.right - r.left <= 1 || r.bottom - r.top <= 1 {
                return false;
            }
        }
        true
    }
}

/// AppUserModelID set on the window (property store), if any.
pub fn window_aumid(h: HWND) -> String {
    use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
    use windows::Win32::System::Com::StructuredStorage::*;
    use windows::Win32::UI::Shell::PropertiesSystem::*;
    unsafe {
        let Ok(ps) = SHGetPropertyStoreForWindow::<IPropertyStore>(h) else { return String::new() };
        let Ok(mut pv) = ps.GetValue(&PKEY_AppUserModel_ID) else { return String::new() };
        let s = PropVariantToBSTR(&pv).map(|b| b.to_string()).unwrap_or_default();
        let _ = PropVariantClear(&mut pv);
        s
    }
}

/// AUMID of a packaged process (empty for normal desktop apps).
pub fn process_aumid(pid: u32) -> String {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Threading::*;
    unsafe {
        let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut n = 256u32;
        let mut b = [0u16; 256];
        let r = GetApplicationUserModelId(hp, &mut n, Some(windows::core::PWSTR(b.as_mut_ptr())));
        let _ = CloseHandle(hp);
        if r.is_ok() { from_wide(&b) } else { String::new() }
    }
}

/// UWP apps live in ApplicationFrameHost: the real app is the CoreWindow child of another process.
fn frame_child_pid(h: HWND, frame_pid: u32) -> Option<u32> {
    struct S {
        frame: u32,
        found: u32,
    }
    unsafe extern "system" fn cb(c: HWND, lp: LPARAM) -> windows::core::BOOL {
        let s = unsafe { &mut *(lp.0 as *mut S) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(c, Some(&mut pid)) };
        if pid != 0 && pid != s.frame {
            s.found = pid;
            return windows::core::BOOL(0);
        }
        windows::core::BOOL(1)
    }
    let mut s = S { frame: frame_pid, found: 0 };
    unsafe {
        let _ = EnumChildWindows(Some(h), Some(cb), LPARAM(&mut s as *mut _ as isize));
    }
    (s.found != 0).then_some(s.found)
}

pub fn info(h: HWND, seq: u64) -> WinInfo {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let class = class_name(h);
    let mut app_pid = pid;
    if class == "ApplicationFrameWindow" {
        if let Some(p) = frame_child_pid(h, pid) {
            app_pid = p;
        }
    }
    let mut aumid = window_aumid(h);
    if aumid.is_empty() {
        aumid = process_aumid(app_pid);
    }
    let exe = process_path(app_pid);
    let group = if !aumid.is_empty() {
        aumid.clone()
    } else if !exe.is_empty() {
        exe.to_lowercase()
    } else {
        format!("pid:{app_pid}")
    };
    let monitor = unsafe { windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST).0 as isize };
    WinInfo { hwnd: h.0 as isize, pid: app_pid, title: window_text(h), class, aumid, exe, group, monitor, minimized: unsafe { IsIconic(h).as_bool() }, maximized: unsafe { IsZoomed(h).as_bool() }, attention: false, seq, used: 0 }
}

/// All app windows now, in Z order (top first).
pub fn snapshot() -> Vec<WinInfo> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        let v = unsafe { &mut *(lp.0 as *mut Vec<HWND>) };
        v.push(h);
        windows::core::BOOL(1)
    }
    let mut hs: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut hs as *mut _ as isize));
    }
    hs.into_iter().filter(|&h| is_app_window(h)).enumerate().map(|(i, h)| info(h, i as u64)).collect()
}

/// The app windows of the Default desktop, asked from another desktop (a hidden test desktop): window details
/// cannot be read across desktops, so a windowless `rtb windows` (next to this exe) runs on WinSta0\Default and
/// prints them. Read-only.
pub fn snapshot_default_relay() -> Vec<WinInfo> {
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::ReadFile;
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::*;
    let Some(exe) = std::env::current_exe().ok().map(|p| p.with_file_name("rtb.exe")).filter(|p| p.is_file()) else { return vec![] };
    let mut out = vec![];
    unsafe {
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, bInheritHandle: true.into(), ..Default::default() };
        let (mut rd, mut wr) = (HANDLE::default(), HANDLE::default());
        if CreatePipe(&mut rd, &mut wr, Some(&sa), 1 << 20).is_err() {
            return vec![];
        }
        let _ = SetHandleInformation(rd, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
        let mut cmd = wide(&format!("\"{}\" windows", exe.display()));
        let mut desk = wide(r"WinSta0\Default");
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: windows::core::PWSTR(desk.as_mut_ptr()), dwFlags: STARTF_USESTDHANDLES, hStdOutput: wr, hStdError: wr, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        let ok = CreateProcessW(None, Some(windows::core::PWSTR(cmd.as_mut_ptr())), None, None, true, CREATE_NO_WINDOW, None, windows::core::PCWSTR::null(), &si, &mut pi);
        let _ = CloseHandle(wr);
        if ok.is_ok() {
            let _ = CloseHandle(pi.hThread);
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let mut got = 0u32;
                if ReadFile(rd, Some(&mut buf), Some(&mut got), None).is_err() || got == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..got as usize]);
            }
            let _ = WaitForSingleObject(pi.hProcess, 3000);
            let _ = CloseHandle(pi.hProcess);
        }
        let _ = CloseHandle(rd);
    }
    let Ok(v) = serde_json::from_slice::<Value>(&out) else { return vec![] };
    v["windows"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|w| WinInfo {
                    hwnd: w["hwnd"].as_i64().unwrap_or(0) as isize,
                    pid: w["pid"].as_u64().unwrap_or(0) as u32,
                    title: w["title"].as_str().unwrap_or("").into(),
                    class: w["class"].as_str().unwrap_or("").into(),
                    aumid: w["aumid"].as_str().unwrap_or("").into(),
                    exe: w["exe"].as_str().unwrap_or("").into(),
                    group: w["group"].as_str().unwrap_or("").into(),
                    monitor: w["monitor"].as_i64().unwrap_or(0) as isize,
                    minimized: w["minimized"].as_bool().unwrap_or(false),
                    maximized: w["maximized"].as_bool().unwrap_or(false),
                    attention: w["attention"].as_bool().unwrap_or(false),
                    seq: w["seq"].as_u64().unwrap_or(0),
                    used: 0,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Windows grouped by app, groups in order of their first window.
pub fn groups(ws: &[WinInfo]) -> Vec<(String, Vec<&WinInfo>)> {
    let mut order: Vec<String> = vec![];
    let mut map: HashMap<&str, Vec<&WinInfo>> = HashMap::new();
    let mut sorted: Vec<&WinInfo> = ws.iter().collect();
    sorted.sort_by_key(|w| w.seq);
    for w in sorted {
        if !map.contains_key(w.group.as_str()) {
            order.push(w.group.clone());
        }
        map.entry(w.group.as_str()).or_default().push(w);
    }
    order.into_iter().map(|g| {
        let v = map.remove(g.as_str()).unwrap_or_default();
        (g, v)
    }).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// live tracking

#[derive(Clone, Debug)]
pub enum Change {
    Added(WinInfo),
    Removed(isize),
    Updated(WinInfo),
    Foreground(isize),
    Attention(isize, bool),
}

impl Change {
    pub fn json(&self) -> Value {
        match self {
            Change::Added(w) => json!({"event": "added", "window": w.json()}),
            Change::Removed(h) => json!({"event": "removed", "hwnd": h}),
            Change::Updated(w) => json!({"event": "updated", "window": w.json()}),
            Change::Foreground(h) => json!({"event": "foreground", "hwnd": h}),
            Change::Attention(h, on) => json!({"event": "attention", "hwnd": h, "on": on}),
        }
    }
}

struct Tracker {
    wins: HashMap<isize, WinInfo>,
    next_seq: u64,
    /// each window's place in the opening order and when it was last in front, kept while the window exists: a
    /// hidden one (another desktop or workspace) comes back where it was
    seqs: HashMap<isize, u64>,
    used: HashMap<isize, u64>,
    cb: Box<dyn FnMut(&Change)>,
    shell_msg: u32,
    hooks: Vec<HWINEVENTHOOK>,
    /// place changes of the front window's thread only: (its thread, the hook)
    places: Option<(u32, HWINEVENTHOOK)>,
    shell_wnd: HWND,
    /// changes that came while the callback ran, in order
    queue: VecDeque<Change>,
    busy: bool,
    /// windows whose flashing Windows took back, and when (a blinking one is lit again within half a second)
    calm: HashMap<isize, std::time::Instant>,
}

fn root_owner(h: isize) -> isize {
    unsafe { GetAncestor(HWND(h as *mut _), GA_ROOTOWNER) }.0 as isize
}

/// The listed window that window `h` belongs to: itself, an owner up its chain (a dialog), else one hanging on the
/// same root owner.
fn listed_owner(h: isize, listed: impl Fn(isize) -> bool, all: impl Iterator<Item = isize>) -> Option<isize> {
    let mut o = HWND(h as *mut _);
    while !o.is_invalid() {
        if listed(o.0 as isize) {
            return Some(o.0 as isize);
        }
        o = unsafe { GetWindow(o, GW_OWNER) }.unwrap_or_default();
    }
    let root = root_owner(h);
    if root == 0 {
        return None;
    }
    let mut all = all;
    all.find(|&w| root_owner(w) == root)
}

/// The window of `wins` that the front window `fg` stands for (a dialog stands for its app); `fg` when none.
pub fn front_of(fg: isize, wins: &[WinInfo]) -> isize {
    listed_owner(fg, |h| wins.iter().any(|w| w.hwnd == h), wins.iter().map(|w| w.hwnd)).unwrap_or(fg)
}

/// Window `h` is in front now.
fn mark_used(h: HWND) {
    TRACKER.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            let h = h.0 as isize;
            if h == 0 {
                return;
            }
            let key = listed_owner(h, |k| t.wins.contains_key(&k), t.wins.keys().copied()).unwrap_or(h);
            t.next_seq += 1;
            let n = t.next_seq;
            t.used.insert(key, n);
            if let Some(w) = t.wins.get_mut(&key) {
                w.used = n;
            }
        }
    });
}

/// A window is gone: its handle may be given to another.
fn forget(key: isize) {
    TRACKER.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            t.seqs.remove(&key);
            t.used.remove(&key);
        }
    });
}

thread_local! {
    static TRACKER: RefCell<Option<Tracker>> = const { RefCell::new(None) };
}

fn emit(c: Change) {
    /// Puts the callback back, also when it panics.
    struct Back(Option<Box<dyn FnMut(&Change)>>);
    impl Drop for Back {
        fn drop(&mut self) {
            let cb = self.0.take();
            TRACKER.with(|t| {
                if let Some(t) = t.borrow_mut().as_mut() {
                    if let Some(cb) = cb {
                        t.cb = cb;
                    }
                    t.busy = false;
                }
            });
        }
    }
    // the callback runs outside the borrow so it may read `windows()`; a change that comes while it runs waits
    let cb = TRACKER.with(|t| {
        let mut b = t.borrow_mut();
        let t = b.as_mut()?;
        t.queue.push_back(c);
        if t.busy {
            return None;
        }
        t.busy = true;
        Some(std::mem::replace(&mut t.cb, Box::new(|_| {})))
    });
    let Some(cb) = cb else { return };
    let mut back = Back(Some(cb));
    while let Some(c) = TRACKER.with(|t| t.borrow_mut().as_mut().and_then(|t| t.queue.pop_front())) {
        if let Some(cb) = back.0.as_mut() {
            cb(&c);
        }
    }
}

/// Re-check one window: add, remove or update it.
fn recheck(h: HWND) {
    let key = h.0 as isize;
    let is_app = is_app_window(h);
    let known = TRACKER.with(|t| t.borrow().as_ref().and_then(|t| t.wins.get(&key).cloned()));
    match (known, is_app) {
        (None, true) => {
            let (seq, used) = TRACKER.with(|t| {
                t.borrow_mut().as_mut().map(|t| {
                    let next = &mut t.next_seq;
                    let seq = *t.seqs.entry(key).or_insert_with(|| {
                        *next += 1;
                        *next
                    });
                    (seq, t.used.get(&key).copied().unwrap_or(0))
                })
                .unwrap_or((0, 0))
            });
            let w = WinInfo { used, ..info(h, seq) };
            TRACKER.with(|t| {
                if let Some(t) = t.borrow_mut().as_mut() {
                    t.wins.insert(key, w.clone());
                }
            });
            emit(Change::Added(w));
        }
        (Some(_), false) => {
            TRACKER.with(|t| {
                if let Some(t) = t.borrow_mut().as_mut() {
                    t.wins.remove(&key);
                    t.calm.remove(&key);
                }
            });
            emit(Change::Removed(key));
        }
        // a Store app's frame came before its app: it was taken for the frame host; the app is there now
        (Some(old), true) if old.class == "ApplicationFrameWindow" && old.exe.to_lowercase().ends_with("applicationframehost.exe") && frame_child_pid(h, old.pid).is_some() => {
            let w = WinInfo { attention: old.attention, used: old.used, ..info(h, old.seq) };
            if w.group != old.group || w.title != old.title || w.minimized != old.minimized || w.maximized != old.maximized || w.monitor != old.monitor {
                TRACKER.with(|t| {
                    if let Some(t) = t.borrow_mut().as_mut() {
                        t.wins.insert(key, w.clone());
                    }
                });
                emit(Change::Updated(w));
            }
        }
        (Some(old), true) => {
            let title = window_text(h);
            let minimized = unsafe { IsIconic(h).as_bool() };
            let maximized = unsafe { IsZoomed(h).as_bool() };
            let monitor = unsafe { windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST).0 as isize };
            if title != old.title || minimized != old.minimized || maximized != old.maximized || monitor != old.monitor {
                let w = WinInfo { title, minimized, maximized, monitor, ..old };
                TRACKER.with(|t| {
                    if let Some(t) = t.borrow_mut().as_mut() {
                        t.wins.insert(key, w.clone());
                    }
                });
                emit(Change::Updated(w));
            }
        }
        (None, false) => {}
    }
}

/// Cheap position-only recheck (for high-frequency EVENT_OBJECT_LOCATIONCHANGE during window drags):
/// never calls cross-process WM_GETTEXT (`window_text`), only reads minimize/maximize/monitor state.
fn recheck_pos(h: HWND) {
    let key = h.0 as isize;
    let Some(old) = TRACKER.with(|t| t.borrow().as_ref().and_then(|t| t.wins.get(&key).cloned())) else { return };
    let minimized = unsafe { IsIconic(h).as_bool() };
    let maximized = unsafe { IsZoomed(h).as_bool() };
    let monitor = unsafe { windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST).0 as isize };
    if minimized != old.minimized || maximized != old.maximized || monitor != old.monitor {
        let w = WinInfo { minimized, maximized, monitor, ..old };
        TRACKER.with(|t| {
            if let Some(t) = t.borrow_mut().as_mut() {
                t.wins.insert(key, w.clone());
            }
        });
        emit(Change::Updated(w));
    }
}

fn set_attention(h: isize, on: bool) {
    let changed = TRACKER.with(|t| {
        let mut b = t.borrow_mut();
        let Some(t) = b.as_mut() else { return false };
        if !on {
            t.calm.remove(&h);
        }
        match t.wins.get_mut(&h) {
            Some(w) if w.attention != on => {
                w.attention = on;
                true
            }
            _ => false,
        }
    });
    if changed {
        emit(Change::Attention(h, on));
    }
}

unsafe extern "system" fn win_event(_hk: HWINEVENTHOOK, ev: u32, h: HWND, id_obj: i32, id_child: i32, _th: u32, _t: u32) {
    if h.is_invalid() || id_obj != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
        return;
    }
    // before the top-level check: a destroyed window has no ancestor left
    if ev == EVENT_OBJECT_DESTROY {
        forget(h.0 as isize);
    }
    // only top-level windows matter
    let top = unsafe { GetAncestor(h, GA_ROOT) };
    if top != h {
        return;
    }
    match ev {
        EVENT_OBJECT_DESTROY => {
            let key = h.0 as isize;
            let known = TRACKER.with(|t| {
                t.borrow_mut().as_mut().map(|t| {
                    t.calm.remove(&key);
                    t.wins.remove(&key).is_some()
                })
            })
            .unwrap_or(false);
            if known {
                emit(Change::Removed(key));
            }
        }
        EVENT_SYSTEM_FOREGROUND => {
            follow_places(h);
            recheck(h);
            mark_used(h);
            set_attention(h.0 as isize, false);
            emit(Change::Foreground(h.0 as isize));
        }
        EVENT_OBJECT_LOCATIONCHANGE => {
            // frequent while dragging: only known windows, only minimize/maximize/monitor changes (no WM_GETTEXT)
            recheck_pos(h);
        }
        EVENT_SYSTEM_MOVESIZEEND => {
            recheck(h);
            // a move alone changes nothing tracked, but the bar decides now whether the window lies under an island
            if let Some(w) = TRACKER.with(|t| t.borrow().as_ref().and_then(|t| t.wins.get(&(h.0 as isize)).cloned())) {
                emit(Change::Updated(w));
            }
        }
        _ => recheck(h),
    }
}

/// Windows reports a place change for everything that moves on the whole screen, the pointer and carets included, and
/// each one woke the bar's thread. A window is maximized, or dragged to another screen, while it is in front: only
/// its thread is listened to (`resync` catches the rest within a second).
fn follow_places(h: HWND) {
    let th = unsafe { GetWindowThreadProcessId(h, None) };
    let old = TRACKER.with(|t| {
        let mut b = t.borrow_mut();
        let t = b.as_mut()?;
        if t.places.is_some_and(|p| p.0 == th) {
            return None;
        }
        Some(t.places.take())
    });
    let Some(old) = old else { return };
    unsafe {
        if let Some((_, hk)) = old {
            let _ = UnhookWinEvent(hk);
        }
        if th == 0 {
            return;
        }
        let hk = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(win_event), 0, th, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if !hk.is_invalid() {
            TRACKER.with(|t| {
                if let Some(t) = t.borrow_mut().as_mut() {
                    t.places = Some((th, hk));
                }
            });
        }
    }
}

/// Each window's button on our bar, in screen pixels, per bar (monitor): Windows animates a minimize into it and a
/// restore out of it (HSHELL_GETMINRECT). Sajjad 2026-11-28: apps fly into their icon and back out of it.
static MIN_RECTS: std::sync::Mutex<Vec<(isize, Vec<(isize, [i16; 4])>)>> = std::sync::Mutex::new(Vec::new());

/// The buttons of one bar (`bar` = its monitor): (window, [left, top, right, bottom]).
pub fn set_min_rects(bar: isize, v: Vec<(isize, [i16; 4])>) {
    if let Ok(mut all) = MIN_RECTS.lock() {
        // a window moved to this bar's screen is no longer answered by the other bar
        for (b, list) in all.iter_mut() {
            if *b != bar {
                list.retain(|(h, _)| !v.iter().any(|(w, _)| w == h));
            }
        }
        match all.iter_mut().find(|(b, _)| *b == bar) {
            Some((_, old)) => {
                if *old != v {
                    *old = v;
                }
            }
            None => all.push((bar, v)),
        }
    }
}

/// How many times Windows asked where a window's button is (tests).
static MIN_ASKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static MIN_ASKS_ALL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static MIN_LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// (all questions, questions about a window on our bar)
pub fn min_rect_asks() -> (u32, u32) {
    (MIN_ASKS_ALL.load(std::sync::atomic::Ordering::SeqCst), MIN_ASKS.load(std::sync::atomic::Ordering::SeqCst))
}

/// The last question: the window and the rectangle Windows had (tests).
pub fn min_rect_last() -> String {
    MIN_LAST.lock().map(|g| g.clone()).unwrap_or_default()
}

/// The bars went away (rebuilt for new screens): no old answers.
pub fn clear_min_rects() {
    if let Ok(mut all) = MIN_RECTS.lock() {
        all.clear();
    }
}

fn min_rect(hwnd: isize) -> Option<[i16; 4]> {
    let all = MIN_RECTS.lock().ok()?;
    all.iter().flat_map(|(_, v)| v.iter()).find(|(h, _)| *h == hwnd).map(|(_, r)| *r)
}

static PROBE_ASKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PROBE_MSG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PROBE_LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Does Windows ask a shell hook window (not Explorer's) where a minimizing window goes? A window far off every
/// screen, with Windows' own animation turned off for it, shows itself without taking the focus, minimizes and
/// comes back; nothing of it is ever on a screen. Read-only for everything else.
pub fn probe_minrect() -> Res<serde_json::Value> {
    use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    unsafe extern "system" fn hook(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if m != 0 && m == PROBE_MSG.load(std::sync::atomic::Ordering::SeqCst) && wp.0 == 5 && lp.0 != 0 {
            PROBE_ASKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let info = lp.0 as *const ShellHookInfo;
            if let Ok(mut g) = PROBE_LAST.lock() {
                *g = unsafe { format!("{:#x} {:?}", (*info).hwnd, (*info).rc) };
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }
    unsafe extern "system" fn plain(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }
    let pump = |ms: u64| {
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_millis() < ms as u128 {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    unsafe {
        let inst = GetModuleHandleW(None).map_err(|e| e.message())?;
        PROBE_MSG.store(RegisterWindowMessageW(windows::core::w!("SHELLHOOK")), std::sync::atomic::Ordering::SeqCst);
        let hc = windows::core::w!("RtbMinRectProbeHook");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(hook), hInstance: inst.into(), lpszClassName: hc, ..Default::default() });
        let hw = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, hc, hc, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None).map_err(|e| e.message())?;
        let _ = RegisterShellHookWindow(hw);
        let tc = windows::core::w!("RtbMinRectProbeWin");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain), hInstance: inst.into(), lpszClassName: tc, ..Default::default() });
        // a normal app window (Windows asks only for windows that would have a taskbar button), cloaked: no bar
        // shows it and nothing of it is drawn
        // past the right edge of all screens (not -32000: minimized windows are parked there); no extended style,
        // or Windows does not count it as a taskbar window and asks nobody
        let right = GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) + 200;
        let tw = CreateWindowExW(WINDOW_EX_STYLE(0), tc, tc, WS_OVERLAPPEDWINDOW, right, 0, 160, 120, None, None, Some(inst.into()), None).map_err(|e| e.message())?;
        let on = windows::core::BOOL(1);
        let _ = DwmSetWindowAttribute(tw, windows::Win32::Graphics::Dwm::DWMWA_CLOAK, &on as *const _ as *const _, 4);
        if std::env::var("RTB_PROBE_NOANIM").is_ok() {
            let _ = DwmSetWindowAttribute(tw, DWMWA_TRANSITIONS_FORCEDISABLED, &on as *const _ as *const _, 4);
        }
        let _ = ShowWindow(tw, SW_SHOWNOACTIVATE);
        pump(150);
        let _ = ShowWindow(tw, SW_SHOWMINNOACTIVE);
        pump(300);
        let _ = ShowWindow(tw, SW_SHOWNOACTIVATE);
        pump(300);
        let _ = DestroyWindow(tw);
        let _ = DeregisterShellHookWindow(hw);
        let _ = DestroyWindow(hw);
    }
    Ok(serde_json::json!({"asked": PROBE_ASKS.load(std::sync::atomic::Ordering::SeqCst), "last": PROBE_LAST.lock().map(|g| g.clone()).unwrap_or_default()}))
}

/// What Windows hands a shell hook window with HSHELL_GETMINRECT (its rectangle is four SHORTs, not a RECT).
#[repr(C)]
struct ShellHookInfo {
    hwnd: isize,
    rc: [i16; 4],
}

/// Register the shell hook window again: the last one registered answers HSHELL_GETMINRECT, so after Explorer
/// starts again (its taskbar registers anew) ours must come after it.
pub fn reregister_shell_hook() {
    let h = SHELL_WND.load(std::sync::atomic::Ordering::SeqCst);
    if h != 0 {
        // the hook window's own thread does it (this is called from the taskbar owner's thread)
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_REREGISTER, WPARAM(0), LPARAM(0));
        }
    }
}

const WM_REREGISTER: u32 = WM_APP + 77;

/// The shell hook window (any thread may register it again).
static SHELL_WND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

unsafe extern "system" fn shell_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_REREGISTER {
        unsafe {
            let _ = DeregisterShellHookWindow(h);
            let _ = RegisterShellHookWindow(h);
        }
        return LRESULT(0);
    }
    let sm = TRACKER.with(|t| t.borrow().as_ref().map(|t| t.shell_msg).unwrap_or(0));
    if m != 0 && m == sm {
        let code = wp.0 as u32;
        let target = lp.0;
        // HSHELL_GETMINRECT: a window minimizes or comes back; give it its button on our bar
        if code == 5 && lp.0 != 0 {
            let info = lp.0 as *mut ShellHookInfo;
            MIN_ASKS_ALL.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let had = unsafe { format!("{:#x} {:?}", (*info).hwnd, (*info).rc) };
            if let Ok(mut g) = MIN_LAST.lock() {
                *g = had.clone();
            }
            let ours = min_rect(unsafe { (*info).hwnd });
            // the first questions of a run go to the log: they show that Windows asks us, and what Explorer said
            if MIN_ASKS_ALL.load(std::sync::atomic::Ordering::SeqCst) <= 12 {
                crate::taskbar::log(&format!("minimize target asked: {had} -> {}", ours.map(|r| format!("{r:?}")).unwrap_or_else(|| "not ours".into())));
            }
            if let Some(r) = ours {
                MIN_ASKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                unsafe { (*info).rc = r };
                return LRESULT(1);
            }
            return LRESULT(0);
        }
        match code {
            0x8006 => {
                // HSHELL_FLASH
                TRACKER.with(|t| {
                    if let Some(t) = t.borrow_mut().as_mut() {
                        t.calm.remove(&target);
                    }
                });
                set_attention(target, true)
            }
            4 | 0x8004 => {
                // HSHELL_WINDOWACTIVATED / RUDEAPPACTIVATED (also for administrator apps, which send no WinEvent)
                mark_used(HWND(target as *mut _));
                set_attention(target, false)
            }
            6 => {
                // HSHELL_REDRAW: title OR dynamic window icon (WM_SETICON) changed, or the window stopped flashing
                // (the same title as before; `resync` ends it when no new flash comes)
                TRACKER.with(|t| {
                    if let Some(t) = t.borrow_mut().as_mut() {
                        if t.wins.get(&target).is_some_and(|w| w.attention && w.title == window_text(HWND(target as *mut _))) {
                            t.calm.insert(target, std::time::Instant::now());
                        }
                    }
                });
                recheck(HWND(target as *mut _));
                if let Some(w) = TRACKER.with(|t| t.borrow().as_ref().and_then(|t| t.wins.get(&target).cloned())) {
                    emit(Change::Updated(w));
                }
            }
            // HSHELL_LANGUAGE: the input language changed; listeners read the new layout at once
            8 => emit(Change::Foreground(unsafe { GetForegroundWindow() }.0 as isize)),
            _ => {}
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

/// Start tracking on this thread (the thread must pump messages). The callback gets every change; the current
/// windows arrive first as `Added`, in Z order. Stop with `stop()`.
pub fn start(cb: impl FnMut(&Change) + 'static) -> Res<()> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    if TRACKER.with(|t| t.borrow().is_some()) {
        return Err("already tracking on this thread".into());
    }
    unsafe {
        let inst = GetModuleHandleW(None).map_err(|e| e.message())?;
        let cls = windows::core::w!("RustTaskbarShellHook");
        let wc = WNDCLASSW { lpfnWndProc: Some(shell_proc), hInstance: inst.into(), lpszClassName: cls, ..Default::default() };
        RegisterClassW(&wc);
        let shell_wnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, cls, cls, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None).map_err(|e| e.message())?;
        let shell_msg = RegisterWindowMessageW(windows::core::w!("SHELLHOOK"));
        TRACKER.with(|t| *t.borrow_mut() = Some(Tracker { wins: HashMap::new(), next_seq: 0, seqs: HashMap::new(), used: HashMap::new(), cb: Box::new(cb), shell_msg, hooks: vec![], places: None, shell_wnd, queue: VecDeque::new(), busy: false, calm: HashMap::new() }));
        let _ = RegisterShellHookWindow(shell_wnd);
        SHELL_WND.store(shell_wnd.0 as isize, std::sync::atomic::Ordering::SeqCst);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut hooks = vec![];
        for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE), (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE), (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)] {
            let hk = SetWinEventHook(a, b, None, Some(win_event), 0, 0, flags);
            if !hk.is_invalid() {
                hooks.push(hk);
            }
        }
        TRACKER.with(|t| {
            if let Some(t) = t.borrow_mut().as_mut() {
                t.hooks = hooks;
            }
        });
        follow_places(GetForegroundWindow());
    }
    // the windows open now (bottom of Z order first gets the lowest seq: roughly opening order)
    let mut now = snapshot();
    now.reverse();
    for w in now {
        recheck(HWND(w.hwnd as *mut _));
        // bottom first: the upper window counts as used later
        mark_used(HWND(w.hwnd as *mut _));
    }
    mark_used(unsafe { GetForegroundWindow() });
    Ok(())
}

pub fn stop() {
    if let Some(t) = TRACKER.with(|t| t.borrow_mut().take()) {
        unsafe {
            for h in t.hooks.into_iter().chain(t.places.map(|p| p.1)) {
                let _ = UnhookWinEvent(h);
            }
            let _ = DeregisterShellHookWindow(t.shell_wnd);
            let _ = DestroyWindow(t.shell_wnd);
            SHELL_WND.store(0, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// Check every known window again and add open ones that were missed. Windows does not deliver the WinEvents of
/// an app running as administrator (Windscribe, Magnifier) to a normal process, so such a window that hid or closed
/// stayed as a ghost button: a click opened nothing and End task had nothing to close (Sajjad 2026-11-28).
/// Call it on the tracking thread, every second or two.
pub fn resync() {
    let known: Vec<isize> = TRACKER.with(|t| t.borrow().as_ref().map(|t| t.wins.keys().copied().collect()).unwrap_or_default());
    for k in known {
        recheck(HWND(k as *mut _));
    }
    // closed windows whose destroy event never came
    TRACKER.with(|t| {
        if let Some(t) = t.borrow_mut().as_mut() {
            let alive = |h: &isize| unsafe { IsWindow(Some(HWND(*h as *mut _))).as_bool() };
            t.seqs.retain(|k, _| alive(k));
            t.used.retain(|k, _| alive(k));
        }
    });
    // a flash that Windows ended over a second ago
    let over: Vec<isize> = TRACKER.with(|t| {
        let mut b = t.borrow_mut();
        let Some(t) = b.as_mut() else { return vec![] };
        let v: Vec<isize> = t.calm.iter().filter(|x| x.1.elapsed().as_millis() > 1200).map(|x| *x.0).collect();
        t.calm.retain(|k, _| !v.contains(k));
        v
    });
    for k in over {
        set_attention(k, false);
    }
    // only the handles: reading every window's details (property store, process, path) each second was wasted
    // work, since only a missed window needs them
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        let v = unsafe { &mut *(lp.0 as *mut Vec<HWND>) };
        v.push(h);
        windows::core::BOOL(1)
    }
    let mut hs: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut hs as *mut _ as isize));
    }
    for h in hs.into_iter().rev() {
        let new = TRACKER.with(|t| t.borrow().as_ref().is_some_and(|t| !t.wins.contains_key(&(h.0 as isize))));
        if new && is_app_window(h) {
            recheck(h);
        }
    }
}

/// The tracked windows, in opening order.
pub fn windows() -> Vec<WinInfo> {
    let mut v: Vec<WinInfo> = TRACKER.with(|t| t.borrow().as_ref().map(|t| t.wins.values().cloned().collect()).unwrap_or_default());
    v.sort_by_key(|w| w.seq);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grouping_keeps_first_seen_order() {
        let w = |h: isize, g: &str, seq: u64| WinInfo { hwnd: h, group: g.into(), seq, ..Default::default() };
        let ws = vec![w(1, "b", 5), w(2, "a", 1), w(3, "b", 2), w(4, "c", 9)];
        let g = groups(&ws);
        let names: Vec<&str> = g.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert_eq!(g[1].1.iter().map(|w| w.hwnd).collect::<Vec<_>>(), [3, 1]);
    }
}
