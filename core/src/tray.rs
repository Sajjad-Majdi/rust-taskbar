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
use std::cell::RefCell;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, PCWSTR};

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
    /// Our own copy (CopyIcon) of the overlay HICON, destroyed on replace/clear/stop.
    pub overlay_icon: isize,
    pub overlay_rev: u32,
}

#[derive(Clone, Debug)]
pub struct TrayIcon {
    pub owner: isize,
    pub uid: u32,
    pub guid: Option<GUID>,
    pub callback: u32,
    /// our own copy (CopyIcon), destroyed when the icon goes
    pub icon: isize,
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

struct Host {
    icons: Vec<TrayIcon>,
    badges: std::collections::HashMap<isize, WinBadge>,
    forward: bool,
    hwnd: HWND,
    on_change: Box<dyn Fn()>,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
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
            if t.icon != 0 {
                unsafe {
                    let _ = DestroyIcon(HICON(t.icon as *mut _));
                }
            }
            static REV: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
            t.rev = REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            t.icon = if nid.hicon != 0 { unsafe { CopyIcon(HICON(nid.hicon as i32 as isize as *mut _)).map(|h| h.0 as isize).unwrap_or(0) } } else { 0 };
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
            if idx.is_some() {
                return false; // Windows answers FALSE for a second add
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(HWND(owner as *mut _), Some(&mut pid)) };
            let mut t = TrayIcon { owner, uid: nid.uid, guid, callback: 0, icon: 0, rev: 0, tip: String::new(), hidden: false, version: 0, pid, exe: process_path(pid) };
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
                let t = icons.remove(i);
                if t.icon != 0 {
                    unsafe {
                        let _ = DestroyIcon(HICON(t.icon as *mut _));
                    }
                }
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
    (m == WM_COMMAND || m >= WM_USER) && m != taskbar_created_msg()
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
    let cb = HOST.with(|x| x.borrow_mut().as_mut().map(|x| std::mem::replace(&mut x.on_change, Box::new(|| {}))));
    if let Some(cb) = cb {
        cb();
        HOST.with(|x| {
            if let Some(x) = x.borrow_mut().as_mut() {
                x.on_change = cb;
            }
        });
    }
}

unsafe fn forward_taskband(m: u32, wp: WPARAM, lp: LPARAM) {
    let tb = HWND(EXPLORER_TASKBAND.get() as *mut _);
    if !tb.is_invalid() && unsafe { IsWindow(Some(tb)).as_bool() } {
        unsafe {
            let _ = PostMessageW(Some(tb), m, wp, lp);
        }
    }
}

fn apply_taskband(m: u32, wp: WPARAM, lp: LPARAM) -> bool {
    let target = wp.0 as isize;
    if target == 0 {
        return false;
    }
    HOST.with(|x| {
        let mut b = x.borrow_mut();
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
                if entry.overlay_icon != 0 {
                    unsafe {
                        let _ = DestroyIcon(HICON(entry.overlay_icon as *mut _));
                    }
                    entry.overlay_icon = 0;
                }
                if lp.0 != 0 {
                    entry.overlay_icon = unsafe { CopyIcon(HICON(lp.0 as *mut _)).map(|hi| hi.0 as isize).unwrap_or(0) };
                }
                static OREV: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
                entry.overlay_rev = OREV.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                true
            }
            _ => false,
        }
    })
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if matches!(m, WM_TB_PROGRESS_VAL | WM_TB_PROGRESS_STATE | WM_TB_OVERLAY_ICON | WM_TB_OVERLAY_DESC) {
            let changed = apply_taskband(m, wp, lp);
            if HOST.with(|x| x.borrow().as_ref().is_some_and(|x| x.forward)) {
                forward_taskband(m, wp, lp);
            }
            if changed {
                notify_host_change();
            }
            return LRESULT(0);
        }
        if for_explorer(m) && HOST.with(|x| x.borrow().as_ref().is_some_and(|x| x.forward)) {
            if let Some(r) = pass_on(h, m, wp, lp) {
                return r;
            }
        }
        if m == WM_COPYDATA && lp.0 != 0 {
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            let forward = HOST.with(|x| x.borrow().as_ref().is_some_and(|x| x.forward));
            let mut fwd_result = None;
            if forward {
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
                    let ok = HOST.with(|x| x.borrow_mut().as_mut().map(|x| apply(&mut x.icons, &d)).unwrap_or(false));
                    if ok {
                        notify_host_change();
                    }
                    return LRESULT(ok as isize);
                }
            }
            // app bar (0) and icon-rect (3) queries: Explorer's answer when forwarding, else "no"
            return LRESULT(fwd_result.unwrap_or(0) as isize);
        }
        DefWindowProcW(h, m, wp, lp)
    }
}

/// Start the host on this thread (the thread pumps messages). The window is never visible.
pub fn start(forward_to_explorer: bool, on_change: impl Fn() + 'static) -> Res<isize> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    if HOST.with(|x| x.borrow().is_some()) {
        return Err("the tray host already runs on this thread".into());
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
        HOST.with(|x| *x.borrow_mut() = Some(Host { icons: vec![], badges: std::collections::HashMap::new(), forward: forward_to_explorer, hwnd: h, on_change: Box::new(on_change) }));
        if forward_to_explorer {
            copy_props(h);
        }
        Ok(h.0 as isize)
    }
}

/// Keep our window first (call now and then from the bar; Explorer may raise its own).
/// Only touches Z-order when FindWindow("Shell_TrayWnd") no longer resolves to us.
pub fn keep_on_top() {
    if let Some((h, forward)) = HOST.with(|x| x.borrow().as_ref().map(|x| (x.hwnd, x.forward))) {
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

pub fn stop() {
    if let Some(h) = HOST.with(|x| x.borrow_mut().take()) {
        unsafe {
            for t in h.icons {
                if t.icon != 0 {
                    let _ = DestroyIcon(HICON(t.icon as *mut _));
                }
            }
            for (_, b) in h.badges {
                if b.overlay_icon != 0 {
                    let _ = DestroyIcon(HICON(b.overlay_icon as *mut _));
                }
            }
            for p in TRAY_PROPS {
                let _ = RemovePropW(h.hwnd, p);
            }
            let _ = DestroyWindow(h.hwnd);
        }
        EXPLORER_TASKBAND.set(0);
    }
}

/// Active ITaskbarList3 progress bars and overlay icons by window handle (dead windows pruned).
pub fn badges() -> std::collections::HashMap<isize, WinBadge> {
    HOST.with(|x| {
        let mut b = x.borrow_mut();
        let Some(h) = b.as_mut() else { return std::collections::HashMap::new() };
        h.badges.retain(|&hw, wb| {
            let alive = unsafe { IsWindow(Some(HWND(hw as *mut _))).as_bool() };
            let empty = wb.progress_state == TBPF_NOPROGRESS && wb.overlay_icon == 0;
            if (!alive || empty) && wb.overlay_icon != 0 {
                unsafe {
                    let _ = DestroyIcon(HICON(wb.overlay_icon as *mut _));
                }
                wb.overlay_icon = 0;
            }
            alive && !empty
        });
        h.badges.clone()
    })
}

/// Icons now (visible ones, in the order they came; dead owners dropped).
pub fn icons() -> Vec<TrayIcon> {
    HOST.with(|x| {
        let mut b = x.borrow_mut();
        let Some(h) = b.as_mut() else { return vec![] };
        // an app that died without removing its icon: drop our copy of the icon too
        h.icons.retain(|t| {
            let alive = unsafe { IsWindow(Some(HWND(t.owner as *mut _))).as_bool() };
            if !alive && t.icon != 0 {
                unsafe {
                    let _ = DestroyIcon(HICON(t.icon as *mut _));
                }
            }
            alive
        });
        h.icons.iter().filter(|t| !t.hidden).cloned().collect()
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    Right,
    Double,
}

/// Tell the app its icon was clicked at screen point (x, y), the way Explorer does for its version.
pub fn click(owner: isize, uid: u32, how: Click, x: i32, y: i32) -> Res<()> {
    let t = HOST.with(|h| h.borrow().as_ref().and_then(|h| h.icons.iter().find(|t| t.owner == owner && t.uid == uid).cloned())).ok_or("no such tray icon")?;
    if t.callback == 0 {
        return Err("the icon has no callback".into());
    }
    let hw = HWND(t.owner as *mut _);
    const NIN_SELECT: u32 = WM_USER;
    let msgs: &[u32] = match how {
        Click::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
        Click::Double => &[WM_LBUTTONDBLCLK],
        Click::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
    };
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(t.pid);
        for &m in msgs {
            let (wp, lp) = if t.version >= 4 {
                // v4: wParam = anchor point, lParam = LOWORD event, HIWORD icon id
                (((y as u32 & 0xFFFF) << 16 | (x as u32 & 0xFFFF)) as usize, ((t.uid & 0xFFFF) << 16 | (m & 0xFFFF)) as isize)
            } else {
                if m == NIN_SELECT || m == WM_CONTEXTMENU {
                    continue; // old apps know only mouse messages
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
}
