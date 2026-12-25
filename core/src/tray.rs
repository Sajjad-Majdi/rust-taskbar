//! Tray icon host: other apps' notification-area icons (Shell_NotifyIcon), shown behind the status island's
//! chevron.
//!
//! How it works (the way Cairo / ManagedShell do it): Shell_NotifyIcon finds the top-most window of class
//! `Shell_TrayWnd` on its desktop and sends it WM_COPYDATA (dwData 1) holding a TRAYNOTIFYDATA with a 32-bit-safe
//! NOTIFYICONDATA. Our host window takes that class and stays above Explorer's, keeps the icons, and (in the
//! real bar) forwards every message to Explorer's own tray so Explorer stays in sync and keeps the icons if the
//! bar dies. Clicks go back to the app through its callback message.
//!
//! SAFETY: tests run the host only on a hidden desktop (there is no Explorer tray there and nothing is shown).
//! The real bar starts it with `forward_to_explorer = true`; `announce()` (TaskbarCreated broadcast, so running
//! apps add their icons again) is only for the real bar, never for tests.
use crate::settings::Mode;
use crate::util::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, PCWSTR};

/// Owns a copied Win32 HICON and destroys it safely on Drop (prevents UAF across clones/threads).
#[derive(Debug)]
pub struct OwnedIcon(pub isize);
unsafe impl Send for OwnedIcon {}
unsafe impl Sync for OwnedIcon {}
impl Drop for OwnedIcon {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = DestroyIcon(HICON(self.0 as *mut _));
            }
        }
    }
}

/// Internal message posted from taskbar.rs when Explorer restarts so the tray host reclaims Z-order and re-announces.
const WM_TRAY_EXPLORER_RESTART: u32 = WM_APP + 101;
/// The bar asks for these from its own thread; the host's thread does them.
const WM_TRAY_KEEP_FIRST: u32 = WM_APP + 102;
const WM_TRAY_STOP: u32 = WM_APP + 103;
const T_REANNOUNCE: usize = 1;
static HOST_HWND: AtomicIsize = AtomicIsize::new(0);

pub const TRAY_CLASS: &str = "Shell_TrayWnd";
const SIGNATURE: u32 = 0x3475_3423;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NotifyIconData32 {
    pub cb_size: u32,
    pub hwnd: u32,
    pub uid: u32,
    pub flags: u32,
    pub callback_message: u32,
    pub hicon: u32,
    pub tip: [u16; 128],
    pub state: u32,
    pub state_mask: u32,
    pub info: [u16; 256],
    pub version_or_timeout: u32,
    pub info_title: [u16; 64],
    pub info_flags: u32,
    pub guid: GUID,
    pub balloon_icon: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrayNotifyData {
    pub signature: u32,
    pub message: u32,
    pub nid: NotifyIconData32,
}

// NIM_* and NIF_* values
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETFOCUS: u32 = 3;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const NIF_STATE: u32 = 8;
const NIF_GUID: u32 = 0x20;
const NIS_HIDDEN: u32 = 1;

/// ITaskbarList3 progress states (TBPF_*).
pub const TBPF_NOPROGRESS: u32 = 0;
pub const TBPF_INDETERMINATE: u32 = 1;
pub const TBPF_NORMAL: u32 = 2;
pub const TBPF_ERROR: u32 = 4;
pub const TBPF_PAUSED: u32 = 8;

/// Undocumented TaskbandHWND messages sent by shell32 ITaskbarList3 (verified on Windows 11).
const WM_TB_PROGRESS_VAL: u32 = WM_USER + 64; // 0x440: wp=hwnd, lp=0..=65535
const WM_TB_PROGRESS_STATE: u32 = WM_USER + 65; // 0x441: wp=hwnd, lp=TBPF_*
const WM_TB_OVERLAY_ICON: u32 = WM_USER + 79; // 0x44F: wp=hwnd, lp=HICON (0 clears)
const WM_TB_OVERLAY_DESC: u32 = WM_USER + 85; // 0x455: wp=hwnd, lp=desc

/// Standard Windows taskbar badge/progress state reported by an app through ITaskbarList3.
#[derive(Clone, Debug, Default)]
pub struct WinBadge {
    pub hwnd: isize,
    pub progress_state: u32,
    pub progress_val: f32,
    /// Our own copy (CopyIcon) of the overlay HICON, reference-counted by `overlay_ref`.
    pub overlay_icon: isize,
    pub overlay_ref: Option<Arc<OwnedIcon>>,
    /// Native-size BGRA overlay icon so UI/workers never touch a freed HICON.
    pub overlay_rgba: Option<Arc<crate::icons::Image>>,
    pub overlay_rev: u32,
}

#[derive(Clone, Debug)]
pub struct TrayIcon {
    pub owner: isize,
    pub uid: u32,
    pub guid: Option<GUID>,
    pub callback: u32,
    /// our own copy (CopyIcon), kept alive by `icon_ref`
    pub icon: isize,
    pub icon_ref: Option<Arc<OwnedIcon>>,
    /// a new number for every new icon (a freed handle can come back with another picture)
    pub rev: u32,
    pub tip: String,
    pub hidden: bool,
    pub version: u32,
    pub pid: u32,
    pub exe: String,
}

impl TrayIcon {
    pub fn json(&self) -> Value {
        json!({"owner": self.owner, "uid": self.uid, "guid": self.guid.map(|g| format!("{g:?}")), "callback": self.callback,
               "has_icon": self.icon != 0, "tip": self.tip, "hidden": self.hidden, "version": self.version, "exe": self.exe})
    }
    fn same(&self, owner: isize, uid: u32, guid: Option<GUID>) -> bool {
        match (guid, self.guid) {
            (Some(a), Some(b)) => a == b,
            _ => self.owner == owner && self.uid == uid,
        }
    }
    /// Stable identifier that survives restarts (GUID when present, else lowercase exe basename + uid).
    pub fn stable_key(&self) -> String {
        if let Some(g) = self.guid {
            return format!("guid:{g:?}");
        }
        let name = std::path::Path::new(&self.exe).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !name.is_empty() {
            format!("exe:{name}:{}", self.uid)
        } else {
            format!("tip:{}:{}", self.tip.to_lowercase(), self.uid)
        }
    }
}

/// Where the overlay icons are kept for the next bar (`recall`).
static KEEP: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
/// The next bar trusts them only when it starts this soon after the last sign of life of this one.
const KEEP_S: u64 = 90;

fn keep_path() -> Option<std::path::PathBuf> {
    KEEP.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The process of a window and when it was started (a window number can come back in another program).
fn owner_of(hw: isize) -> Option<(u32, u64)> {
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(HWND(hw as *mut _), Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut a, mut b, mut c, mut d) = Default::default();
        let ok = GetProcessTimes(p, &mut a, &mut b, &mut c, &mut d).is_ok();
        let _ = CloseHandle(p);
        ok.then_some((pid, (a.dwHighDateTime as u64) << 32 | a.dwLowDateTime as u64))
    }
}

/// Windows never tells anybody which overlay icon a window has: a bar that starts later (after an update, a crash, a
/// restart) could not know it until the program sets it again. So they are kept in a file.
fn save_overlays() {
    let Some(path) = keep_path() else { return };
    let all: Vec<(isize, Arc<crate::icons::Image>)> = host().as_ref().map(|h| h.badges.values().filter_map(|b| Some((b.hwnd, b.overlay_rgba.clone()?))).collect()).unwrap_or_default();
    let mut out = b"RTBO1".to_vec();
    for (hw, img) in all {
        let Some((pid, born)) = owner_of(hw) else { continue };
        out.extend((hw as i64).to_le_bytes());
        out.extend(pid.to_le_bytes());
        out.extend(born.to_le_bytes());
        out.extend(img.w.to_le_bytes());
        out.extend(img.h.to_le_bytes());
        out.extend(&img.px);
    }
    if let Err(e) = write_atomic(&path, &out) {
        crate::taskbar::log(&format!("overlay icons: {e}"));
    }
}

/// Still here: what is in the file is true at this moment.
pub fn overlays_alive() {
    if let Some(f) = keep_path().and_then(|p| std::fs::OpenOptions::new().write(true).open(p).ok()) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// The overlay icons the last bar knew, when it ended just now; from here on they are kept in `path`.
pub fn recall(path: std::path::PathBuf) {
    let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() < KEEP_S);
    let old = if fresh { std::fs::read(&path).map(|d| read_overlays(&d)).unwrap_or_default() } else { vec![] };
    *KEEP.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
    let old: Vec<_> = old.into_iter().filter(|x| owner_of(x.0) == Some((x.1, x.2))).collect();
    let n = old.len();
    if let Some(h) = host().as_mut() {
        for (hw, _, _, img) in old {
            // (what a program has said to this bar is newer)
            h.badges.entry(hw).or_insert_with(|| WinBadge { hwnd: hw, overlay_rgba: Some(Arc::new(img)), overlay_rev: OVERLAY_REV.fetch_add(1, Ordering::Relaxed), ..Default::default() });
        }
    }
    save_overlays();
    if n > 0 {
        crate::taskbar::log(&format!("overlay icons: {n} known from the bar before"));
        notify_host_change();
    }
}

fn read_overlays(d: &[u8]) -> Vec<(isize, u32, u64, crate::icons::Image)> {
    let mut out = vec![];
    let Some(mut d) = d.strip_prefix(b"RTBO1") else { return out };
    while d.len() >= 28 {
        let n = |a: usize, b: usize| d[a..b].iter().rev().fold(0u64, |v, x| v << 8 | *x as u64);
        let (hw, pid, born, w, h) = (n(0, 8) as isize, n(8, 12) as u32, n(12, 20), n(20, 24) as u32, n(24, 28) as u32);
        let len = w as usize * h as usize * 4;
        if w == 0 || w > 512 || h == 0 || h > 512 || d.len() < 28 + len {
            break;
        }
        out.push((hw, pid, born, crate::icons::Image { w, h, px: d[28..28 + len].to_vec() }));
        d = &d[28 + len..];
    }
    out
}

/// "TaskbarButtonCreated" to each of these windows: the taskbar says it when a window's button is there, and programs
/// that show their state on it (overlay icon, progress, buttons) say it again then. For windows that were open before
/// this bar; a new window hears it from Windows. Returns how many got it.
pub fn buttons_created(windows: &[isize]) -> usize {
    let m = unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarButtonCreated")) };
    windows.iter().filter(|h| unsafe { PostMessageW(Some(HWND(**h as *mut _)), m, WPARAM(0), LPARAM(0)) }.is_ok()).count()
}

static OVERLAY_REV: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

type RectProvider = Arc<dyn Fn(isize, u32, Option<GUID>) -> Option<(i32, i32, i32, i32)> + Send + Sync>;

struct Host {
    icons: Vec<TrayIcon>,
    badges: std::collections::HashMap<isize, WinBadge>,
    forward: bool,
    hwnd: isize,
    on_change: Arc<dyn Fn() + Send + Sync>,
    rect_provider: Option<RectProvider>,
}

/// The host of this process. Its window lives on a thread of its own (`start_thread`): each message waits for
/// Explorer, up to 120 ms while Explorer is slow (every sign-in), and the bar must not stand still for that.
/// The lock is never held while another window or a callback is asked.
static HOST: Mutex<Option<Host>> = Mutex::new(None);

fn host() -> MutexGuard<'static, Option<Host>> {
    HOST.lock().unwrap_or_else(|e| e.into_inner())
}

fn forwards() -> bool {
    host().as_ref().is_some_and(|x| x.forward)
}

/// Parse a WM_COPYDATA payload (dwData 1). None when it is not a tray message.
pub fn parse(bytes: &[u8]) -> Option<TrayNotifyData> {
    if bytes.len() < 8 + 24 {
        return None;
    }
    let mut d: TrayNotifyData = unsafe { std::mem::zeroed() };
    let n = bytes.len().min(size_of::<TrayNotifyData>());
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), &mut d as *mut _ as *mut u8, n) };
    (d.signature == SIGNATURE).then_some(d)
}

/// Wire format sent by Shell_NotifyIconGetRect via WM_COPYDATA (dwData == 3).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TrayIconRectQuery {
    pub cb_size: u32,
    pub message: u32, // 1 = top-left (left, top), 2 = bottom-right (right, bottom)
    pub hwnd: u32,
    pub uid: u32,
    pub guid: GUID,
}

/// Parse a WM_COPYDATA payload for dwData == 3 (Shell_NotifyIconGetRect).
/// Windows 10/11 shell32 wire format (40 bytes):
/// `[0..4] signature (0x34753423), [4..8] message (1=TL, 2=BR), [8..12] cbSize (0x20), [12..16] reserved,
///  [16..20] hwnd32, [20..24] uid, [24..40] guid (16 bytes)`.
pub fn parse_rect_query(bytes: &[u8]) -> Option<(u32, isize, u32, Option<GUID>)> {
    if bytes.len() < 40 {
        return None;
    }
    let u32_at = |o: usize| u32::from_ne_bytes(bytes[o..o + 4].try_into().unwrap());
    let sig = u32_at(0);
    let msg = u32_at(4);
    if sig != SIGNATURE || (msg != 1 && msg != 2) {
        return None;
    }
    let hwnd = u32_at(16) as i32 as isize;
    let uid = u32_at(20);
    let mut g: GUID = unsafe { std::mem::zeroed() };
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().add(24), &mut g as *mut GUID as *mut u8, 16) };
    let guid = (g != GUID::zeroed()).then_some(g);
    Some((msg, hwnd, uid, guid))
}

/// Pack two 16-bit signed screen coordinates into LRESULT as Shell_NotifyIconGetRect expects.
pub fn pack_point_lresult(a: i32, b: i32) -> isize {
    let lo = (a as i16 as u16) as u32;
    let hi = (b as i16 as u16) as u32;
    ((hi << 16) | lo) as i32 as isize
}

/// Apply one tray message to the list. Returns whether it was accepted.
fn apply(icons: &mut Vec<TrayIcon>, d: &TrayNotifyData) -> bool {
    let nid = &d.nid;
    let owner = nid.hwnd as i32 as isize;
    let guid = (nid.flags & NIF_GUID != 0).then_some(nid.guid);
    let idx = icons.iter().position(|i| i.same(owner, nid.uid, guid));
    let fill = |t: &mut TrayIcon| {
        if nid.flags & NIF_MESSAGE != 0 {
            t.callback = nid.callback_message;
        }
        if nid.flags & NIF_ICON != 0 {
            static REV: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
            t.rev = REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let copied = if nid.hicon != 0 { unsafe { CopyIcon(HICON(nid.hicon as i32 as isize as *mut _)).map(|h| h.0 as isize).unwrap_or(0) } } else { 0 };
            t.icon = copied;
            t.icon_ref = (copied != 0).then(|| Arc::new(OwnedIcon(copied)));
        }
        if nid.flags & NIF_TIP != 0 {
            t.tip = from_wide(&nid.tip);
        }
        if nid.flags & NIF_STATE != 0 && nid.state_mask & NIS_HIDDEN != 0 {
            t.hidden = nid.state & NIS_HIDDEN != 0;
        }
    };
    match d.message {
        NIM_ADD => {
            if let Some(i) = idx {
                // Allow a restarted app reusing the same NIF_GUID from a new window to replace a dead slot immediately.
                let old_owner = icons[i].owner;
                if old_owner != owner && !unsafe { IsWindow(Some(HWND(old_owner as *mut _))).as_bool() } {
                    icons.remove(i);
                } else {
                    return false; // Windows answers FALSE for a second add
                }
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(HWND(owner as *mut _), Some(&mut pid)) };
            let mut t = TrayIcon { owner, uid: nid.uid, guid, callback: 0, icon: 0, icon_ref: None, rev: 0, tip: String::new(), hidden: false, version: 0, pid, exe: process_path(pid) };
            fill(&mut t);
            icons.push(t);
            true
        }
        NIM_MODIFY => match idx {
            Some(i) => {
                fill(&mut icons[i]);
                true
            }
            None => false,
        },
        NIM_DELETE => match idx {
            Some(i) => {
                icons.remove(i);
                true
            }
            None => false,
        },
        NIM_SETVERSION => match idx {
            Some(i) => {
                icons[i].version = nid.version_or_timeout;
                true
            }
            None => false,
        },
        NIM_SETFOCUS => idx.is_some(),
        _ => false,
    }
}

thread_local! {
    /// Explorer's tray window, found once (checked with IsWindow on every use: Explorer may restart).
    static EXPLORER: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// Explorer's real TaskbandHWND (saved before we advertise our own window as TaskbandHWND for ITaskbarList3).
    static EXPLORER_TASKBAND: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// Explorer's own tray window (not ours, and not the tray host of another Rust Taskbar: two hosts would pass
/// a message to each other for ever).
fn explorer_tray(me: HWND) -> Option<HWND> {
    let known = HWND(EXPLORER.get() as *mut _);
    if !known.is_invalid() && known != me && unsafe { IsWindow(Some(known)).as_bool() } {
        return Some(known);
    }
    EXPLORER.set(0);
    let cls = wide(TRAY_CLASS);
    let mut after: Option<HWND> = None;
    for _ in 0..16 {
        let h = unsafe { FindWindowExW(None, after, PCWSTR(cls.as_ptr()), PCWSTR::null()) }.ok()?;
        if h != me {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            let other_bar = || std::path::Path::new(&process_path(pid)).file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("RustTaskbar.exe"));
            if pid != std::process::id() && !other_bar() {
                EXPLORER.set(h.0 as isize);
                return Some(h);
            }
        }
        after = Some(h);
    }
    None
}

fn taskbar_created_msg() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) })
}

/// Is this a message for the Windows taskbar itself? Windows and other apps look the taskbar up with
/// FindWindow("Shell_TrayWnd") each time, so while our host is first in Z order they reach us, not Explorer.
/// Explorer's touchpad gesture code does it: three fingers down posts 0x579 (show desktop / bring the windows
/// back) and asks 0x5C6 (is the desktop shown?); "minimize all" tools send WM_COMMAND 419. All of the taskbar's
/// own messages are WM_COMMAND or WM_USER and above (ManagedShell passes on the same set), except our own
/// TaskbarCreated broadcast which must never be echoed back to Explorer.
pub fn for_explorer(m: u32) -> bool {
    (m == WM_COMMAND || m >= WM_USER) && m != taskbar_created_msg() && m != WM_TRAY_EXPLORER_RESTART
}

/// Hand a taskbar message on to Explorer's tray the way it came: posted stays posted, sent waits for the answer
/// (with a time limit: a hung Explorer must not hang the bar). None when there is no Explorer tray.
unsafe fn pass_on(me: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    unsafe {
        let ex = explorer_tray(me)?;
        let how = InSendMessageEx(None);
        if how & (ISMEX_SEND | ISMEX_CALLBACK) != 0 && how & ISMEX_REPLIED == 0 {
            let mut r = 0usize;
            SendMessageTimeoutW(ex, m, wp, lp, SMTO_ABORTIFHUNG | SMTO_BLOCK, 120, Some(&mut r));
            return Some(LRESULT(r as isize));
        }
        if how & ISMEX_NOTIFY != 0 {
            let _ = SendNotifyMessageW(ex, m, wp, lp);
        } else {
            let _ = PostMessageW(Some(ex), m, wp, lp);
        }
        Some(LRESULT(0))
    }
}

/// What Explorer keeps on its tray window for its own code (twinui reads them from the window FindWindow gives).
const TRAY_PROPS: [windows::core::PCWSTR; 4] = [windows::core::w!("TaskbarMonitor"), windows::core::w!("IsAutoHideEnabled"), windows::core::w!("TaskbandHWND"), windows::core::w!("IsExplorerShuttingDown")];

/// Copy those values from Explorer's tray to our window, so code that finds ours reads the same.
/// `TaskbandHWND` is pointed to OUR host window so ITaskbarList3 progress/overlay calls reach us
/// (and we forward them to Explorer's real TaskbandHWND saved in EXPLORER_TASKBAND).
fn copy_props(me: HWND) {
    let Some(ex) = explorer_tray(me) else { return };
    for (idx, p) in TRAY_PROPS.iter().copied().enumerate() {
        unsafe {
            let v = GetPropW(ex, p);
            if idx == 2 {
                // TaskbandHWND: save Explorer's handle, advertise our own window
                if !v.is_invalid() && !v.0.is_null() && v.0 != me.0 {
                    EXPLORER_TASKBAND.set(v.0 as isize);
                }
                let mine = HANDLE(me.0);
                if GetPropW(me, p) != mine {
                    let _ = SetPropW(me, p, Some(mine));
                }
                continue;
            }
            if v == GetPropW(me, p) {
                continue;
            }
            if v.is_invalid() || v.0.is_null() {
                let _ = RemovePropW(me, p);
            } else {
                let _ = SetPropW(me, p, Some(v));
            }
        }
    }
}

fn notify_host_change() {
    let cb = host().as_ref().map(|x| x.on_change.clone());
    if let Some(cb) = cb {
        cb();
    }
}

unsafe fn forward_taskband(m: u32, wp: WPARAM, lp: LPARAM) {
    let tb = HWND(EXPLORER_TASKBAND.get() as *mut _);
    if !tb.is_invalid() && unsafe { IsWindow(Some(tb)).as_bool() } {
        unsafe {
            if matches!(m, WM_TB_OVERLAY_ICON | WM_TB_OVERLAY_DESC) {
                let mut r = 0usize;
                let _ = SendMessageTimeoutW(tb, m, wp, lp, SMTO_ABORTIFHUNG | SMTO_BLOCK, 120, Some(&mut r));
            } else {
                let _ = PostMessageW(Some(tb), m, wp, lp);
            }
        }
    }
}

fn apply_taskband(m: u32, wp: WPARAM, lp: LPARAM) -> bool {
    let target = wp.0 as isize;
    if target == 0 {
        return false;
    }
    // the picture of an overlay is copied before the lock is taken
    let copied = if m == WM_TB_OVERLAY_ICON && lp.0 != 0 { unsafe { CopyIcon(HICON(lp.0 as *mut _)).map(|hi| hi.0 as isize).unwrap_or(0) } } else { 0 };
    {
        let mut b = host();
        let Some(h) = b.as_mut() else { return false };
        let entry = h.badges.entry(target).or_insert_with(|| WinBadge { hwnd: target, ..Default::default() });
        match m {
            WM_TB_PROGRESS_VAL => {
                let v = ((lp.0 as u32) as f32 / 65535.0).clamp(0.0, 1.0);
                if entry.progress_state == TBPF_NOPROGRESS {
                    entry.progress_state = TBPF_NORMAL;
                }
                entry.progress_val = v;
                true
            }
            WM_TB_PROGRESS_STATE => {
                let st = lp.0 as u32;
                entry.progress_state = st;
                if st == TBPF_NOPROGRESS {
                    entry.progress_val = 0.0;
                }
                true
            }
            WM_TB_OVERLAY_ICON => {
                entry.overlay_icon = 0;
                entry.overlay_ref = None;
                entry.overlay_rgba = None;
                entry.overlay_icon = copied;
                if copied != 0 {
                    entry.overlay_ref = Some(Arc::new(OwnedIcon(copied)));
                    entry.overlay_rgba = crate::icons::native_icon(HICON(copied as *mut _), 32).map(Arc::new);
                }
                entry.overlay_rev = OVERLAY_REV.fetch_add(1, Ordering::Relaxed);
                true
            }
            _ => false,
        }
    }
}

/// Register a callback returning the screen rect `(left, top, right, bottom)` for a tray icon (used to answer
/// `Shell_NotifyIconGetRect` so version-4 flyouts and menus open at our bar/overflow rather than Explorer's hidden tray).
/// It is called on the host's thread.
pub fn set_rect_provider(f: impl Fn(isize, u32, Option<GUID>) -> Option<(i32, i32, i32, i32)> + Send + Sync + 'static) {
    if let Some(h) = host().as_mut() {
        h.rect_provider = Some(Arc::new(f));
    }
}

/// Called from `taskbar.rs` when Explorer restarts (`TaskbarCreated` from outside): wakes our tray host thread to
/// reclaim top Z-order immediately and re-announce once Explorer settles.
pub fn on_explorer_restart() {
    let hw = HOST_HWND.load(Ordering::SeqCst);
    if hw != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hw as *mut _)), WM_TRAY_EXPLORER_RESTART, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_TRAY_EXPLORER_RESTART {
            EXPLORER.set(0);
            EXPLORER_TASKBAND.set(0);
            keep_on_top();
            SetTimer(Some(h), T_REANNOUNCE, 900, None);
            return LRESULT(0);
        }
        if m == WM_TIMER && wp.0 == T_REANNOUNCE {
            let _ = KillTimer(Some(h), T_REANNOUNCE);
            keep_on_top();
            if forwards() {
                let _ = announce(Mode::Apply);
            }
            return LRESULT(0);
        }
        if m == WM_TRAY_KEEP_FIRST {
            keep_first(h, forwards());
            return LRESULT(0);
        }
        if m == WM_TRAY_STOP {
            stop_here();
            return LRESULT(0);
        }
        if matches!(m, WM_TB_PROGRESS_VAL | WM_TB_PROGRESS_STATE | WM_TB_OVERLAY_ICON | WM_TB_OVERLAY_DESC) {
            let changed = apply_taskband(m, wp, lp);
            if forwards() {
                forward_taskband(m, wp, lp);
            }
            if changed {
                notify_host_change();
                if m == WM_TB_OVERLAY_ICON {
                    save_overlays();
                }
            }
            return LRESULT(0);
        }
        if for_explorer(m) && forwards() {
            if let Some(r) = pass_on(h, m, wp, lp) {
                return r;
            }
        }
        if m == WM_COPYDATA && lp.0 != 0 {
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            // Shell_NotifyIconGetRect (dwData == 3): answer from our bar/overflow rect provider so v4 flyouts
            // open at our taskbar instead of Explorer's hidden taskbar.
            if cds.dwData == 3 && !cds.lpData.is_null() {
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Some((msg_kind, owner, uid, guid)) = parse_rect_query(bytes) {
                    let asked = {
                        let b = host();
                        b.as_ref().and_then(|h| {
                            let prov = h.rect_provider.clone()?;
                            // Resolve GUID-only queries to the stored (owner, uid) when known.
                            let who = h.icons.iter().find(|i| i.same(owner, uid, guid)).map(|ic| (ic.owner, ic.uid, ic.guid.or(guid))).unwrap_or((owner, uid, guid));
                            Some((prov, who))
                        })
                    };
                    let rect = asked.and_then(|(prov, (o, u, g))| prov(o, u, g));
                    if let Some((left, top, right, bottom)) = rect {
                        return LRESULT(match msg_kind {
                            1 => pack_point_lresult(left, top),
                            2 => pack_point_lresult((right - left).max(1), (bottom - top).max(1)),
                            _ => 0,
                        });
                    }
                }
            }
            let mut fwd_result = None;
            if forwards() {
                // Explorer keeps its own copy (so nothing is lost if the bar quits or crashes)
                if let Some(ex) = explorer_tray(h) {
                    let mut r = 0usize;
                    if SendMessageTimeoutW(ex, WM_COPYDATA, wp, lp, SMTO_ABORTIFHUNG | SMTO_BLOCK, 120, Some(&mut r)).0 != 0 {
                        fwd_result = Some(r);
                    }
                }
            }
            if cds.dwData == 1 && !cds.lpData.is_null() {
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Some(d) = parse(bytes) {
                    let ok = host().as_mut().map(|x| apply(&mut x.icons, &d)).unwrap_or(false);
                    if ok {
                        notify_host_change();
                    }
                    return LRESULT(ok as isize);
                }
            }
            // app bar (0) and fallback icon-rect (3) queries: Explorer's answer when forwarding, else "no"
            return LRESULT(fwd_result.unwrap_or(0) as isize);
        }
        DefWindowProcW(h, m, wp, lp)
    }
}

/// Start the host on a thread of its own, which pumps its messages until `stop`. Returns when the window is there.
pub fn start_thread(forward_to_explorer: bool, on_change: impl Fn() + Send + Sync + 'static) -> Res<isize> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            let _c = Com::init();
            let r = start(forward_to_explorer, on_change);
            let ok = r.is_ok();
            let _ = tx.send(r);
            if !ok {
                return;
            }
            let mut msg = MSG::default();
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
                if host().is_none() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(std::time::Duration::from_secs(5)).map_err(|_| "the tray host did not start".to_string())?
}

/// Start the host on this thread (the thread pumps messages). The window is never visible.
pub fn start(forward_to_explorer: bool, on_change: impl Fn() + Send + Sync + 'static) -> Res<isize> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    if host().is_some() {
        return Err("the tray host already runs".into());
    }
    unsafe {
        let inst = GetModuleHandleW(None).map_err(|e| e.message())?;
        let cls = wide(TRAY_CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(host_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), ..Default::default() };
        RegisterClassW(&wc);
        let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, PCWSTR(cls.as_ptr()), PCWSTR::null(), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None).map_err(|e| e.message())?;
        // Allow messages across UIPI integrity boundaries (admin/elevated apps sending tray & progress updates)
        for msg in [WM_COPYDATA, WM_COMMAND, taskbar_created_msg(), WM_TB_PROGRESS_VAL, WM_TB_PROGRESS_STATE, WM_TB_OVERLAY_ICON, WM_TB_OVERLAY_DESC] {
            let _ = ChangeWindowMessageFilterEx(h, msg, MSGFLT_ALLOW, None);
        }
        // Advertise TaskbandHWND on our window so ITaskbarList3 progress/overlay calls reach us even on hidden desktops
        let _ = SetPropW(h, TRAY_PROPS[2], Some(HANDLE(h.0)));
        // above Explorer's tray in Z order, so FindWindow("Shell_TrayWnd") finds this one first
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        HOST_HWND.store(h.0 as isize, Ordering::SeqCst);
        *host() = Some(Host { icons: vec![], badges: std::collections::HashMap::new(), forward: forward_to_explorer, hwnd: h.0 as isize, on_change: Arc::new(on_change), rect_provider: None });
        if forward_to_explorer {
            copy_props(h);
        }
        Ok(h.0 as isize)
    }
}

/// Keep our window first (call now and then from the bar; Explorer may raise its own).
/// Only touches Z-order when FindWindow("Shell_TrayWnd") no longer resolves to us.
pub fn keep_on_top() {
    let Some((h, forward)) = host().as_ref().map(|x| (HWND(x.hwnd as *mut _), x.forward)) else { return };
    if on_host_thread(h) {
        keep_first(h, forward);
    } else {
        unsafe {
            let _ = PostMessageW(Some(h), WM_TRAY_KEEP_FIRST, WPARAM(0), LPARAM(0));
        }
    }
}

fn on_host_thread(h: HWND) -> bool {
    unsafe { GetWindowThreadProcessId(h, None) == windows::Win32::System::Threading::GetCurrentThreadId() }
}

fn keep_first(h: HWND, forward: bool) {
    unsafe {
        let cls = wide(TRAY_CLASS);
        let first = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()).ok();
        if first != Some(h) {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
    if forward {
        copy_props(h);
    }
}

/// Ask every running app to add its icons again (TaskbarCreated broadcast). Real bar only.
pub fn announce(mode: Mode) -> Res<Value> {
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": "broadcast TaskbarCreated"}));
    }
    crate::taskbar::mark_self_announce();
    unsafe {
        let m = taskbar_created_msg();
        let _ = PostMessageW(Some(HWND_BROADCAST), m, WPARAM(0), LPARAM(0));
    }
    Ok(json!({"announced": true}))
}

pub fn running() -> bool {
    host().is_some()
}

/// End the host; returns when its window is gone (at most a second: its thread may be waiting for Explorer).
pub fn stop() {
    let Some(h) = host().as_ref().map(|x| HWND(x.hwnd as *mut _)) else { return };
    if on_host_thread(h) {
        stop_here();
        return;
    }
    unsafe {
        let _ = PostMessageW(Some(h), WM_TRAY_STOP, WPARAM(0), LPARAM(0));
    }
    let t0 = std::time::Instant::now();
    while host().is_some() && t0.elapsed().as_millis() < 1000 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn stop_here() {
    overlays_alive();
    HOST_HWND.store(0, Ordering::SeqCst);
    let Some(h) = host().as_ref().map(|x| HWND(x.hwnd as *mut _)) else { return };
    unsafe {
        let _ = KillTimer(Some(h), T_REANNOUNCE);
        for p in TRAY_PROPS {
            let _ = RemovePropW(h, p);
        }
        let _ = DestroyWindow(h);
    }
    // only now: `stop` waits for this, and then no window of ours is in front of Explorer's any more
    let gone = host().take();
    drop(gone);
    EXPLORER.set(0);
    EXPLORER_TASKBAND.set(0);
}

/// Active ITaskbarList3 progress bars and overlay icons by window handle (dead windows pruned).
pub fn badges() -> std::collections::HashMap<isize, WinBadge> {
    let mut b = host();
    let Some(h) = b.as_mut() else { return std::collections::HashMap::new() };
    h.badges.retain(|&hw, wb| {
        let alive = unsafe { IsWindow(Some(HWND(hw as *mut _))).as_bool() };
        let empty = wb.progress_state == TBPF_NOPROGRESS && wb.overlay_icon == 0 && wb.overlay_rgba.is_none();
        alive && !empty
    });
    h.badges.clone()
}

/// Icons now (visible ones, in the order they came; dead owners dropped).
pub fn icons() -> Vec<TrayIcon> {
    let mut b = host();
    let Some(h) = b.as_mut() else { return vec![] };
    // an app that died without removing its icon: dropping removes our Arc<OwnedIcon> safely
    h.icons.retain(|t| unsafe { IsWindow(Some(HWND(t.owner as *mut _))).as_bool() });
    h.icons.iter().filter(|t| !t.hidden).cloned().collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    Right,
    Middle,
    Double,
}

/// Tell the app its icon was clicked at screen point (x, y), the way Explorer does for its version.
pub fn click(owner: isize, uid: u32, how: Click, x: i32, y: i32) -> Res<()> {
    let t = host().as_ref().and_then(|h| h.icons.iter().find(|t| t.owner == owner && t.uid == uid).cloned()).ok_or("no such tray icon")?;
    if t.callback == 0 {
        return Err("the icon has no callback".into());
    }
    let hw = HWND(t.owner as *mut _);
    const NIN_SELECT: u32 = WM_USER;
    let msgs: &[u32] = match how {
        Click::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
        Click::Double => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        Click::Middle => &[WM_MBUTTONDOWN, WM_MBUTTONUP],
        Click::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
    };
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(t.pid);
        for &m in msgs {
            let (wp, lp) = if t.version >= 4 {
                // v4: wParam = anchor point (signed 16-bit screen x,y), lParam = LOWORD event, HIWORD icon id
                ((((y as i16 as u16) as usize) << 16) | ((x as i16 as u16) as usize), ((t.uid & 0xFFFF) << 16 | (m & 0xFFFF)) as isize)
            } else {
                // version 3 gets these too, in the old layout, as from Explorer; older apps know only mouse messages
                if t.version < 3 && (m == NIN_SELECT || m == WM_CONTEXTMENU) {
                    continue;
                }
                (t.uid as usize, m as isize)
            };
            PostMessageW(Some(hw), t.callback, WPARAM(wp), LPARAM(lp)).map_err(|e| e.message())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn msg(message: u32, hwnd: u32, uid: u32, flags: u32, tip: &str) -> TrayNotifyData {
        let mut nid: NotifyIconData32 = unsafe { std::mem::zeroed() };
        nid.cb_size = size_of::<NotifyIconData32>() as u32;
        nid.hwnd = hwnd;
        nid.uid = uid;
        nid.flags = flags;
        nid.callback_message = WM_APP + 5;
        for (i, c) in tip.encode_utf16().take(127).enumerate() {
            nid.tip[i] = c;
        }
        TrayNotifyData { signature: SIGNATURE, message, nid }
    }
    #[test]
    fn layout_matches_shell() {
        // the shell's 32-bit-safe NOTIFYICONDATAW is 956 bytes
        assert_eq!(size_of::<NotifyIconData32>(), 956);
        assert_eq!(size_of::<TrayNotifyData>(), 964);
    }
    #[test]
    fn add_modify_hide_delete() {
        let mut v = vec![];
        assert!(apply(&mut v, &msg(NIM_ADD, 100, 1, NIF_MESSAGE | NIF_TIP, "Hello")));
        assert!(!apply(&mut v, &msg(NIM_ADD, 100, 1, NIF_TIP, "again")));
        assert!(apply(&mut v, &msg(NIM_MODIFY, 100, 1, NIF_TIP, "Bye")));
        assert_eq!(v[0].tip, "Bye");
        assert_eq!(v[0].callback, WM_APP + 5);
        let mut h = msg(NIM_MODIFY, 100, 1, NIF_STATE, "");
        h.nid.state = NIS_HIDDEN;
        h.nid.state_mask = NIS_HIDDEN;
        assert!(apply(&mut v, &h));
        assert!(v[0].hidden);
        let mut sv = msg(NIM_SETVERSION, 100, 1, 0, "");
        sv.nid.version_or_timeout = 4;
        assert!(apply(&mut v, &sv));
        assert_eq!(v[0].version, 4);
        assert!(!apply(&mut v, &msg(NIM_DELETE, 100, 2, 0, "")));
        assert!(apply(&mut v, &msg(NIM_DELETE, 100, 1, 0, "")));
        assert!(v.is_empty());
    }
    #[test]
    fn taskbar_messages_are_passed_on() {
        // show desktop from the touchpad gesture, its state query, "minimize all", a registered message
        assert!(for_explorer(0x579) && for_explorer(0x5C6) && for_explorer(WM_COMMAND) && for_explorer(0xC123));
        // tray icon data has its own path; plain window messages stay with our window
        assert!(!for_explorer(WM_COPYDATA) && !for_explorer(WM_CLOSE) && !for_explorer(WM_WINDOWPOSCHANGING) && !for_explorer(WM_SETTINGCHANGE));
    }
    #[test]
    fn parse_rejects_other_data() {
        let d = msg(NIM_ADD, 1, 1, 0, "x");
        let bytes = unsafe { std::slice::from_raw_parts(&d as *const _ as *const u8, size_of::<TrayNotifyData>()) };
        assert!(parse(bytes).is_some());
        let mut bad = bytes.to_vec();
        bad[0] = 0;
        assert!(parse(&bad).is_none());
        assert!(parse(&bytes[..10]).is_none());
    }
    #[test]
    fn overlay_file() {
        let img = |v: u8| crate::icons::Image { w: 2, h: 1, px: vec![v; 8] };
        let mut d = b"RTBO1".to_vec();
        for (hw, pid, born, i) in [(0x1_0000_0002i64, 7u32, 9u64, img(1)), (3, 8, u64::MAX, img(2))] {
            d.extend(hw.to_le_bytes());
            d.extend(pid.to_le_bytes());
            d.extend(born.to_le_bytes());
            d.extend(i.w.to_le_bytes());
            d.extend(i.h.to_le_bytes());
            d.extend(i.px);
        }
        let v = read_overlays(&d);
        assert_eq!(v.iter().map(|x| (x.0, x.1, x.2, x.3.px[0])).collect::<Vec<_>>(), [(0x1_0000_0002, 7, 9, 1), (3, 8, u64::MAX, 2)]);
        // half a file gives what is whole in it; another file nothing
        assert_eq!(read_overlays(&d[..d.len() - 1]).len(), 1);
        assert!(read_overlays(b"RTB").is_empty() && read_overlays(&d[1..]).is_empty());
    }
    #[test]
    fn itaskbarlist3_progress_and_overlay_captured() {
        std::thread::spawn(|| {
            use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
            use windows::Win32::UI::Shell::{ITaskbarList3, TBPF_NORMAL, TaskbarList};
            unsafe extern "system" fn dummy_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
                unsafe { DefWindowProcW(h, m, wp, lp) }
            }
            let d = crate::testdesk::HiddenDesktop::create("rtb_itbl3_test").expect("hidden desktop");
            d.enter().expect("enter hidden desktop");
            let _c = crate::util::Com::init();
            let _ = start(false, || {});
            unsafe {
                let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap();
                let cls = wide("RtbItbl3Dummy");
                let wc = WNDCLASSW { lpfnWndProc: Some(dummy_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), ..Default::default() };
                RegisterClassW(&wc);
                let app = CreateWindowExW(WINDOW_EX_STYLE(0), PCWSTR(cls.as_ptr()), PCWSTR(cls.as_ptr()), WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, None, None, Some(inst.into()), None).unwrap();
                let tbl: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).unwrap();
                tbl.HrInit().unwrap();
                tbl.SetProgressState(app, TBPF_NORMAL).unwrap();
                tbl.SetProgressValue(app, 45, 100).unwrap();
                let icon = LoadIconW(None, IDI_APPLICATION).unwrap();
                tbl.SetOverlayIcon(app, icon, windows::core::w!("Connected")).unwrap();
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let map = badges();
                let wb = map.get(&(app.0 as isize)).expect("ITaskbarList3 badge captured");
                assert_eq!(wb.progress_state, super::TBPF_NORMAL);
                assert!((wb.progress_val - 0.45).abs() < 0.02, "progress={}", wb.progress_val);
                assert_ne!(wb.overlay_icon, 0, "overlay icon copied");
                let _ = DestroyWindow(app);
            }
            stop();
        })
        .join()
        .expect("itaskbarlist3 test thread panicked");
    }
    #[test]
    fn get_rect_and_guid_reuse_and_middle_double_click() {
        // Test GUID reuse from a new owner when previous owner window is dead.
        let g = GUID::from_u128(0x11223344_5566_7788_99aa_bbccddeeff00);
        let mut v = vec![];
        let mut m1 = msg(NIM_ADD, 100, 1, NIF_GUID | NIF_TIP, "v1");
        m1.nid.guid = g;
        assert!(apply(&mut v, &m1));
        let mut m2 = msg(NIM_ADD, 200, 1, NIF_GUID | NIF_TIP, "v2");
        m2.nid.guid = g;
        assert!(apply(&mut v, &m2));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].owner, 200);
        assert_eq!(v[0].tip, "v2");

        // Test real Windows Shell_NotifyIconGetRect against our tray host on a hidden desktop!
        std::thread::spawn(|| {
            use windows::Win32::UI::Shell::*;
            static SEEN_CLICKS: std::sync::Mutex<Vec<(usize, isize)>> = std::sync::Mutex::new(vec![]);
            const CB2: u32 = WM_APP + 77;
            unsafe extern "system" fn app_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
                if m == CB2 {
                    SEEN_CLICKS.lock().unwrap().push((wp.0, lp.0));
                    return LRESULT(0);
                }
                unsafe { DefWindowProcW(h, m, wp, lp) }
            }
            let desk = std::sync::Arc::new(crate::testdesk::HiddenDesktop::create(&format!("rtb_rect_{}", std::process::id())).expect("hidden desktop"));
            desk.enter().expect("enter hidden desktop");
            let _ = start(false, || {});
            set_rect_provider(|_owner, uid, _guid| {
                if uid == 9 { Some((1400, 1030, 1426, 1070)) } else { None }
            });
            let d2 = desk.clone();
            let got_rect = std::sync::Arc::new(std::sync::Mutex::new(None::<RECT>));
            let gr2 = got_rect.clone();
            let app_hw = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(0));
            let ah2 = app_hw.clone();
            let step = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
            let s2 = step.clone();
            let th = std::thread::spawn(move || unsafe {
                d2.enter().unwrap();
                let cls = windows::core::w!("RtbRectTestClient");
                let wc = WNDCLASSW { lpfnWndProc: Some(app_proc), lpszClassName: cls, ..Default::default() };
                RegisterClassW(&wc);
                let h = CreateWindowExW(WINDOW_EX_STYLE(0), cls, cls, WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap();
                ah2.store(h.0 as isize, Ordering::SeqCst);
                let mut nid = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 9, uFlags: NIF_MESSAGE | NIF_TIP, uCallbackMessage: CB2, ..Default::default() };
                let ok = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
                nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let ok2 = Shell_NotifyIconW(NIM_SETVERSION, &nid).as_bool();
                assert!(ok && ok2);
                let id = NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: h, uID: 9, guidItem: GUID::zeroed() };
                let r = Shell_NotifyIconGetRect(&id).expect("Shell_NotifyIconGetRect");
                *gr2.lock().unwrap() = Some(r);
                s2.store(1, Ordering::SeqCst);
                let mut m = MSG::default();
                while s2.load(Ordering::SeqCst) < 2 {
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = DestroyWindow(h);
            });
            assert!(crate::testdesk::pump_until(5000, || step.load(Ordering::SeqCst) >= 1));
            let r = got_rect.lock().unwrap().expect("rect received");
            assert_eq!((r.left, r.top, r.right, r.bottom), (1400, 1030, 1426, 1070));
            let hw = app_hw.load(Ordering::SeqCst);
            click(hw, 9, Click::Middle, 1413, 1050).unwrap();
            click(hw, 9, Click::Double, 1413, 1050).unwrap();
            assert!(crate::testdesk::pump_until(3000, || SEEN_CLICKS.lock().unwrap().len() >= 4));
            let c = SEEN_CLICKS.lock().unwrap().clone();
            assert_eq!(c[0].1 & 0xFFFF, WM_MBUTTONDOWN as isize);
            assert_eq!(c[1].1 & 0xFFFF, WM_MBUTTONUP as isize);
            assert_eq!(c[2].1 & 0xFFFF, WM_LBUTTONDBLCLK as isize);
            assert_eq!(c[3].1 & 0xFFFF, WM_LBUTTONUP as isize);
            step.store(2, Ordering::SeqCst);
            th.join().unwrap();
            stop();
        })
        .join()
        .expect("rect test panicked");
    }
}
