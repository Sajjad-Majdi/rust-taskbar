//! Hide and restore the Windows taskbar, and keep it hidden while the bar runs.
//!
//! Rules (Sajjad):
//! - Maximized windows run under our floating bar: when the Windows taskbar is hidden, every monitor's work area is
//!   the whole monitor (SPI_SETWORKAREA). No app bar space is reserved. A restore puts the saved work areas back.
//!   The full-width bar (one bar like Windows' own, Sajjad 2026-11-30: «باید تا بالاش بیان») keeps its strip:
//!   `set_reserve` makes those monitors' work areas end at the bar's top (not while it auto-hides). The saved
//!   originals stay the originals, so every restore (quit, guard, restore-taskbar) gives the strip back.
//! - While hidden, the taskbar auto-hides (Explorer frees its strip only then); the state before is saved and put
//!   back by every restore.
//! - No flash at sign-in (Sajjad 2026-11-29: Windows' taskbar showed for a few seconds before ours): when the
//!   session ends (sign-out, restart, shutdown) the taskbar is NOT restored. It stays auto-hidden, so at the next
//!   sign-in Explorer starts it hidden, and the bar takes it over without it ever being painted. The state file keeps
//!   `hidden` + the true originals (`kept`), so the next hide, the guard, the off switch and `rtb restore-taskbar`
//!   still put the original state back. Should the bar never start again, the taskbar only stays auto-hidden (it
//!   still slides up at the screen edge) until `rtb restore-taskbar`.
//! - If the bar crashes, is killed or quits, the Windows taskbar MUST come back. Layers:
//!   1. clean quit / Ctrl+C / panic hook restore in process (a session end keeps it hidden, see above);
//!   2. `rtb-guard.exe`, a separate tiny process that waits on the bar process and restores when it ends in any way
//!      (spawned through a short-lived middle process, so killing the bar's process tree does not kill it);
//!      the bar starts a new guard when the guard dies;
//!   3. `rtb restore-taskbar` always works (also with no state file).
//! - The state file is written BEFORE anything is changed (write-ahead), and the original work areas are kept
//!   while the taskbar is hidden, so a second hide never saves our own full-screen areas as "original".
//!
//! Tests never touch the real taskbar: `Target::Fake` aims at windows with a test class name (prefix `RtbFake`) on a
//! hidden desktop, and only simulates work-area changes. Hiding the REAL taskbar needs `allow_real(true)`, which only
//! the CLI flag `--real-taskbar` sets.
use crate::monitors;
use crate::util::*;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

pub const FAKE_PREFIX: &str = "RtbFake";
pub const OWNER_CLASS: &str = "RustTaskbarOwner";

static ALLOW_REAL: AtomicBool = AtomicBool::new(false);

/// Let this process hide the REAL Windows taskbar (only the bar app and `rtb taskbar hold --real-taskbar`).
pub fn allow_real(yes: bool) {
    ALLOW_REAL.store(yes, Ordering::SeqCst);
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Real,
    /// Test windows: primary class = the name, secondary class = the name + "2".
    Fake(String),
}

impl Target {
    pub fn parse(s: &str) -> Res<Target> {
        if s.eq_ignore_ascii_case("real") {
            return Ok(Target::Real);
        }
        let c = s.strip_prefix("fake:").unwrap_or(s);
        Target::fake(c)
    }
    pub fn fake(class: &str) -> Res<Target> {
        if !class.starts_with(FAKE_PREFIX) || !class.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("a test class name must start with {FAKE_PREFIX} and use only letters, digits and _"));
        }
        Ok(Target::Fake(class.to_string()))
    }
    pub fn id(&self) -> String {
        match self {
            Target::Real => "real".into(),
            Target::Fake(c) => format!("fake:{c}"),
        }
    }
    pub fn is_real(&self) -> bool {
        matches!(self, Target::Real)
    }
    pub fn classes(&self) -> [String; 2] {
        match self {
            Target::Real => ["Shell_TrayWnd".into(), "Shell_SecondaryTrayWnd".into()],
            Target::Fake(c) => [c.clone(), format!("{c}2")],
        }
    }
    pub fn state_path(&self) -> PathBuf {
        let n = match self {
            Target::Real => "taskbar-real.json".to_string(),
            Target::Fake(c) => format!("taskbar-{c}.json"),
        };
        data_dir().join(n)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// state file

#[derive(Clone, Debug, Default)]
pub struct State {
    pub hidden: bool,
    pub owner_pid: u32,
    pub guard_pid: u32,
    /// (monitor rect, its work area) as they were before the first hide
    pub saved: Vec<(RECT, RECT)>,
    /// fake target only: the work areas we would have set (nothing is applied for a fake target)
    pub simulated: Vec<RECT>,
    /// the taskbar's auto-hide state (ABM_GETSTATE) before the first hide; put back on restore
    pub orig_abstate: Option<u32>,
    /// the session ended with the taskbar hidden: it was left auto-hidden for the next sign-in (no flash)
    pub kept: bool,
}

impl State {
    pub fn load(t: &Target) -> State {
        let Ok(s) = std::fs::read_to_string(t.state_path()) else { return State::default() };
        let Ok(v) = serde_json::from_str::<Value>(&s) else { return State::default() };
        let rects = |k: &str| -> Vec<RECT> { v[k].as_array().map(|a| a.iter().filter_map(rect_from_json).collect()).unwrap_or_default() };
        let saved = v["saved"]
            .as_array()
            .map(|a| a.iter().filter_map(|e| Some((rect_from_json(&e["monitor"])?, rect_from_json(&e["work"])?))).collect())
            .unwrap_or_default();
        State {
            hidden: v["hidden"].as_bool().unwrap_or(false),
            owner_pid: v["owner_pid"].as_u64().unwrap_or(0) as u32,
            guard_pid: v["guard_pid"].as_u64().unwrap_or(0) as u32,
            saved,
            simulated: rects("simulated"),
            orig_abstate: v["orig_abstate"].as_u64().map(|x| x as u32),
            kept: v["kept"].as_bool().unwrap_or(false),
        }
    }
    pub fn json(&self) -> Value {
        json!({
            "hidden": self.hidden, "owner_pid": self.owner_pid, "guard_pid": self.guard_pid,
            "saved": self.saved.iter().map(|(m, w)| json!({"monitor": rect_json(m), "work": rect_json(w)})).collect::<Vec<_>>(),
            "simulated": self.simulated.iter().map(rect_json).collect::<Vec<_>>(),
            "orig_abstate": self.orig_abstate, "kept": self.kept,
        })
    }
    pub fn save(&self, t: &Target) -> Res<()> {
        let mut v = self.json();
        v["target"] = json!(t.id());
        write_atomic(&t.state_path(), serde_json::to_string_pretty(&v).unwrap().as_bytes())
    }
}

/// One change of the state file at a time in this process.
static STATE_LOCK: Mutex<()> = Mutex::new(());

/// The state file under a lock: this process' threads, and the other processes that write it (bar, guard, rtb.exe).
struct StateLock {
    _here: std::sync::MutexGuard<'static, ()>,
    all: HANDLE,
}

impl Drop for StateLock {
    fn drop(&mut self) {
        if !self.all.is_invalid() {
            unsafe {
                let _ = windows::Win32::System::Threading::ReleaseMutex(self.all);
                let _ = CloseHandle(self.all);
            }
        }
    }
}

/// Waits at most 3 s for another process (one that hangs never stops a restore); a dead one gives the lock back.
fn state_lock() -> StateLock {
    use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    let here = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let place: String = data_dir().to_string_lossy().to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    let tail: String = place.chars().rev().take(180).collect::<Vec<_>>().into_iter().rev().collect();
    let name = wide(&format!(r"Local\RustTaskbarState-{tail}"));
    let mut all = HANDLE::default();
    unsafe {
        if let Ok(h) = CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
            let r = WaitForSingleObject(h, 3000);
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                all = h;
            } else {
                let _ = CloseHandle(h);
            }
        }
    }
    StateLock { _here: here, all }
}

pub fn set_guard_pid(t: &Target, pid: u32) {
    let _g = state_lock();
    let mut st = State::load(t);
    st.guard_pid = pid;
    let _ = st.save(t);
}

// ---------------------------------------------------------------------------------------------------------------
// windows of the target

/// Every top-level window of the target's two classes on this thread's desktop.
pub fn tray_windows(t: &Target) -> Vec<HWND> {
    let mut out = vec![];
    for c in t.classes() {
        let cw = wide(&c);
        let mut after: Option<HWND> = None;
        for _ in 0..64 {
            match unsafe { FindWindowExW(None, after, PCWSTR(cw.as_ptr()), PCWSTR::null()) } {
                Ok(h) if !h.is_invalid() => {
                    // the bar's own tray host also has the class Shell_TrayWnd: never hide or count it, from the
                    // bar itself or from rtb.exe / rtb-guard.exe
                    let mut pid = 0u32;
                    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                    if pid != std::process::id() && !is_bar_process(pid) {
                        out.push(h);
                    }
                    after = Some(h);
                }
                _ => break,
            }
        }
    }
    out
}

/// Is `pid` a running Rust Taskbar bar (its tray host must never be taken for Explorer's taskbar)?
fn is_bar_process(pid: u32) -> bool {
    let p = process_path(pid);
    std::path::Path::new(&p).file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("RustTaskbar.exe"))
}

/// An appbar call with a time limit. SHAppBarMessage goes to the topmost "Shell_TrayWnd" and waits for it; when
/// that window hangs, the caller (the bar's quit, the guard, `rtb restore-taskbar`) must not hang with it.
fn appbar_call(msg: u32, state: u32, tray: Option<HWND>) -> Option<u32> {
    appbar_msg(msg, tray.map(|h| h.0 as isize).unwrap_or(0), 0, 0, RECT::default(), state as isize).map(|x| x.0 as u32)
}

/// Any app bar message with the same time limit: the answer and the rectangle the shell gave back.
fn appbar_msg(msg: u32, hwnd: isize, callback: u32, edge: u32, rc: RECT, lparam: isize) -> Option<(usize, RECT)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use windows::Win32::UI::Shell::*;
        let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: HWND(hwnd as *mut _), uCallbackMessage: callback, uEdge: edge, rc, lParam: LPARAM(lparam) };
        let r = unsafe { SHAppBarMessage(msg, &mut d) };
        let _ = tx.send((r, d.rc));
    });
    rx.recv_timeout(Duration::from_secs(2)).ok()
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

fn win_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}

/// Show or hide without waiting on the window's thread (a hung Explorer never hangs the bar or the guard), then
/// wait up to `wait` for the change to show.
fn show_all(ws: &[HWND], show: bool, wait: Duration) {
    let cmd = if show { SW_SHOWNA } else { SW_HIDE };
    for &h in ws {
        if visible(h) != show {
            unsafe {
                let _ = ShowWindowAsync(h, cmd);
            }
        }
    }
    let t0 = Instant::now();
    while t0.elapsed() < wait && ws.iter().any(|&h| visible(h) != show && unsafe { IsWindow(Some(h)).as_bool() }) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn status(t: &Target) -> Value {
    let ws: Vec<Value> = tray_windows(t)
        .into_iter()
        .map(|h| json!({"hwnd": h.0 as isize, "class": class_name(h), "visible": visible(h), "rect": rect_json(&win_rect(h))}))
        .collect();
    let mons: Vec<Value> = monitors::list().iter().map(|m| json!({"rect": rect_json(&m.rect), "work": rect_json(&m.work)})).collect();
    json!({"target": t.id(), "state_file": t.state_path().display().to_string(), "state": State::load(t).json(), "windows": ws, "monitors": mons, "work_area_changes_real": t.is_real(), "autohide_state": appbar_state(t)})
}

// ---------------------------------------------------------------------------------------------------------------
// work areas

/// Work area of a monitor when the Windows taskbar `tray` sits on one of its edges (used to restore when no saved
/// value exists). A tray that is not on an edge of the monitor leaves the monitor rect.
pub fn work_from_tray(mon: &RECT, tray: &RECT) -> RECT {
    let mut w = *mon;
    if monitors::overlap(mon, tray) == 0 {
        return w;
    }
    let full_w = tray.left <= mon.left && tray.right >= mon.right;
    let full_h = tray.top <= mon.top && tray.bottom >= mon.bottom;
    if full_w && tray.bottom >= mon.bottom && tray.top > mon.top {
        w.bottom = tray.top;
    } else if full_w && tray.top <= mon.top && tray.bottom < mon.bottom {
        w.top = tray.bottom;
    } else if full_h && tray.left <= mon.left && tray.right < mon.right {
        w.left = tray.right;
    } else if full_h && tray.right >= mon.right && tray.left > mon.left {
        w.right = tray.left;
    }
    w
}

/// What a restore sets: per current monitor, the saved work area (same monitor rect), else the one the tray
/// windows imply. Only monitors whose work area differs are listed: (monitor, new work area).
pub fn restore_plan(saved: &[(RECT, RECT)], mons: &[(RECT, RECT)], trays: &[RECT]) -> Vec<(RECT, RECT)> {
    let mut out = vec![];
    for (mon, cur) in mons {
        let want = match saved.iter().find(|(m, _)| rect_eq(m, mon)) {
            Some((_, w)) => *w,
            None => {
                let tray = trays.iter().max_by_key(|t| monitors::overlap(mon, t)).filter(|t| monitors::overlap(mon, t) > 0);
                match tray {
                    Some(t) => work_from_tray(mon, t),
                    None => *cur,
                }
            }
        };
        if !rect_eq(&want, cur) {
            out.push((*mon, want));
        }
    }
    out
}

pub const ABS_AUTOHIDE: u32 = 1;
pub const ABS_ALWAYSONTOP: u32 = 2;
static FAKE_ABSTATE: AtomicU32 = AtomicU32::new(0);

/// The Windows taskbar's auto-hide state (a fake target keeps its own in memory: nothing real is read).
pub fn appbar_state(t: &Target) -> u32 {
    if !t.is_real() {
        return FAKE_ABSTATE.load(Ordering::SeqCst);
    }
    appbar_call(windows::Win32::UI::Shell::ABM_GETSTATE, 0, None).unwrap_or(0)
}

/// Set it (a fake target only records it).
pub fn set_appbar_state(t: &Target, state: u32) {
    if !t.is_real() {
        FAKE_ABSTATE.store(state, Ordering::SeqCst);
        return;
    }
    let tray = tray_windows(t).into_iter().find(|&h| class_name(h) == "Shell_TrayWnd");
    if appbar_call(windows::Win32::UI::Shell::ABM_SETSTATE, state, tray).is_none() {
        log("appbar: no answer in 2 s (the topmost Shell_TrayWnd hangs)");
    }
}

/// One strip to keep free: (monitor rectangle, its edge ABE_*, thickness in pixels). One per edge and monitor.
pub type Keep = (RECT, u32, i32);
/// The screen edges, numbered as the shell's app bars number them.
pub const ABE_LEFT: u32 = 0;
pub const ABE_TOP: u32 = 1;
pub const ABE_RIGHT: u32 = 2;
pub const ABE_BOTTOM: u32 = 3;

/// The strips kept free on each monitor, in "Reserve space" mode.
static RESERVE: Mutex<Vec<Keep>> = Mutex::new(vec![]);

/// Is `px` a sensible thickness for a strip on `edge` of `mon`?
fn fits(mon: &RECT, edge: u32, px: i32) -> bool {
    let room = if edge == ABE_LEFT || edge == ABE_RIGHT { mon.right - mon.left } else { mon.bottom - mon.top };
    px > 0 && px < room / 2
}

/// The work area of the monitor `mon` while the Windows taskbar is hidden: all of it, or all but the strips of the
/// bar on its edges.
pub fn work_for(mon: &RECT, reserve: &[Keep]) -> RECT {
    let mut w = *mon;
    for &(m, edge, px) in reserve {
        if !rect_eq(&m, mon) || !fits(mon, edge, px) {
            continue;
        }
        match edge {
            ABE_LEFT => w.left = mon.left + px,
            ABE_TOP => w.top = mon.top + px,
            ABE_RIGHT => w.right = mon.right - px,
            _ => w.bottom = mon.bottom - px,
        }
    }
    w
}

/// The bar's strips to keep free (empty: none, the floating islands). The work areas follow at once when they
/// changed (on the taskbar holder's thread).
pub fn set_reserve(v: Vec<Keep>) {
    let Ok(mut g) = RESERVE.lock() else { return };
    let same = g.len() == v.len() && g.iter().zip(&v).all(|(a, b)| rect_eq(&a.0, &b.0) && a.1 == b.1 && a.2 == b.2);
    if same {
        return;
    }
    *g = v;
    drop(g);
    // the holder applies it a moment later: many quick changes (a setting flipped again and again) make one work
    // area change, and our own changes never count against the limit of Explorer fights (Sajjad 2026-12-01: after
    // a few flips the full-width bar lost its strip: the 11th change in a minute was dropped)
    let h = OWNER_HWND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_RESERVE, WPARAM(0), LPARAM(0));
        }
    }
}

/// The strips asked for now (monitor, edge, pixels): the self-test checks them.
pub fn reserve_now() -> Vec<Keep> {
    RESERVE.lock().map(|g| g.clone()).unwrap_or_default()
}

/// Maximized windows on a monitor whose work area just changed take the new one at once (Windows itself leaves an
/// open maximized window where it was until it is maximized again): the same frame overhang, the new bottom.
fn refit_maximized(areas: &[RECT]) {
    if areas.is_empty() {
        return;
    }
    struct Ctx {
        areas: Vec<RECT>,
        fit: Vec<(HWND, RECT)>,
    }
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        unsafe {
            let c = &mut *(lp.0 as *mut Ctx);
            if !IsWindowVisible(h).as_bool() || !IsZoomed(h).as_bool() || IsIconic(h).as_bool() {
                return true.into();
            }
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_err() {
                return true.into();
            }
            // a window on another desktop, or one that fills the whole screen without a frame: left alone
            let mut cloaked = 0u32;
            let _ = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, windows::Win32::Graphics::Dwm::DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            let frameless = GetWindowLongPtrW(h, GWL_STYLE) as u32 & (WS_CAPTION.0 | WS_THICKFRAME.0) == 0;
            if cloaked != 0 || frameless {
                return true.into();
            }
            let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            if let Some(w) = c.areas.iter().find(|w| cx >= w.left && cx < w.right && cy >= w.top - 64 && cy < w.bottom + 400) {
                // the frame's overhang past the work area (0 for most modern apps, 7-8 px for classic frames)
                // (a side whose strip just came or went differs by more than a frame: it does not count)
                let o = [w.left - r.left, r.right - w.right, w.top - r.top].into_iter().filter(|d| (0..=16).contains(d)).min().unwrap_or(0);
                let want = RECT { left: w.left - o, top: w.top - o, right: w.right + o, bottom: w.bottom + o };
                if want != r {
                    c.fit.push((h, want));
                }
            }
            true.into()
        }
    }
    let mut c = Ctx { areas: areas.to_vec(), fit: vec![] };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut c as *mut Ctx as isize));
        for (h, r) in &c.fit {
            let _ = SetWindowPos(*h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }
    if !c.fit.is_empty() {
        log(&format!("work area: {} maximized window(s) fitted to it", c.fit.len()));
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn is_recent_ms(last: u64, now: u64, window: u64) -> bool {
    last != 0 && now >= last && now.saturating_sub(last) <= window
}

/// Real Windows PIDs are multiples of 4 well below 0x4000_0000; NTSTATUS error codes like 0xC0000142
/// (STATUS_DLL_INIT_FAILED) or STILL_ACTIVE (259) are never valid guard PIDs.
pub fn valid_guard_pid(code: u32) -> bool {
    code >= 4 && code < 0x4000_0000 && code != 259
}

static LAST_SELF_WORKAREA_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SELF_ANNOUNCE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Mark that we are about to broadcast TaskbarCreated ourselves (from `tray::announce`), so `owner_proc`
/// ignores our own broadcast instead of re-running `hide()` and deadlocking on `SHAppBarMessage`.
pub fn mark_self_announce() {
    SELF_ANNOUNCE_MS.store(now_ms(), Ordering::SeqCst);
}

fn set_work_area(r: &RECT) -> Res<()> {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_SETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    LAST_SELF_WORKAREA_MS.store(now_ms(), Ordering::SeqCst);
    let mut rr = *r;
    unsafe {
        SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut rr as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).map_err(|e| format!("SPI_SETWORKAREA: {}", e.message()))?;
        // the apps hear of it without this thread waiting for each of them (one that hangs held it for seconds)
        let _ = SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(SPI_SETWORKAREA.0 as usize), LPARAM(0));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// the reserved strip as an app bar
//
// A work area written with SPI_SETWORKAREA does not hold when it leaves room the shell knows nothing of: Explorer
// works the work area out again from its own list (the taskbar, the app bars) and writes that back. On Sajjad's
// desktop (0.4.17, guard.log 2026-12-01) the strip of "Reserve space" was put back ten times in fourteen seconds,
// each time undone within a second or two, until the limit of fights stopped it: the maximized app stayed under the
// islands. So the strip is registered the way Windows means it: an app bar on the screen's bottom edge (ABM_NEW,
// ABM_QUERYPOS, ABM_SETPOS). Explorer then counts it itself, keeps the work area, and moves maximized windows.
// One hidden window per monitor stands for the strip; when the bar ends in any way its windows go, and the shell
// drops their app bars.

const STRIP_CLASS: &str = "RustTaskbarStrip";
/// the shell's notices to a strip's window (wParam = ABN_*)
const WM_STRIP: u32 = WM_APP + 3;
const ABM_NEW: u32 = 0;
const ABM_REMOVE: u32 = 1;
const ABM_QUERYPOS: u32 = 2;
const ABM_SETPOS: u32 = 3;
const ABN_POSCHANGED: usize = 1;

struct Strip {
    mon: RECT,
    edge: u32,
    px: i32,
    hwnd: isize,
    /// the shell took it (ABM_NEW answered yes)
    registered: bool,
    /// the place last given to the shell
    rc: RECT,
}

static STRIPS: Mutex<Vec<Strip>> = Mutex::new(vec![]);

/// The place of a strip of `px` on the edge `edge` of `mon`, inside what the shell offered (`offered`: its answer to
/// ABM_QUERYPOS, moved inward when something else already holds the edge; None: no answer).
pub fn strip_rect(mon: &RECT, edge: u32, px: i32, offered: Option<RECT>) -> RECT {
    if edge == ABE_TOP {
        let mut rc = RECT { left: mon.left, top: mon.top, right: mon.right, bottom: mon.top + px };
        if let Some(o) = offered {
            if o.top >= mon.top && o.top + px <= mon.top + (mon.bottom - mon.top) / 2 {
                rc.top = o.top;
                rc.bottom = o.top + px;
            }
        }
        return rc;
    }
    if edge == ABE_LEFT || edge == ABE_RIGHT {
        let left = edge == ABE_LEFT;
        let mut rc = RECT { left: if left { mon.left } else { mon.right - px }, top: mon.top, right: if left { mon.left + px } else { mon.right }, bottom: mon.bottom };
        if let Some(o) = offered {
            let mid = mon.left + (mon.right - mon.left) / 2;
            if left && o.left >= mon.left && o.left + px <= mid {
                (rc.left, rc.right) = (o.left, o.left + px);
            } else if !left && o.right <= mon.right && o.right - px >= mid {
                (rc.left, rc.right) = (o.right - px, o.right);
            }
            // the shell shortens a side strip past the strips above and below it
            if o.top >= mon.top && o.bottom <= mon.bottom && o.bottom > o.top {
                (rc.top, rc.bottom) = (o.top, o.bottom);
            }
        }
        return rc;
    }
    let mut rc = RECT { left: mon.left, top: mon.bottom - px, right: mon.right, bottom: mon.bottom };
    if let Some(o) = offered {
        // only an answer that still lies on this monitor's bottom part counts
        if o.bottom <= mon.bottom && o.bottom - px >= mon.top + (mon.bottom - mon.top) / 2 {
            rc.bottom = o.bottom;
            rc.top = o.bottom - px;
        }
    }
    rc
}

unsafe extern "system" fn strip_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_STRIP {
            if wp.0 == ABN_POSCHANGED {
                // the taskbar or another app bar moved: the strip asks for its place again once that settles
                let o = OWNER_HWND.load(Ordering::SeqCst);
                if o != 0 {
                    let _ = PostMessageW(Some(HWND(o as *mut _)), WM_RESERVE, WPARAM(1), LPARAM(0));
                }
            }
            return LRESULT(0);
        }
        if m == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        DefWindowProcW(h, m, wp, lp)
    }
}

const WM_WTSSESSION_CHANGE_MSG: u32 = 0x02B1;
const WTS_SESSION_UNLOCK_CODE: usize = 0x8;
const WM_POWERBROADCAST_MSG: u32 = 0x0218;
const PBT_APMRESUMESUSPEND_CODE: usize = 0x7;
const PBT_APMRESUMEAUTOMATIC_CODE: usize = 0x12;

/// Register or unregister WTS session unlock notifications on `hwnd` (loaded dynamically from wtsapi32.dll).
pub fn wts_notify(hwnd: HWND, register: bool) {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    type RegFn = unsafe extern "system" fn(HWND, u32) -> i32;
    type UnregFn = unsafe extern "system" fn(HWND) -> i32;
    static LIB: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    let h = *LIB.get_or_init(|| unsafe { LoadLibraryW(windows::core::w!("wtsapi32.dll")).map(|m| m.0 as isize).unwrap_or(0) });
    if h == 0 {
        return;
    }
    let m = windows::Win32::Foundation::HMODULE(h as *mut _);
    unsafe {
        if register {
            if let Some(p) = GetProcAddress(m, windows::core::s!("WTSRegisterSessionNotification")) {
                let f: RegFn = std::mem::transmute(p);
                let _ = f(hwnd, 0);
            }
        } else if let Some(p) = GetProcAddress(m, windows::core::s!("WTSUnRegisterSessionNotification")) {
            let f: UnregFn = std::mem::transmute(p);
            let _ = f(hwnd);
        }
    }
}

/// A strip's window lives on a thread of its own that only answers messages: the shell sends some to it while the
/// taskbar holder waits for the shell (the two waited for each other until the time limit).
fn strip_window() -> Option<isize> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let made = strip_window_here();
        let _ = tx.send(made);
        if made.is_some() {
            let mut msg = MSG::default();
            unsafe {
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    DispatchMessageW(&msg);
                }
            }
        }
    });
    rx.recv_timeout(Duration::from_secs(2)).ok().flatten()
}

fn strip_window_here() -> Option<isize> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    unsafe {
        let inst = GetModuleHandleW(None).ok()?;
        let cls = wide(STRIP_CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(strip_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), ..Default::default() };
        RegisterClassW(&wc);
        let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT, PCWSTR(cls.as_ptr()), PCWSTR(cls.as_ptr()), WS_POPUP, 0, 0, 1, 1, None, None, Some(inst.into()), None).ok()?;
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
        Some(h.0 as isize)
    }
}

fn strip_drop(s: &Strip) {
    if s.registered {
        let _ = appbar_msg(ABM_REMOVE, s.hwnd, 0, 0, RECT::default(), 0);
    }
    // its own thread destroys it and ends
    unsafe {
        let _ = PostMessageW(Some(HWND(s.hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// The strips the shell holds as app bars follow `reserve` (real taskbar only): new ones are registered, changed
/// ones moved, the others removed. Returns the monitors whose strip the shell holds now.
fn strips_sync(reserve: &[Keep]) -> Vec<RECT> {
    let Ok(mut g) = STRIPS.lock() else { return vec![] };
    let live_mons: Vec<RECT> = monitors::list().into_iter().map(|m| m.rect).collect();
    let wanted = |m: &RECT, edge: u32| {
        live_mons.iter().any(|lm| rect_eq(lm, m)).then(|| {
            reserve.iter().find(|(r, e, px)| rect_eq(r, m) && *e == edge && fits(r, *e, *px)).map(|x| x.2)
        }).flatten()
    };
    let mut i = 0;
    while i < g.len() {
        if wanted(&g[i].mon, g[i].edge).is_none() {
            let s = g.remove(i);
            strip_drop(&s);
            log(&format!("work area: the strip on monitor {} given back to the shell", rect_json(&s.mon)));
        } else {
            i += 1;
        }
    }
    for (mon, edge, _) in reserve {
        let edge = *edge;
        let Some(px) = wanted(mon, edge) else { continue };
        if !g.iter().any(|s| rect_eq(&s.mon, mon) && s.edge == edge) {
            let Some(hwnd) = strip_window() else { continue };
            g.push(Strip { mon: *mon, edge, px: 0, hwnd, registered: false, rc: RECT::default() });
        }
        let Some(s) = g.iter_mut().find(|s| rect_eq(&s.mon, mon) && s.edge == edge) else { continue };
        if !s.registered {
            s.registered = appbar_msg(ABM_NEW, s.hwnd, WM_STRIP, 0, RECT::default(), 0).is_some_and(|r| r.0 != 0);
            if !s.registered {
                log("work area: the shell did not take the strip as an app bar (ABM_NEW)");
                continue;
            }
        }
        let ask = strip_rect(mon, edge, px, None);
        let offered = appbar_msg(ABM_QUERYPOS, s.hwnd, 0, edge, ask, 0).map(|r| r.1);
        let rc = strip_rect(mon, edge, px, offered);
        if s.px != px || !rect_eq(&s.rc, &rc) {
            let _ = appbar_msg(ABM_SETPOS, s.hwnd, 0, edge, rc, 0);
            unsafe {
                let _ = SetWindowPos(HWND(s.hwnd as *mut _), None, rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
            }
            s.px = px;
            s.rc = rc;
            log(&format!("work area: strip of {px} px registered as an app bar at {}", rect_json(&rc)));
        }
    }
    g.iter().filter(|s| s.registered).map(|s| s.mon).collect()
}

/// Every strip given back to the shell (before a restore; nothing to do in a process that holds none).
fn strips_remove_all() {
    let Ok(mut g) = STRIPS.lock() else { return };
    for s in g.drain(..) {
        strip_drop(&s);
    }
}

/// Explorer started again: its new taskbar knows none of our app bars. The windows go; the next apply registers new.
fn strips_forget() {
    let Ok(mut g) = STRIPS.lock() else { return };
    for s in g.drain(..) {
        strip_drop(&Strip { registered: false, ..s });
    }
}

/// Make every monitor's work area the whole monitor, or all but the bar's strip (real target), or record it (fake
/// target). A strip is an app bar of ours, so the shell itself keeps that work area; written directly only where
/// the shell's own value differs (no strip: the whole monitor; a strip the shell did not take: the old way).
/// Returns the work areas that changed.
pub fn apply_full_work_area(t: &Target, st: &mut State) -> Vec<RECT> {
    let reserve = RESERVE.lock().map(|g| g.clone()).unwrap_or_default();
    let mut changed = vec![];
    let before: Vec<(RECT, RECT)> = if t.is_real() { monitors::list().iter().map(|m| (m.rect, m.work)).collect() } else { vec![] };
    // Try registering a real 0-alpha layered click-through AppBar first so Explorer itself maintains the work area.
    // Self-verify within 260 ms: if this Windows 11 build still ignores the AppBar while Explorer's taskbar auto-hides,
    // remove the AppBar immediately (zero ABN_POSCHANGED loop) and fall back to rate-limited SPI_SETWORKAREA.
    let mut held: Vec<RECT> = if t.is_real() && !reserve.is_empty() { strips_sync(&reserve) } else { strips_remove_all(); vec![] };
    if !held.is_empty() {
        let t0 = Instant::now();
        let mut honored = false;
        while t0.elapsed() < Duration::from_millis(260) {
            if monitors::list().iter().all(|m| {
                if !held.iter().any(|h| rect_eq(h, &m.rect)) {
                    return true;
                }
                let want = work_for(&m.rect, &reserve);
                rect_eq(&m.work, &want)
            }) {
                honored = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !honored {
            log("work area: shell ignored the visible app bar; removing it and using direct work area");
            strips_remove_all();
            held.clear();
        }
    }
    for m in monitors::list() {
        let want = work_for(&m.rect, &reserve);
        if t.is_real() {
            let was = before.iter().find(|b| rect_eq(&b.0, &m.rect)).map(|b| b.1);
            let by_shell = held.iter().any(|h| rect_eq(h, &m.rect)) && rect_eq(&m.work, &want);
            if by_shell || rect_eq(&m.work, &want) {
                // the shell's own value (with our app bar in it): never written over
                if was.is_some_and(|w| !rect_eq(&w, &m.work)) {
                    changed.push(m.work);
                }
                continue;
            }
            if held.iter().any(|h| rect_eq(h, &m.rect)) {
                log("work area: the shell holds the strip's app bar but did not change the work area; written directly");
            }
            if set_work_area(&want).is_ok() {
                changed.push(want);
            }
        } else if !st.simulated.iter().any(|r| rect_eq(r, &want)) {
            // a fake taskbar only records it (the strip of another reserve replaces the old record)
            st.simulated.retain(|r| !(r.left == want.left && r.top == want.top && r.right == want.right));
            st.simulated.push(want);
            changed.push(want);
        }
    }
    changed
}

// ---------------------------------------------------------------------------------------------------------------
// hide / restore

pub fn hide(t: &Target, owner_pid: u32) -> Res<Value> {
    hide_now(t, owner_pid)
}

/// Explorer's taskbar the last `hide` met (0: none yet).
static KNOWN_TRAY: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// How often Explorer came (again) while the bar runs: the bar reads its apps and missing icons again then.
static SHELL_CAME: AtomicU32 = AtomicU32::new(0);

pub fn shell_came() -> u32 {
    SHELL_CAME.load(Ordering::SeqCst)
}

/// Has Explorer made its taskbar yet (this session's sign-in)?
pub fn explorer_here() -> bool {
    shell_tray(&Target::Real) != 0
}

fn shell_tray(t: &Target) -> isize {
    tray_windows(t).into_iter().find(|&h| class_name(h) == t.classes()[0]).map(|h| h.0 as isize).unwrap_or(0)
}

fn hide_now(t: &Target, owner_pid: u32) -> Res<Value> {
    if t.is_real() && !ALLOW_REAL.load(Ordering::SeqCst) {
        return Err("hiding the real Windows taskbar needs the explicit --real-taskbar flag".into());
    }
    let _g = state_lock();
    let mut st = State::load(t);
    // started by the sign-in task the bar may be here before Explorer: then there is no taskbar to ask, and what
    // Windows would answer now is not the user's setting. TaskbarCreated brings us here again
    let shell = shell_tray(t) != 0;
    KNOWN_TRAY.store(shell_tray(t), Ordering::SeqCst);
    if !st.hidden {
        // without saved work areas a restore works them out from where the taskbar is
        st.saved = if shell { monitors::list().iter().map(|m| (m.rect, m.work)).collect() } else { vec![] };
        st.simulated.clear();
    }
    // an old state that never got back (see restore) is still the true original
    if st.orig_abstate.is_none() && shell {
        st.orig_abstate = Some(appbar_state(t));
    }
    if st.kept {
        log("hide: the taskbar was kept auto-hidden since the last session (no flash at sign-in)");
    }
    st.kept = false;
    st.hidden = true;
    st.owner_pid = owner_pid;
    st.save(t)?; // write-ahead: the guard can always undo what follows
    if !shell {
        log("hide: no Explorer yet; its taskbar goes as soon as it is made");
        return Ok(json!({"target": t.id(), "hidden_windows": 0, "waiting_for_explorer": true}));
    }
    let ws = tray_windows(t);
    show_all(&ws, false, Duration::from_millis(300));
    // windows run under our bar: Explorer frees its strip only while its taskbar auto-hides (FEATURES.md);
    // a plain SPI_SETWORKAREA is undone by Explorer at once (real run 2026-11-27)
    set_appbar_state(t, ABS_AUTOHIDE | (st.orig_abstate.unwrap_or(0) & ABS_ALWAYSONTOP));
    show_all(&ws, false, Duration::from_millis(300));
    let changed = apply_full_work_area(t, &mut st);
    st.save(t)?;
    Ok(json!({"target": t.id(), "hidden_windows": ws.len(), "work_areas_set": changed.iter().map(rect_json).collect::<Vec<_>>(), "simulated": !t.is_real()}))
}

/// Bring the taskbar back. Safe to run any time: with nothing hidden it changes nothing. `dry` only reports.
pub fn restore(t: &Target, dry: bool) -> Res<Value> {
    let _g = state_lock();
    let mut st = State::load(t);
    let ws = tray_windows(t);
    let to_show: Vec<HWND> = ws.iter().copied().filter(|&h| !visible(h)).collect();
    let mons: Vec<(RECT, RECT)> = monitors::list().iter().map(|m| (m.rect, m.work)).collect();
    let trays: Vec<RECT> = ws.iter().map(|&h| win_rect(h)).collect();
    // work areas are put back only when we changed them (state says hidden); a plain restore with nothing hidden
    // never writes a work area
    let plan = if st.hidden && t.is_real() { restore_plan(&st.saved, &mons, &trays) } else { vec![] };
    let report = json!({
        "target": t.id(), "dry_run": dry, "was_hidden": st.hidden, "windows_to_show": to_show.len(),
        "work_areas": plan.iter().map(|(m, w)| json!({"monitor": rect_json(m), "work": rect_json(w)})).collect::<Vec<_>>(),
        "simulated_cleared": st.simulated.len(),
    });
    if dry {
        return Ok(report);
    }
    let shown_hidden = show_hidden_windows();
    if t.is_real() {
        crate::quick::restore_energy_saver();
    }
    // our strips' app bars go first: the shell then counts only its own taskbar again
    strips_remove_all();
    // the taskbar first (nothing can block it), then its auto-hide state
    show_all(&to_show, true, Duration::from_millis(500));
    let mut abstate_back = true;
    if let Some(orig) = st.orig_abstate {
        set_appbar_state(t, orig);
        // checked: when the call did not arrive, the old state stays on record for the next restore
        abstate_back = !t.is_real() || appbar_state(t) & ABS_AUTOHIDE == orig & ABS_AUTOHIDE;
    }
    let mut errs = vec![];
    // where Windows' taskbar stands now that it shows again (a hidden one may have reported an old place, and a
    // monitor plugged in meanwhile has no saved work area)
    let plan = if st.hidden && t.is_real() {
        let mons: Vec<(RECT, RECT)> = monitors::list().iter().map(|m| (m.rect, m.work)).collect();
        let trays: Vec<RECT> = tray_windows(t).iter().map(|&h| win_rect(h)).collect();
        restore_plan(&st.saved, &mons, &trays)
    } else {
        plan
    };
    for (_, w) in &plan {
        if let Err(e) = set_work_area(w) {
            errs.push(e);
        }
    }
    st.hidden = false;
    st.kept = false;
    if abstate_back {
        st.orig_abstate = None;
    }
    st.simulated.clear();
    st.save(t)?;
    let mut r = report;
    r["shown_now"] = json!(to_show.iter().filter(|&&h| visible(h)).count());
    r["workspace_windows_shown"] = json!(shown_hidden);
    r["errors"] = json!(errs);
    Ok(r)
}

/// The session ends (sign-out, restart, shutdown) with the taskbar hidden: leave it hidden and auto-hiding, so the
/// next sign-in never shows it (see the rules at the top). Windows hidden by workspaces still come back. Returns
/// whether it was kept.
pub fn keep_for_next_session(t: &Target) -> bool {
    let _g = state_lock();
    let mut st = State::load(t);
    let _ = show_hidden_windows();
    if !st.hidden {
        return false;
    }
    st.kept = true;
    st.save(t).is_ok()
}

/// WM_ENDSESSION's lParam says only this program is asked to close (an installer through the Restart Manager), not
/// the session: that is a normal quit, which brings the Windows taskbar back.
pub fn closes_only_us(lparam: isize, shutting_down: bool) -> bool {
    const ENDSESSION_CLOSEAPP: u32 = 1;
    lparam as u32 & ENDSESSION_CLOSEAPP != 0 && !shutting_down
}

/// Is the session ending right now (sign-out, restart, shutdown)?
pub fn session_ending() -> bool {
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

/// Mark that Windows is signing out / restarting / shutting down so neither WM_CLOSE nor shutdown cleanup
/// restores Explorer's taskbar (keeps it auto-hidden for zero-flash next sign-in).
pub fn mark_session_ending() {
    QUITTING.store(true, Ordering::SeqCst);
    if !SESSION_KEPT.swap(true, Ordering::SeqCst) {
        if let Some(t) = owner_target() {
            let kept = keep_for_next_session(&t);
            log(&format!("owner: session end marked by bar, taskbar kept hidden: {kept}"));
        }
    }
}

/// Undo a hide whose bar is not running (the off switch in the Settings-only window, after a session that kept the
/// taskbar hidden but whose next bar never started). A running bar's hide is left alone. Returns whether it restored.
pub fn restore_if_orphaned(t: &Target) -> bool {
    let st = State::load(t);
    if !st.hidden || (st.owner_pid != 0 && process_alive(st.owner_pid) && (st.owner_pid == std::process::id() || is_bar_process(st.owner_pid))) {
        return false;
    }
    match restore(t, false) {
        Ok(_) => {
            log("restored a taskbar left hidden by an earlier session (no bar running)");
            true
        }
        Err(e) => {
            log(&format!("restore of an orphaned hide failed: {e}"));
            false
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// windows hidden by workspaces: written down, so the guard / restore-taskbar / a clean quit show them again

fn hidden_path() -> PathBuf {
    data_dir().join("hidden-windows.json")
}

/// Remember the windows the bar hid (other workspaces). An empty list removes the file's content.
pub fn save_hidden_windows(hs: &[isize]) {
    let _ = write_atomic(&hidden_path(), json!(hs).to_string().as_bytes());
}

/// Show every window the bar hid, then forget them. Returns how many were shown.
pub fn show_hidden_windows() -> usize {
    let Ok(s) = std::fs::read_to_string(hidden_path()) else { return 0 };
    let hs: Vec<isize> = serde_json::from_str::<Value>(&s).ok().and_then(|v| v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64().map(|n| n as isize)).collect())).unwrap_or_default();
    let mut n = 0;
    for h in hs {
        let hw = HWND(h as *mut _);
        unsafe {
            if IsWindow(Some(hw)).as_bool() && !IsWindowVisible(hw).as_bool() {
                let _ = ShowWindowAsync(hw, SW_SHOWNA);
                n += 1;
            }
        }
    }
    save_hidden_windows(&[]);
    n
}

pub fn process_alive(pid: u32) -> bool {
    use windows::Win32::System::Threading::*;
    if pid == 0 {
        return false;
    }
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return false };
        let alive = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(h);
        alive
    }
}

pub fn log(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("guard.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = writeln!(f, "{t} pid={} {line}", std::process::id());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// guard process

/// rtb-guard.exe next to this exe.
pub fn guard_exe() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.with_file_name("rtb-guard.exe");
    p.is_file().then_some(p)
}

fn spawn(cmd: &str, flags: windows::Win32::System::Threading::PROCESS_CREATION_FLAGS) -> Res<windows::Win32::System::Threading::PROCESS_INFORMATION> {
    use windows::Win32::System::Threading::*;
    let mut cw = wide(cmd);
    let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    unsafe { CreateProcessW(None, Some(windows::core::PWSTR(cw.as_mut_ptr())), None, None, false, flags, None, PCWSTR::null(), &si, &mut pi) }
        .map_err(|e| e.message())?;
    Ok(pi)
}

/// Start a guard for `owner_pid`, detached from our process tree: a middle `rtb-guard --detach` starts the real
/// guard and exits with its PID as the exit code. Returns the guard's PID.
pub fn spawn_guard(t: &Target, owner_pid: u32) -> Res<u32> {
    use windows::Win32::System::Threading::*;
    let exe = guard_exe().ok_or("rtb-guard.exe is missing next to this program")?;
    // a folder that ends in "\" would turn the closing quote into \" and break the command line
    let data = data_dir().display().to_string();
    let data = data.trim_end_matches('\\');
    let cmd = format!("\"{}\" --detach --owner {owner_pid} --target {} --data \"{data}\"", exe.display(), t.id());
    let pi = spawn(&cmd, CREATE_NO_WINDOW)?;
    unsafe {
        let _ = CloseHandle(pi.hThread);
        let w = WaitForSingleObject(pi.hProcess, 5000);
        let mut code = 0u32;
        let _ = GetExitCodeProcess(pi.hProcess, &mut code);
        let _ = CloseHandle(pi.hProcess);
        if w != WAIT_OBJECT_0 || !valid_guard_pid(code) || !process_alive(code) {
            return Err(format!("the guard did not start (exit {code:#x})"));
        }
        Ok(code)
    }
}

/// For `rtb-guard --detach`: start the real guard (breaking away from a job when allowed) and return its PID.
pub fn spawn_guard_child(args: &str) -> Res<u32> {
    use windows::Win32::System::Threading::*;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let cmd = format!("\"{}\" {args}", exe.display());
    let pi = spawn(&cmd, CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| spawn(&cmd, CREATE_NO_WINDOW))?;
    unsafe {
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    Ok(pi.dwProcessId)
}

fn relaunch_path() -> PathBuf {
    data_dir().join("relaunch.txt")
}

fn restarts_path() -> PathBuf {
    data_dir().join("restarts.txt")
}

/// The bar's own command line, kept for its guard: after a crash the guard starts the bar again with it (Smooth's
/// watchdog does the same). Written by the bar at its start, for the taskbar it holds.
pub fn set_relaunch(t: &Target, cmd: &str) {
    let _ = std::fs::write(relaunch_path(), format!("{}\n{}", t.id(), cmd.trim()));
}

/// Did a process end by a crash? A Rust panic (101), abort() (3), or a Windows exception (0xC...: access violation,
/// stack overrun, fail fast). A clean quit (0), End task in Task Manager (1) and Ctrl+C (0xC000013A) are not.
pub fn is_crash_code(code: u32) -> bool {
    code == 101 || code == 3 || (code >= 0xC000_0000 && code != 0xC000_013A)
}

/// At most 3 starts after a crash in 10 minutes: a bar that crashes at once does not run in a circle. `times`: the
/// earlier ones (seconds); gives the list to keep, with `now` in it, or None when this one is not allowed.
pub fn restart_allowed(times: &[u64], now: u64) -> Option<Vec<u64>> {
    let mut recent: Vec<u64> = times.iter().copied().filter(|&t| t <= now && now - t < 600).collect();
    if recent.len() >= 3 {
        return None;
    }
    recent.push(now);
    Some(recent)
}

/// After a crash: the bar starts again with the command line it left (when it held this same taskbar).
fn relaunch_after_crash(t: &Target, code: u32) {
    let Ok(txt) = std::fs::read_to_string(relaunch_path()) else { return log("crash: no command line kept, the bar is not started again") };
    let Some((id, cmd)) = txt.split_once('\n') else { return };
    if id.trim() != t.id() || cmd.trim().is_empty() {
        return log("crash: the kept command line is for another taskbar");
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let earlier: Vec<u64> = std::fs::read_to_string(restarts_path()).unwrap_or_default().split_whitespace().filter_map(|x| x.parse().ok()).collect();
    let Some(keep) = restart_allowed(&earlier, now) else { return log(&format!("crash {code:#x}: 3 starts in 10 minutes already, the bar stays off")) };
    let _ = std::fs::write(restarts_path(), keep.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" "));
    use windows::Win32::System::Threading::*;
    match spawn(cmd.trim(), CREATE_BREAKAWAY_FROM_JOB).or_else(|_| spawn(cmd.trim(), PROCESS_CREATION_FLAGS(0))) {
        Ok(pi) => {
            unsafe {
                let _ = CloseHandle(pi.hThread);
                let _ = CloseHandle(pi.hProcess);
            }
            log(&format!("crash {code:#x}: the bar started again (pid {})", pi.dwProcessId));
        }
        Err(e) => log(&format!("crash {code:#x}: the bar could not start again: {e}")),
    }
}

/// The guard's whole job: wait for the owner to end, then restore when the state says hidden; after a crash the bar
/// starts again.
pub fn guard_main(t: &Target, owner_pid: u32) {
    use windows::Win32::System::Threading::*;
    log(&format!("guard started for owner {owner_pid} target {}", t.id()));
    let mut code = 0u32;
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, owner_pid) {
            WaitForSingleObject(h, INFINITE);
            let _ = GetExitCodeProcess(h, &mut code);
            let _ = CloseHandle(h);
        }
    }
    let st = State::load(t);
    let shown = show_hidden_windows();
    if t.is_real() {
        crate::quick::restore_energy_saver();
    }
    if shown > 0 {
        log(&format!("owner {owner_pid} ended: showed {shown} windows hidden by workspaces"));
    }
    if st.hidden && (st.kept || session_ending()) {
        // the session ends: the taskbar stays hidden for the next sign-in (no flash); the next bar takes it over
        let _ = keep_for_next_session(t);
        log(&format!("owner {owner_pid} ended with the session: taskbar kept hidden for the next sign-in"));
    } else if st.hidden && (st.owner_pid == owner_pid || !process_alive(st.owner_pid)) {
        match restore(t, false) {
            Ok(r) => log(&format!("owner {owner_pid} ended: restored {r}")),
            Err(e) => log(&format!("owner {owner_pid} ended: restore FAILED {e}")),
        }
    } else {
        log(&format!("owner {owner_pid} ended: nothing to restore"));
    }
    if is_crash_code(code) && !session_ending() {
        relaunch_after_crash(t, code);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// owner: keeps the taskbar hidden while it runs

const WM_GUARD_DIED: u32 = WM_APP + 1;
/// the bar asked for another strip (set_reserve)
const WM_RESERVE: u32 = WM_APP + 2;
const T_POLL: usize = 1;
const T_REHIDE: usize = 2;
const T_WORKAREA: usize = 3;
const T_RESERVE: usize = 4;

static OWNER_TARGET: Mutex<Option<Target>> = Mutex::new(None);
static MSG_TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static QUITTING: AtomicBool = AtomicBool::new(false);
/// the session ended: the taskbar was left hidden on purpose, a later WM_CLOSE must not show it
static SESSION_KEPT: AtomicBool = AtomicBool::new(false);
static GUARD_ON: AtomicBool = AtomicBool::new(true);
static OWNER_HWND: AtomicIsize = AtomicIsize::new(0);
static REHIDES: AtomicU32 = AtomicU32::new(0);
static WORKAREA_FIXES: Mutex<Vec<Instant>> = Mutex::new(vec![]);
static GUARD_RESPAWNS: Mutex<Vec<Instant>> = Mutex::new(vec![]);

fn owner_target() -> Option<Target> {
    OWNER_TARGET.lock().ok()?.clone()
}

fn start_guard_watch(t: &Target) {
    if !GUARD_ON.load(Ordering::SeqCst) || QUITTING.load(Ordering::SeqCst) || SESSION_KEPT.load(Ordering::SeqCst) || session_ending() {
        return;
    }
    match spawn_guard(t, std::process::id()) {
        Ok(pid) => {
            set_guard_pid(t, pid);
            log(&format!("owner: guard {pid} running"));
            std::thread::spawn(move || {
                use windows::Win32::System::Threading::*;
                unsafe {
                    if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                        WaitForSingleObject(h, INFINITE);
                        let _ = CloseHandle(h);
                    }
                    let hw = HWND(OWNER_HWND.load(Ordering::SeqCst) as *mut _);
                    let _ = PostMessageW(Some(hw), WM_GUARD_DIED, WPARAM(pid as usize), LPARAM(0));
                }
            });
        }
        Err(e) => log(&format!("owner: guard failed to start: {e}")),
    }
}

fn rehide(t: &Target) {
    let ws = tray_windows(t);
    if ws.iter().any(|&h| visible(h)) {
        REHIDES.fetch_add(1, Ordering::SeqCst);
        show_all(&ws, false, Duration::from_millis(100));
    }
}

/// Windows 11 sometimes puts the whole monitor back as the work area without a message we receive (0.4.18 on
/// Sajjad's PC). Every 2 s (backing off to 15 s if Explorer keeps reverting), a cheap compare; a difference goes
/// through fix_work_area (at most 10 writes a minute) so a fight with Explorer never turns into a 2 s flicker loop.
fn work_check(t: &Target) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if !t.is_real() {
        return;
    }
    let recent_fixes = WORKAREA_FIXES.lock().map(|mut v| {
        v.retain(|t0| t0.elapsed() < Duration::from_secs(60));
        v.len()
    }).unwrap_or(0);
    let interval = if recent_fixes >= 4 { Duration::from_secs(15) } else { Duration::from_secs(2) };
    let Ok(mut l) = LAST.lock() else { return };
    if l.is_some_and(|t0| t0.elapsed() < interval) {
        return;
    }
    *l = Some(Instant::now());
    drop(l);
    let reserve = RESERVE.lock().map(|g| g.clone()).unwrap_or_default();
    if monitors::list().iter().any(|m| !rect_eq(&m.work, &work_for(&m.rect, &reserve))) {
        static SAID: Mutex<Option<Instant>> = Mutex::new(None);
        if let Ok(mut s) = SAID.lock() {
            if s.is_none_or(|t0| t0.elapsed() > Duration::from_secs(60)) {
                *s = Some(Instant::now());
                log("work area: changed from outside; put back (logged once a minute)");
            }
        }
        fix_work_area(t);
    }
}

/// Explorer may put its work area back (display change, Explorer restart). Put ours back, at most 10 times a
/// minute, so a fight with Explorer can never become a busy loop.
fn fix_work_area(t: &Target) {
    let Ok(mut v) = WORKAREA_FIXES.lock() else { return };
    v.retain(|t0| t0.elapsed() < Duration::from_secs(60));
    if v.len() >= 10 {
        return;
    }
    let mut st = State::load(t);
    if !st.hidden {
        return;
    }
    let changed = apply_full_work_area(t, &mut st);
    if !changed.is_empty() {
        v.push(Instant::now());
        let _ = st.save(t);
        if t.is_real() {
            refit_maximized(&changed);
        }
    }
}

/// The bar's own strip changed: applied once its changes settle, never counted as a fight with Explorer.
fn apply_reserve(t: &Target) {
    let mut st = State::load(t);
    if !st.hidden {
        return;
    }
    let changed = apply_full_work_area(t, &mut st);
    if !changed.is_empty() {
        let _ = st.save(t);
        if t.is_real() {
            refit_maximized(&changed);
        }
        log(&format!("work area: the bar's strip applied on {} monitor(s)", changed.len()));
    }
}

fn restore_now(why: &str) {
    if let Some(t) = owner_target() {
        match restore(&t, false) {
            Ok(_) => log(&format!("owner: restored ({why})")),
            Err(e) => log(&format!("owner: restore failed ({why}): {e}")),
        }
    }
}

unsafe extern "system" fn owner_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let tc = MSG_TASKBAR_CREATED.load(Ordering::SeqCst);
        if m != 0 && m == tc {
            // our own broadcast, unless Explorer made its taskbar in the same moment (both start at sign-in)
            let known = KNOWN_TRAY.load(Ordering::SeqCst);
            let new_tray = owner_target().is_some_and(|t| shell_tray(&t) != known);
            if !new_tray && is_recent_ms(SELF_ANNOUNCE_MS.load(Ordering::SeqCst), now_ms(), 2500) {
                log("owner: TaskbarCreated (self-announce ignored)");
                return LRESULT(0);
            }
            SHELL_CAME.fetch_add(1, Ordering::SeqCst);
            // Explorer (re)started and made a new taskbar: hide it now and once more a moment later
            if let Some(t) = owner_target() {
                log("owner: TaskbarCreated");
                if let Ok(mut v) = WORKAREA_FIXES.lock() {
                    v.clear();
                }
                // the new Explorer knows none of our app bars: they are registered again by the hide
                strips_forget();
                let _ = hide(&t, std::process::id());
                crate::tray::on_explorer_restart();
                SetTimer(Some(h), T_REHIDE, 400, None);
            }
            return LRESULT(0);
        }
        match m {
            WM_TIMER => {
                if let Some(t) = owner_target() {
                    match wp.0 {
                        T_POLL => {
                            // Explorer came and its broadcast was missed (it was still starting)
                            if KNOWN_TRAY.load(Ordering::SeqCst) == 0 && shell_tray(&t) != 0 {
                                log("owner: Explorer's taskbar is there now");
                                SHELL_CAME.fetch_add(1, Ordering::SeqCst);
                                let _ = hide(&t, std::process::id());
                                crate::tray::on_explorer_restart();
                                SetTimer(Some(h), T_REHIDE, 400, None);
                            }
                            rehide(&t);
                            work_check(&t);
                        }
                        T_REHIDE => {
                            let _ = KillTimer(Some(h), T_REHIDE);
                            rehide(&t);
                            fix_work_area(&t);
                            // Explorer's new taskbar registered its shell hook: ours goes after it again, so windows
                            // still minimize into our icons
                            crate::winlist::reregister_shell_hook();
                        }
                        T_WORKAREA => {
                            let _ = KillTimer(Some(h), T_WORKAREA);
                            fix_work_area(&t);
                        }
                        T_RESERVE => {
                            let _ = KillTimer(Some(h), T_RESERVE);
                            apply_reserve(&t);
                        }
                        _ => {}
                    }
                }
                LRESULT(0)
            }
            WM_RESERVE => {
                // a burst of changes settles first (SetTimer on a running timer starts it again)
                SetTimer(Some(h), T_RESERVE, 120, None);
                LRESULT(0)
            }
            WM_SETTINGCHANGE if wp.0 == SPI_SETWORKAREA.0 as usize => {
                if !is_recent_ms(LAST_SELF_WORKAREA_MS.load(Ordering::SeqCst), now_ms(), 600) {
                    SetTimer(Some(h), T_WORKAREA, 150, None);
                }
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                // a monitor that came back brings a new taskbar of Windows with it
                SetTimer(Some(h), T_REHIDE, 300, None);
                SetTimer(Some(h), T_WORKAREA, 500, None);
                DefWindowProcW(h, m, wp, lp)
            }
            WM_POWERBROADCAST_MSG if wp.0 == PBT_APMRESUMESUSPEND_CODE || wp.0 == PBT_APMRESUMEAUTOMATIC_CODE => {
                if let Ok(mut v) = WORKAREA_FIXES.lock() {
                    v.clear();
                }
                log("owner: system resumed from sleep; re-checking taskbar and work area");
                SetTimer(Some(h), T_REHIDE, 500, None);
                SetTimer(Some(h), T_WORKAREA, 900, None);
                DefWindowProcW(h, m, wp, lp)
            }
            WM_WTSSESSION_CHANGE_MSG if wp.0 == WTS_SESSION_UNLOCK_CODE => {
                if let Ok(mut v) = WORKAREA_FIXES.lock() {
                    v.clear();
                }
                log("owner: session unlocked; re-checking taskbar and work area");
                SetTimer(Some(h), T_REHIDE, 400, None);
                SetTimer(Some(h), T_WORKAREA, 800, None);
                DefWindowProcW(h, m, wp, lp)
            }
            WM_GUARD_DIED => {
                if !QUITTING.load(Ordering::SeqCst) && !SESSION_KEPT.load(Ordering::SeqCst) && !session_ending() {
                    let allow = GUARD_RESPAWNS.lock().map(|mut v| {
                        v.retain(|t0| t0.elapsed() < Duration::from_secs(30));
                        if v.len() >= 3 {
                            false
                        } else {
                            v.push(Instant::now());
                            true
                        }
                    }).unwrap_or(false);
                    if allow {
                        log(&format!("owner: guard {} ended, starting a new one", wp.0));
                        if let Some(t) = owner_target() {
                            start_guard_watch(&t);
                        }
                    } else {
                        log(&format!("owner: guard {} ended repeatedly; pausing respawns", wp.0));
                    }
                }
                LRESULT(0)
            }
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => {
                // an installer closing only us: the bar quits the normal way and its WM_CLOSE restores
                if wp.0 != 0 && !closes_only_us(lp.0, session_ending()) {
                    QUITTING.store(true, Ordering::SeqCst);
                    // no restore: the taskbar stays hidden for the next sign-in (no flash of Windows' own)
                    SESSION_KEPT.store(true, Ordering::SeqCst);
                    if let Some(t) = owner_target() {
                        let kept = keep_for_next_session(&t);
                        log(&format!("owner: session end, taskbar kept hidden for the next sign-in: {kept}"));
                    }
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                QUITTING.store(true, Ordering::SeqCst);
                if session_ending() {
                    if !SESSION_KEPT.swap(true, Ordering::SeqCst) {
                        if let Some(t) = owner_target() {
                            let kept = keep_for_next_session(&t);
                            log(&format!("owner: session ending on close, taskbar kept hidden: {kept}"));
                        }
                    }
                } else if !SESSION_KEPT.load(Ordering::SeqCst) {
                    restore_now("quit");
                }
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => {
                wts_notify(h, false);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

unsafe extern "system" fn ctrl_handler(ev: u32) -> windows::core::BOOL {
    QUITTING.store(true, Ordering::SeqCst);
    // CTRL_LOGOFF_EVENT (5) / CTRL_SHUTDOWN_EVENT (6): the session ends, the taskbar stays hidden for the next one
    if ev == 5 || ev == 6 {
        SESSION_KEPT.store(true, Ordering::SeqCst);
        if let Some(t) = owner_target() {
            keep_for_next_session(&t);
        }
    } else {
        restore_now("console close");
    }
    let hw = HWND(OWNER_HWND.load(Ordering::SeqCst) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(hw), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    windows::core::BOOL(1)
}

pub struct HoldOpts {
    pub target: Target,
    /// run the guard process (tests turn it off only for the "guard gone" case)
    pub guard: bool,
    /// how often to check that the taskbar is still hidden
    pub poll_ms: u32,
}

/// Hide the taskbar and keep it hidden until WM_CLOSE / session end, then restore. Blocks (runs a message loop).
/// The owner window is top-level (message-only windows do not get the TaskbarCreated broadcast), never shown,
/// class `RustTaskbarOwner`, title = the target id.
pub fn hold(o: HoldOpts) -> Res<()> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    *OWNER_TARGET.lock().map_err(|_| "lock")? = Some(o.target.clone());
    GUARD_ON.store(o.guard, Ordering::SeqCst);
    QUITTING.store(false, Ordering::SeqCst);
    unsafe {
        MSG_TASKBAR_CREATED.store(RegisterWindowMessageW(windows::core::w!("TaskbarCreated")), Ordering::SeqCst);
        let inst = GetModuleHandleW(None).map_err(|e| e.message())?;
        let cls = wide(OWNER_CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(owner_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), ..Default::default() };
        RegisterClassW(&wc);
        let title = wide(&o.target.id());
        let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, PCWSTR(cls.as_ptr()), PCWSTR(title.as_ptr()), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None)
            .map_err(|e| e.message())?;
        wts_notify(h, true);
        OWNER_HWND.store(h.0 as isize, Ordering::SeqCst);
        // panics and console close restore too (the guard is the last line)
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| {
            restore_now("panic");
            prev(p);
        }));
        let _ = windows::Win32::System::Console::SetConsoleCtrlHandler(Some(ctrl_handler), true);
        // the guard first: a crash right after the hide is undone too (it restores nothing while nothing is
        // hidden)
        start_guard_watch(&o.target);
        // hook before hiding: a taskbar shown again right as hide finishes must never be missed
        let ev_hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if let Err(e) = hide(&o.target, std::process::id()) {
            if !ev_hook.is_invalid() {
                let _ = UnhookWinEvent(ev_hook);
            }
            let _ = DestroyWindow(h);
            return Err(e);
        }
        SetTimer(Some(h), T_POLL, o.poll_ms.max(100), None);
        log(&format!("owner: holding {}", o.target.id()));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !ev_hook.is_invalid() {
            let _ = UnhookWinEvent(ev_hook);
        }
    }
    Ok(())
}

/// A window was shown: one of the hidden taskbar's goes again at once (see `hold`).
unsafe extern "system" fn on_show(_hook: HWINEVENTHOOK, _ev: u32, h: HWND, obj: i32, child: i32, _thread: u32, _time: u32) {
    if obj != OBJID_WINDOW.0 || child != 0 || h.is_invalid() || QUITTING.load(Ordering::SeqCst) {
        return;
    }
    let Some(t) = owner_target() else { return };
    let cls = class_name(h);
    if !t.classes().iter().any(|c| *c == cls) {
        return;
    }
    // only Explorer's top-level taskbars (never our own tray host, which has the same class)
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if pid == std::process::id() || is_bar_process(pid) || unsafe { !GetParent(h).map(|p| p.is_invalid()).unwrap_or(true) } {
        return;
    }
    REHIDES.fetch_add(1, Ordering::SeqCst);
    unsafe {
        let _ = ShowWindowAsync(h, SW_HIDE);
    }
}

/// Ask a `hold` running on another thread of this process to restore and return.
pub fn release() {
    let hw = HWND(OWNER_HWND.load(Ordering::SeqCst) as *mut _);
    if !hw.is_invalid() {
        unsafe {
            let _ = PostMessageW(Some(hw), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn rehide_count() -> u32 {
    REHIDES.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: rr, bottom: b }
    }
    #[test]
    fn an_installer_closing_us_is_not_a_sign_out() {
        assert!(closes_only_us(1, false));
        assert!(!closes_only_us(1, true));
        assert!(!closes_only_us(0, false));
        assert!(!closes_only_us(0x8000_0000u32 as isize, false));
    }
    #[test]
    fn target_names() {
        assert!(Target::parse("real").unwrap().is_real());
        assert_eq!(Target::parse("fake:RtbFakeTray1").unwrap(), Target::Fake("RtbFakeTray1".into()));
        assert!(Target::parse("fake:Shell_TrayWnd").is_err());
        assert!(Target::fake("RtbFake x").is_err());
        assert_eq!(Target::Fake("RtbFakeA".into()).classes()[1], "RtbFakeA2");
    }
    #[test]
    fn real_hide_needs_opt_in() {
        allow_real(false);
        assert!(hide(&Target::Real, 1).is_err());
    }
    #[test]
    fn full_bar_keeps_its_strip() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let other = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };
        assert!(rect_eq(&work_for(&mon, &[]), &mon));
        assert!(rect_eq(&work_for(&mon, &[(mon, ABE_BOTTOM, 48)]), &RECT { left: 0, top: 0, right: 1920, bottom: 1032 }));
        // a strip on every edge that holds an island
        let all = [(mon, ABE_BOTTOM, 48), (mon, ABE_TOP, 60), (mon, ABE_LEFT, 70), (mon, ABE_RIGHT, 80)];
        assert!(rect_eq(&work_for(&mon, &all), &RECT { left: 70, top: 60, right: 1840, bottom: 1032 }));
        // only its own monitor; nonsense sizes keep the whole monitor
        assert!(rect_eq(&work_for(&other, &[(mon, ABE_BOTTOM, 48)]), &other));
        assert!(rect_eq(&work_for(&mon, &[(mon, ABE_BOTTOM, 0)]), &mon));
        assert!(rect_eq(&work_for(&mon, &[(mon, ABE_BOTTOM, 2000)]), &mon));
    }

    #[test]
    fn strip_takes_the_place_the_shell_offers() {
        let mon = r(0, 0, 1920, 1080);
        // no answer, or the same place: the monitor's own bottom
        assert!(rect_eq(&strip_rect(&mon, ABE_BOTTOM, 69, None), &r(0, 1011, 1920, 1080)));
        assert!(rect_eq(&strip_rect(&mon, ABE_BOTTOM, 69, Some(r(0, 1011, 1920, 1080))), &r(0, 1011, 1920, 1080)));
        // something else holds the edge (a docked taskbar of 48 px): the strip sits above it, still 69 px
        assert!(rect_eq(&strip_rect(&mon, ABE_BOTTOM, 69, Some(r(0, 963, 1920, 1032))), &r(0, 963, 1920, 1032)));
        assert!(rect_eq(&strip_rect(&mon, ABE_BOTTOM, 69, Some(r(0, 1000, 1920, 1032))), &r(0, 963, 1920, 1032)));
        // a nonsense answer (another monitor, the top half) is not followed
        assert!(rect_eq(&strip_rect(&mon, ABE_BOTTOM, 69, Some(r(0, 0, 1920, 69))), &r(0, 1011, 1920, 1080)));
        assert!(rect_eq(&strip_rect(&mon, ABE_BOTTOM, 69, Some(r(0, 2000, 1920, 2160))), &r(0, 1011, 1920, 1080)));
    }

    #[test]
    fn work_area_from_tray_edges() {
        let m = r(0, 0, 1920, 1080);
        assert_eq!(rect_json(&work_from_tray(&m, &r(0, 1032, 1920, 1080))), rect_json(&r(0, 0, 1920, 1032)));
        assert_eq!(rect_json(&work_from_tray(&m, &r(0, 0, 1920, 48))), rect_json(&r(0, 48, 1920, 1080)));
        assert_eq!(rect_json(&work_from_tray(&m, &r(0, 0, 62, 1080))), rect_json(&r(62, 0, 1920, 1080)));
        assert_eq!(rect_json(&work_from_tray(&m, &r(1858, 0, 1920, 1080))), rect_json(&r(0, 0, 1858, 1080)));
        // tray on another monitor: unchanged
        assert_eq!(rect_json(&work_from_tray(&m, &r(1920, 1032, 3840, 1080))), rect_json(&m));
    }
    #[test]
    fn crash_codes_and_restart_limit() {
        assert!(is_crash_code(101) && is_crash_code(0xC000_0005) && is_crash_code(0xC000_0409) && is_crash_code(3));
        assert!(!is_crash_code(0) && !is_crash_code(1) && !is_crash_code(0xC000_013A) && !is_crash_code(259));
        assert_eq!(restart_allowed(&[], 1000), Some(vec![1000]));
        assert_eq!(restart_allowed(&[500, 900], 1000), Some(vec![500, 900, 1000]));
        assert_eq!(restart_allowed(&[500, 900, 950], 1000), None);
        // older than 10 minutes: forgotten
        assert_eq!(restart_allowed(&[100, 200, 300], 1000), Some(vec![1000]));
    }

    #[test]
    fn restore_plan_prefers_saved_and_skips_equal() {
        let m1 = r(0, 0, 1920, 1080);
        let m2 = r(1920, 0, 3840, 1080);
        let saved = vec![(m1, r(0, 0, 1920, 1040))];
        let mons = vec![(m1, m1), (m2, m2)];
        let trays = vec![r(0, 1032, 1920, 1080), r(1920, 1032, 3840, 1080)];
        let p = restore_plan(&saved, &mons, &trays);
        assert_eq!(p.len(), 2);
        assert_eq!(rect_json(&p[0].1), rect_json(&r(0, 0, 1920, 1040))); // saved value wins
        assert_eq!(rect_json(&p[1].1), rect_json(&r(1920, 0, 3840, 1032))); // from its tray
        // already right: nothing to do
        let mons = vec![(m1, r(0, 0, 1920, 1040))];
        assert!(restore_plan(&saved, &mons, &trays).is_empty());
    }
    #[test]
    fn guard_pid_and_recent_window_checks() {
        assert!(!valid_guard_pid(0));
        assert!(!valid_guard_pid(259)); // STILL_ACTIVE
        assert!(!valid_guard_pid(0xC000_0142)); // STATUS_DLL_INIT_FAILED
        assert!(!valid_guard_pid(0xC000_0005)); // STATUS_ACCESS_VIOLATION
        assert!(valid_guard_pid(12344));
        assert!(!is_recent_ms(0, 1000, 2500));
        assert!(is_recent_ms(1000, 1500, 2500));
        assert!(!is_recent_ms(1000, 4000, 2500));
        assert!(!is_recent_ms(2000, 1500, 2500));
    }
}
