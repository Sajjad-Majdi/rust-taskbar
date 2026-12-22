//! Windows virtual desktops (Task View desktops) for the bar: list them, show the current one, switch, add,
//! close, and get told when they change.
//! The list comes from the registry (HKCU ...\Explorer\VirtualDesktops). Windows has no public API to switch
//! desktops, so every change sends the real Windows shortcut with SendInput (Ctrl+Win+Left/Right, Ctrl+Win+D,
//! Ctrl+Win+F4, Win+Tab). Every change takes `Mode`; DryRun sends nothing and only describes the plan.
//! The synthetic keys carry `INPUT_TAG` in dwExtraInfo and are marked injected by Windows, so the bar's own
//! low-level hook (winkey.rs) ignores them. The send functions sleep, so call them off the UI thread.
use crate::settings::Mode;
use crate::util::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::core::PCWSTR;

/// One virtual desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Desk {
    /// the desktop GUID as 16 raw registry bytes
    pub id: [u8; 16],
    /// the name the user gave it, or "Desktop N"
    pub name: String,
}

const KEY_ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";
/// Marks every key this module sends ("RTBD" in ASCII).
const INPUT_TAG: usize = 0x5254_4244;
/// Pause between two desktop steps.
const STEP_GAP: Duration = Duration::from_millis(60);

const VK_CTRL: u16 = 0x11;
const VK_LWIN_: u16 = 0x5B;
const VK_LEFT_: u16 = 0x25;
const VK_RIGHT_: u16 = 0x27;
const VK_D_: u16 = 0x44;
const VK_F4_: u16 = 0x73;
const VK_TAB_: u16 = 0x09;

/// How many synthetic key events SendInput took so far (tests use it to prove DryRun sends nothing).
static SENT: AtomicUsize = AtomicUsize::new(0);

// ---------------------------------------------------------------------------------------------------------------
// pure parts: bytes in, result out

/// The GUID text Windows uses for a desktop key: uppercase, braces, first three fields little-endian.
pub fn guid_text(id: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([id[0], id[1], id[2], id[3]]);
    let d2 = u16::from_le_bytes([id[4], id[5]]);
    let d3 = u16::from_le_bytes([id[6], id[7]]);
    format!(
        "{{{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        id[8], id[9], id[10], id[11], id[12], id[13], id[14], id[15]
    )
}

/// One desktop alone: what the bar shows when the registry gives nothing usable.
fn fallback() -> (Vec<Desk>, usize) {
    (vec![Desk { id: [0; 16], name: "Desktop 1".to_string() }], 0)
}

/// Build the list from the raw registry bytes.
/// `ids` is VirtualDesktopIDs (16 bytes per desktop), `current` is CurrentVirtualDesktop (16 bytes),
/// `name_of` gives the user's name for a GUID text, if there is one.
/// Empty or odd-length `ids` gives one "Desktop 1". When `current` is missing or not in the list, the list
/// stays and the current index is 0.
pub fn parse(ids: &[u8], current: &[u8], name_of: impl Fn(&str) -> Option<String>) -> (Vec<Desk>, usize) {
    if ids.is_empty() || ids.len() % 16 != 0 {
        return fallback();
    }
    let desks: Vec<Desk> = ids
        .chunks_exact(16)
        .enumerate()
        .map(|(i, c)| {
            let mut id = [0u8; 16];
            id.copy_from_slice(c);
            let name = name_of(&guid_text(&id)).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Desktop {}", i + 1));
            Desk { id, name }
        })
        .collect();
    let cur = if current.len() == 16 { desks.iter().position(|d| d.id[..] == *current).unwrap_or(0) } else { 0 };
    (desks, cur)
}

/// The key steps from desktop `cur` to desktop `target`. Each step is one Ctrl+Win+Right (or Left) press:
/// (virtual key, down) events: Ctrl down, LWin down, arrow down, arrow up, LWin up, Ctrl up.
/// Empty when `cur == target`.
pub fn key_plan(cur: usize, target: usize) -> Vec<Vec<(u16, bool)>> {
    if cur == target {
        return Vec::new();
    }
    let (arrow, n) = if target > cur { (VK_RIGHT_, target - cur) } else { (VK_LEFT_, cur - target) };
    (0..n).map(|_| chord(&[VK_CTRL, VK_LWIN_], arrow)).collect()
}

/// Hold the modifiers, tap the key, release the modifiers in reverse order.
fn chord(mods: &[u16], key: u16) -> Vec<(u16, bool)> {
    let mut v: Vec<(u16, bool)> = mods.iter().map(|&m| (m, true)).collect();
    v.push((key, true));
    v.push((key, false));
    v.extend(mods.iter().rev().map(|&m| (m, false)));
    v
}

fn key_name(vk: u16) -> &'static str {
    match vk {
        VK_CTRL => "Ctrl",
        VK_LWIN_ => "Win",
        VK_LEFT_ => "Left",
        VK_RIGHT_ => "Right",
        VK_D_ => "D",
        VK_F4_ => "F4",
        VK_TAB_ => "Tab",
        _ => "?",
    }
}

/// "Ctrl+Win+Right" for one step.
fn step_text(step: &[(u16, bool)]) -> String {
    let names: Vec<&str> = step.iter().filter(|(_, down)| *down).map(|(vk, _)| key_name(*vk)).collect();
    names.join("+")
}

// ---------------------------------------------------------------------------------------------------------------
// registry

fn read_raw(sub: &str, name: &str, flags: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let (s, n) = (wide(sub), wide(name));
    let mut size = 0u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, PCWSTR(s.as_ptr()), PCWSTR(n.as_ptr()), flags, None, None, Some(&mut size)) != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(HKEY_CURRENT_USER, PCWSTR(s.as_ptr()), PCWSTR(n.as_ptr()), flags, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        buf.truncate(size as usize);
        Some(buf)
    }
}

/// The user's name for a desktop (REG_SZ), present only after a rename.
fn read_name(guid: &str) -> Option<String> {
    let bytes = read_raw(&format!(r"{KEY_ROOT}\Desktops\{guid}"), "Name", RRF_RT_REG_SZ)?;
    let w: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(from_wide(&w))
}

/// The desktops in order and the index of the current one. Never panics; falls back to one "Desktop 1".
pub fn list() -> (Vec<Desk>, usize) {
    let ids = read_raw(KEY_ROOT, "VirtualDesktopIDs", RRF_RT_REG_BINARY).unwrap_or_default();
    let cur = read_raw(KEY_ROOT, "CurrentVirtualDesktop", RRF_RT_REG_BINARY).unwrap_or_default();
    parse(&ids, &cur, read_name)
}

// ---------------------------------------------------------------------------------------------------------------
// synthetic input (SYNTHETIC: these are not real key presses; DryRun never reaches this code)

/// Send one step as a single SendInput call. Arrow keys need the extended-key flag.
fn send_step(step: &[(u16, bool)]) -> Result<(), String> {
    let inputs: Vec<INPUT> = step
        .iter()
        .map(|&(vk, down)| {
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            if (VK_LEFT_..=0x28).contains(&vk) {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: INPUT_TAG } } }
        })
        .collect();
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) } as usize;
    SENT.fetch_add(sent, Ordering::Relaxed);
    if sent == inputs.len() { Ok(()) } else { Err(format!("SendInput took {sent} of {} key events", inputs.len())) }
}

/// Run the steps with Apply, or only describe them with DryRun.
fn run(what: &str, steps: Vec<Vec<(u16, bool)>>, mode: Mode) -> Result<String, String> {
    let text = steps.iter().map(|s| step_text(s)).collect::<Vec<_>>().join(", ");
    if mode == Mode::DryRun {
        return Ok(format!("dry run: {what}: {text} ({} step(s), nothing sent)", steps.len()));
    }
    for (i, step) in steps.iter().enumerate() {
        if i > 0 {
            std::thread::sleep(STEP_GAP);
        }
        send_step(step)?;
    }
    Ok(format!("{what}: {text}"))
}

/// Go to desktop `target` (0-based) by pressing Ctrl+Win+Left/Right the needed number of times.
/// Error when `target` is out of range. Sleeps about 60 ms between steps: call it off the UI thread.
pub fn switch_to(target: usize, mode: Mode) -> Result<String, String> {
    let (desks, cur) = list();
    if target >= desks.len() {
        return Err(format!("desktop {target} is out of range (there are {})", desks.len()));
    }
    let plan = key_plan(cur, target);
    if plan.is_empty() {
        return Ok(format!("already on desktop {} ({})", target + 1, desks[target].name));
    }
    run(&format!("switch desktop {} to {}", cur + 1, target + 1), plan, mode)
}

/// Add a new desktop and go to it (Ctrl+Win+D).
pub fn create(mode: Mode) -> Result<String, String> {
    run("new desktop", vec![chord(&[VK_CTRL, VK_LWIN_], VK_D_)], mode)
}

/// Close the current desktop (Ctrl+Win+F4). Its windows move to the desktop before it.
pub fn close_current(mode: Mode) -> Result<String, String> {
    run("close current desktop", vec![chord(&[VK_CTRL, VK_LWIN_], VK_F4_)], mode)
}

/// Open Task View (Win+Tab).
pub fn task_view(mode: Mode) -> Result<String, String> {
    run("task view", vec![chord(&[VK_LWIN_], VK_TAB_)], mode)
}

// ---------------------------------------------------------------------------------------------------------------
// is a window on the current desktop?

/// One IVirtualDesktopManager per thread, with COM started on that thread first. The manager drops before the
/// COM guard (field order).
struct Vdm {
    mgr: Option<IVirtualDesktopManager>,
    _com: Com,
}

thread_local! {
    static VDM: RefCell<Vdm> = RefCell::new(Vdm { mgr: None, _com: Com::init() });
}

/// True when the window is on the current virtual desktop. True on any error, so no window is ever hidden
/// because of a failure here.
pub fn on_current(hwnd: isize) -> bool {
    VDM.with(|v| {
        let mut v = v.borrow_mut();
        // twice at most: a manager from before an Explorer restart answers only errors and is made again
        for _ in 0..2 {
            if v.mgr.is_none() {
                v.mgr = unsafe { CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_ALL) }.ok();
            }
            let Some(m) = &v.mgr else { return true };
            match unsafe { m.IsWindowOnCurrentVirtualDesktop(HWND(hwnd as *mut _)) } {
                Ok(b) => return b.as_bool(),
                // RPC_E_DISCONNECTED, CO_E_OBJNOTCONNECTED, RPC_E_SERVER_DIED(_DNE), RPC_S_SERVER_UNAVAILABLE,
                // RPC_S_CALL_FAILED: the other side is gone. Anything else is about this window only
                Err(e) if matches!(e.code().0 as u32, 0x8001_0108 | 0x8004_01FD | 0x8001_0007 | 0x8001_0012 | 0x8007_06BA | 0x8007_06BE) => v.mgr = None,
                Err(_) => return true,
            }
        }
        true
    })
}

// ---------------------------------------------------------------------------------------------------------------
// change watcher

/// Call `notify` every time the desktop list, the current desktop or a name changes. Runs on its own thread.
/// If the key cannot be opened or a call fails, it waits 2 s and tries again; it never spins.
pub fn watch(notify: impl Fn() + Send + 'static) {
    let _ = std::thread::Builder::new().name("vdesk-watch".into()).spawn(move || {
        loop {
            watch_once(&notify);
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

/// Watch until something fails, then return so the caller can pause and retry.
fn watch_once(notify: &dyn Fn()) {
    unsafe {
        let sub = wide(KEY_ROOT);
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), Some(0), KEY_NOTIFY, &mut hk) != ERROR_SUCCESS {
            return;
        }
        let ev: HANDLE = match CreateEventW(None, false, false, PCWSTR::null()) {
            Ok(h) => h,
            Err(_) => {
                let _ = RegCloseKey(hk);
                return;
            }
        };
        loop {
            if RegNotifyChangeKeyValue(hk, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, Some(ev), true) != ERROR_SUCCESS {
                break;
            }
            if WaitForSingleObject(ev, INFINITE) != WAIT_OBJECT_0 {
                break;
            }
            notify();
        }
        let _ = CloseHandle(ev);
        let _ = RegCloseKey(hk);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: [u8; 32] = [
        0x8D, 0x2E, 0x78, 0x6E, 0x97, 0x33, 0xFA, 0x41, 0x89, 0xBD, 0x8A, 0x55, 0xCE, 0xB4, 0xD6, 0xBE, 0xDF, 0xEA, 0x0C, 0xC4, 0xF9, 0xDE, 0x7B, 0x48, 0x97, 0x35, 0x59, 0x83, 0xF9, 0x67, 0x54, 0x41,
    ];

    fn no_names(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn parses_real_bytes() {
        let (d, cur) = parse(&IDS, &IDS[..16], no_names);
        assert_eq!(d.len(), 2);
        assert_eq!(cur, 0);
        assert_eq!(d[0].name, "Desktop 1");
        assert_eq!(d[1].name, "Desktop 2");
    }

    #[test]
    fn current_second() {
        let (_, cur) = parse(&IDS, &IDS[16..], no_names);
        assert_eq!(cur, 1);
    }

    #[test]
    fn guid_text_is_windows_style() {
        let (d, _) = parse(&IDS, &IDS[..16], no_names);
        assert_eq!(guid_text(&d[0].id), "{6E782E8D-3397-41FA-89BD-8A55CEB4D6BE}");
    }

    #[test]
    fn user_name_wins() {
        let (d, _) = parse(&IDS, &IDS[..16], |g| if g == "{6E782E8D-3397-41FA-89BD-8A55CEB4D6BE}" { Some(" Work ".into()) } else { None });
        assert_eq!(d[0].name, "Work");
        assert_eq!(d[1].name, "Desktop 2");
    }

    #[test]
    fn broken_input_falls_back() {
        for (ids, cur) in [(&IDS[..17], &IDS[..16]), (&IDS[..0], &IDS[..16])] {
            let (d, c) = parse(ids, cur, no_names);
            assert_eq!(d.len(), 1);
            assert_eq!(d[0].name, "Desktop 1");
            assert_eq!(c, 0);
        }
        // current not in the list: the list stays, current is 0
        let (d, c) = parse(&IDS, &[7u8; 16], no_names);
        assert_eq!((d.len(), c), (2, 0));
        let (d, c) = parse(&IDS, &[], no_names);
        assert_eq!((d.len(), c), (2, 0));
    }

    #[test]
    fn key_plans() {
        let right = key_plan(0, 2);
        assert_eq!(right.len(), 2);
        assert!(right.iter().all(|s| s.len() == 6 && s[2] == (VK_RIGHT_, true) && s[3] == (VK_RIGHT_, false)));
        assert_eq!(right[0][0], (VK_CTRL, true));
        assert_eq!(right[0][1], (VK_LWIN_, true));
        assert_eq!(right[0][4], (VK_LWIN_, false));
        assert_eq!(right[0][5], (VK_CTRL, false));
        let left = key_plan(2, 0);
        assert_eq!(left.len(), 2);
        assert!(left.iter().all(|s| s[2] == (VK_LEFT_, true)));
        assert!(key_plan(1, 1).is_empty());
    }

    #[test]
    fn dry_run_sends_nothing() {
        let before = SENT.load(Ordering::Relaxed);
        assert!(switch_to(0, Mode::DryRun).is_ok());
        assert!(switch_to(usize::MAX, Mode::DryRun).is_err());
        assert!(create(Mode::DryRun).is_ok());
        assert!(close_current(Mode::DryRun).is_ok());
        assert!(task_view(Mode::DryRun).is_ok());
        assert!(run("x", key_plan(0, 3), Mode::DryRun).unwrap().contains("nothing sent"));
        assert_eq!(SENT.load(Ordering::Relaxed), before);
    }

    #[test]
    fn list_never_panics() {
        let (d, c) = list();
        assert!(!d.is_empty() && c < d.len());
    }
}
