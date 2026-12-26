//! Win key: pressed and released alone, it opens our launcher instead of Start. Win + any other key stays
//! Windows' own (Win+E, Win+D, Win+Shift+S ...). Approach from Win Tools' winkey.rs: a WH_KEYBOARD_LL hook that
//! only watches; when Win is let go alone, a harmless key (0xE8) is sent first so Windows does not open Start.
//!
//! SAFETY: the hook is installed only by the bar when started with `--win-key` (never by tests or probes). The
//! decision logic is a pure state machine (`WinKey`), tested on its own.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Modifier bitmask passed in LPARAM for Win+number shortcuts.
pub const MOD_SHIFT: usize = 1;
pub const MOD_CTRL: usize = 2;
pub const MOD_ALT: usize = 4;

/// Named Win+ hotkey action codes passed in WPARAM (1..=10 are dock slots 1..=9 and 0).
pub const ACT_SEARCH: usize = 100;
pub const ACT_QUICK: usize = 101;
pub const ACT_BAR_FOCUS: usize = 102;
pub const ACT_TRAY_FOCUS: usize = 103;
pub const ACT_CALENDAR: usize = 104;
pub const ACT_WINX: usize = 105;
/// Windows' own Start menu came to the front
pub const ACT_WIN_START: usize = 106;
/// Win+V: the clipboard list (only while the bar has it on, see `set_features`)
pub const ACT_CLIP: usize = 107;
/// Alt+Tab: the window switcher opens, or goes one on (LPARAM 1: Shift, one back)
pub const ACT_SWITCH: usize = 108;
/// a key while the switcher is open (LPARAM: the virtual key, | 1 << 16 with Shift)
pub const ACT_SWITCH_KEY: usize = 109;
/// the switcher ends: Alt let go (LPARAM 1: go to the chosen window) or Esc (0)
pub const ACT_SWITCH_END: usize = 110;
/// Print Screen or Win+Shift+S: a screenshot is on its way to the clipboard
pub const ACT_SNAP: usize = 111;

/// What the bar wants from the hook beyond the Win key.
pub const FEAT_CLIP: u32 = 1;
pub const FEAT_SWITCH: u32 = 2;
static FEATURES: AtomicU32 = AtomicU32::new(0);
/// The switcher is open: the keys go to it.
static SWITCHING: AtomicBool = AtomicBool::new(false);

/// Which of Win+V and Alt+Tab the bar takes over (FEAT_* bits).
pub fn set_features(bits: u32) {
    FEATURES.store(bits, Ordering::SeqCst);
    if bits & FEAT_SWITCH == 0 {
        SWITCHING.store(false, Ordering::SeqCst);
    }
}

/// The bar closed its switcher by itself (a click): the keys are the apps' again.
pub fn end_switching() {
    SWITCHING.store(false, Ordering::SeqCst);
}

/// What a key means to the open switcher: None for the keys that pass (Shift, Ctrl, Alt itself).
pub fn switcher_key(vk: u32) -> Option<u32> {
    match vk {
        0x10 | 0x11 | 0x12 | 0xA0..=0xA5 | 0x5B | 0x5C => None,
        _ => Some(vk),
    }
}

/// Marks every key the bar itself sends ("RTBD" in ASCII, in dwExtraInfo): the hook leaves those alone. Keys other
/// programs send (on-screen keyboard, remote desktop, key remapper) count like real ones.
pub const OWN_TAG: usize = 0x5254_4244;

#[derive(Default, Debug)]
pub struct WinKey {
    down: bool,
    other: bool,
    /// which Win VK started this press (0x5B or 0x5C); pressing the other Win key counts as a combo
    win_vk: u32,
    /// time (ms) of the last Win key-down
    last: u32,
    /// time (ms) of the last other key, and until when a release alone counts as a tap (see `feed_at`)
    key: u32,
    young: Option<u32>,
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    /// let the key through untouched
    Pass,
    /// Win was released alone: mask Start, let the release through, open the launcher
    OpenLauncher,
}

impl WinKey {
    /// One key event (virtual key, down?, sent by the bar itself?).
    pub fn feed(&mut self, vk: u32, down: bool, own: bool) -> Decision {
        let t = self.last;
        self.feed_at(vk, down, own, t)
    }

    /// One key event at time `t` (ms, the hook's own clock). A Win key-down more than a second after the last one
    /// is a new press even when no key-up was seen (Win+L goes to the lock screen and the release is lost; the
    /// next tap used to pass through and open Windows' own Start).
    pub fn feed_at(&mut self, vk: u32, down: bool, own: bool, t: u32) -> Decision {
        let is_win = vk == VK_LWIN.0 as u32 || vk == VK_RWIN.0 as u32;
        if own {
            // Our own mask key is only sent after Win is let go, or when the press is already a combo, so it never
            // counts wrongly; our own Win key changes nothing. (Another program's sent keys come through below: a
            // helper that swallows E of Win+E and sends 0xE8 still makes it a combo.)
            if !is_win && down && self.down {
                self.other = true;
            }
            return Decision::Pass;
        }
        if is_win {
            if down {
                if !self.down || t.wrapping_sub(self.last) > 1000 {
                    self.down = true;
                    self.other = false;
                    self.win_vk = vk;
                } else if self.win_vk != 0 && self.win_vk != vk {
                    // LWin + RWin pressed together is not a single Win tap
                    self.other = true;
                }
                self.last = t;
                return Decision::Pass;
            }
            // Right after sign-in the PC is so busy that Windows gives a key-down to the hook too late, or not at all;
            // its release alone then opened Windows' own Start (Sajjad 2026-12-25). Only then: later a release
            // without a press belongs to a combo in a window we may not hear (an administrator's)
            let missed = !self.down && self.young.is_some_and(|t0| t.wrapping_sub(t0) < YOUNG_MS) && t.wrapping_sub(self.key) > 1000 && t.wrapping_sub(self.last) > 1000;
            let alone = self.down && !self.other || missed;
            self.last = t;
            self.down = false;
            self.win_vk = 0;
            return if alone { Decision::OpenLauncher } else { Decision::Pass };
        }
        if down {
            self.key = t;
            self.other |= self.down;
        }
        Decision::Pass
    }
}

/// How long after its start the hook forgives a key-down it did not hear.
const YOUNG_MS: u32 = 90_000;

static STATE: Mutex<WinKey> = Mutex::new(WinKey { down: false, other: false, win_vk: 0, last: 0, key: 0, young: None });
static TARGET: AtomicIsize = AtomicIsize::new(0);
static MSG: AtomicU32 = AtomicU32::new(0);

/// Classify a key pressed while Win is held (`mods`: bitmask of MOD_SHIFT/MOD_CTRL/MOD_ALT).
/// Returns `Some((wparam_action, lparam_mods))` for taskbar shortcuts we own, `None` to pass to Windows.
pub fn classify_win_combo(vk: u32, mods: usize) -> Option<(usize, usize)> {
    // Win + [Shift | Ctrl | Alt | Ctrl+Shift] + 1..9, 0 (slot 1..=10)
    let digit_slot = match vk {
        0x31..=0x39 => Some((vk - 0x30) as usize),
        0x30 => Some(10),
        _ => None,
    };
    if let Some(slot) = digit_slot {
        let valid_mod = matches!(mods, 0 | MOD_SHIFT | MOD_CTRL | MOD_ALT | 3); // 3 = MOD_SHIFT | MOD_CTRL
        return valid_mod.then_some((slot, mods));
    }
    if mods != 0 {
        return None;
    }
    match vk {
        0x53 => Some((ACT_SEARCH, 0)),     // Win+S (Win+Shift+S stays Snipping Tool)
        0x41 => Some((ACT_QUICK, 0)),      // Win+A
        0x54 => Some((ACT_BAR_FOCUS, 0)),  // Win+T
        0x42 => Some((ACT_TRAY_FOCUS, 0)), // Win+B
        0x4E => Some((ACT_CALENDAR, 0)),   // Win+N
        0x58 => Some((ACT_WINX, 0)),       // Win+X
        _ => None,
    }
}

fn mask_start() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: OWN_TAG } } };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

/// Is the desktop (or our own bar) in front? Then Ctrl+F belongs to no app.
fn desktop_in_front() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() {
        return false;
    }
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    is_desktop_class(&class)
}

/// The window classes of the desktop, the Windows taskbar and our own bar.
pub fn is_desktop_class(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "RustTaskbarBar" | "RustTaskbarMain")
}

/// Per-VK eaten flags (supports overlapping presses and swallows matching key-up without leaking).
static EATEN: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];

fn reset_state() {
    if let Ok(mut s) = STATE.lock() {
        *s = WinKey { young: Some(unsafe { windows::Win32::System::SystemInformation::GetTickCount() }), ..WinKey::default() };
    }
    for e in &EATEN {
        e.store(false, Ordering::SeqCst);
    }
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let m = wp.0 as u32;
        let down = m == WM_KEYDOWN || m == WM_SYSKEYDOWN;
        let own = k.flags.0 & LLKHF_INJECTED.0 != 0 && k.dwExtraInfo == OWN_TAG;
        let vki = (k.vkCode as usize) & 0xFF;

        // Swallow repeat key-downs and the matching key-up for any key we ate (never leak orphan WM_KEYUP).
        if !own && k.vkCode < 256 && EATEN[vki].load(Ordering::SeqCst) {
            if !down {
                EATEN[vki].store(false, Ordering::SeqCst);
            }
            return LRESULT(1);
        }

        // the window switcher: Alt+Tab opens it; while it is open, every key but the modifiers is its own, and
        // letting Alt go ends it (a harmless key first, so the app in front does not open its menu)
        let feats = FEATURES.load(Ordering::SeqCst);
        let alt = k.flags.0 & LLKHF_ALTDOWN.0 != 0;
        let is_alt = matches!(k.vkCode, 0x12 | 0xA4 | 0xA5);
        // Alt's release can be lost (the lock screen, a UAC prompt): a key while Alt is not really held ends it,
        // so the keys are never kept from the apps
        if SWITCHING.load(Ordering::SeqCst) && !is_alt && unsafe { GetAsyncKeyState(VK_MENU.0 as i32) } >= 0 {
            SWITCHING.store(false, Ordering::SeqCst);
            tell(ACT_SWITCH_END, 0);
        }
        if !own && SWITCHING.load(Ordering::SeqCst) {
            if is_alt && !down {
                SWITCHING.store(false, Ordering::SeqCst);
                mask_start();
                tell(ACT_SWITCH_END, 1);
            } else if down && k.vkCode == 0x1B {
                // the switcher closes; the keys stay its own until Alt is let go (then nothing more happens)
                EATEN[vki].store(true, Ordering::SeqCst);
                tell(ACT_SWITCH_END, 0);
                return LRESULT(1);
            } else if down && let Some(v) = switcher_key(k.vkCode) {
                let shift = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 };
                EATEN[vki].store(true, Ordering::SeqCst);
                if v == 0x09 {
                    tell(ACT_SWITCH, shift as usize);
                } else {
                    tell(ACT_SWITCH_KEY, v as usize | (shift as usize) << 16);
                }
                return LRESULT(1);
            }
        } else if !own && down && k.vkCode == 0x09 && alt && feats & FEAT_SWITCH != 0 && unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) >= 0 && GetAsyncKeyState(VK_RWIN.0 as i32) >= 0 && GetAsyncKeyState(VK_CONTROL.0 as i32) >= 0 } {
            let shift = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 };
            SWITCHING.store(true, Ordering::SeqCst);
            EATEN[vki].store(true, Ordering::SeqCst);
            tell(ACT_SWITCH, shift as usize);
            return LRESULT(1);
        }
        // Print Screen: a screenshot comes (it passes on to Windows)
        if !own && down && k.vkCode == 0x2C {
            tell(ACT_SNAP, 0);
        }

        // Ctrl+F with the desktop in front: our search (100); in any app Ctrl+F stays the app's
        if k.vkCode == 0x46 && !own && down && desktop_in_front() {
            let ctrl = unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 };
            let other = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 || GetAsyncKeyState(VK_MENU.0 as i32) < 0 || GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0 };
            if ctrl && !other {
                EATEN[vki].store(true, Ordering::SeqCst);
                tell(ACT_SEARCH, 0);
                return LRESULT(1);
            }
        }

        if down && !own && k.vkCode < 256 {
            let win_down = STATE.lock().map(|s| s.down).unwrap_or(false)
                && unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0 };
            if win_down {
                let mut mods = 0usize;
                unsafe {
                    if GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 {
                        mods |= MOD_SHIFT;
                    }
                    if GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 {
                        mods |= MOD_CTRL;
                    }
                    if GetAsyncKeyState(VK_MENU.0 as i32) < 0 {
                        mods |= MOD_ALT;
                    }
                }
                // Win+Shift+S stays Windows' Snipping Tool; the bar only knows a picture is coming
                if k.vkCode == 0x53 && mods == MOD_SHIFT {
                    tell(ACT_SNAP, 0);
                }
                // Win+V: our clipboard list, when it is on
                let clip = (k.vkCode == 0x56 && mods == 0 && feats & FEAT_CLIP != 0).then_some((ACT_CLIP, 0));
                if let Some((act, act_mods)) = clip.or_else(|| classify_win_combo(k.vkCode, mods)) {
                    if let Ok(mut s) = STATE.lock() {
                        s.other = true;
                    }
                    EATEN[vki].store(true, Ordering::SeqCst);
                    mask_start();
                    tell(act, act_mods);
                    return LRESULT(1);
                }
            }
        }
        let d = STATE.lock().map(|mut s| s.feed_at(k.vkCode, down, own, k.time)).unwrap_or(Decision::Pass);
        if d == Decision::OpenLauncher {
            mask_start();
            tell(0, 0);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// Say it to the bar. Before the bar has its window only a lone tap is kept for it.
fn tell(act: usize, mods: usize) {
    let h = TARGET.load(Ordering::SeqCst);
    if h == 0 {
        EARLY.store(act == 0, Ordering::SeqCst);
        return;
    }
    unsafe {
        let _ = PostMessageW(Some(HWND(h as *mut _)), MSG.load(Ordering::SeqCst), WPARAM(act), LPARAM(mods as isize));
    }
}

/// A tap came before the bar was there.
static EARLY: AtomicBool = AtomicBool::new(false);

/// The bar is ready: from now on it hears the keys, and first the tap that came too early.
pub fn set_target(target: HWND) {
    TARGET.store(target.0 as isize, Ordering::SeqCst);
    if EARLY.swap(false, Ordering::SeqCst) {
        tell(0, 0);
    }
}

use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};

thread_local! {
    /// Explorer's process, and the hook that tells when it shows a window
    static SHELL: std::cell::Cell<(u32, HWINEVENTHOOK)> = const { std::cell::Cell::new((0, HWINEVENTHOOK(std::ptr::null_mut()))) };
}

/// Listen to the windows of the Explorer that runs now (it may have come after us, or started again).
fn follow_shell() {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
    let (old, hook) = SHELL.get();
    if pid == 0 || pid == old {
        return;
    }
    unsafe {
        if !hook.0.is_null() {
            let _ = UnhookWinEvent(hook);
        }
        SHELL.set((pid, SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(shown), pid, 0, WINEVENT_OUTOFCONTEXT)));
    }
}

/// Windows' own language list, which it shows while Alt is held for Alt+Shift: it stood on top of our bar, whose
/// language mark says the same (Sajjad 2026-12-25). With Win+Space it was asked for, so then it stays.
unsafe extern "system" fn shown(_: HWINEVENTHOOK, _: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || crate::util::class_name(h) != "Shell_InputSwitchTopLevelWindow" {
        return;
    }
    let win = unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) < 0 || GetAsyncKeyState(VK_RWIN.0 as i32) < 0 };
    if !win {
        unsafe {
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::SeqCst) {
            crate::taskbar::log("Windows' language list hidden (Alt+Shift)");
        }
    }
}

/// Windows' own Start menu in front (Ctrl+Esc, or a tap that Windows did not show to the hook).
unsafe extern "system" fn front(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    follow_shell();
    if crate::util::class_name(h) != "Windows.UI.Core.CoreWindow" {
        return;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if crate::util::process_path(pid).to_lowercase().ends_with("\\startmenuexperiencehost.exe") {
        tell(ACT_WIN_START, 0);
    }
}

/// Install the hook on this thread (it must pump messages); `msg` is posted to `target` when Win is tapped alone.
pub fn install(target: HWND, msg: u32) -> Option<HHOOK> {
    reset_state();
    TARGET.store(target.0 as isize, Ordering::SeqCst);
    MSG.store(msg, Ordering::SeqCst);
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok()?;
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(inst.into()), 0).ok()
    }
}

pub fn uninstall(h: HHOOK) {
    unsafe {
        let _ = UnhookWindowsHookEx(h);
    }
}

/// The hook on a thread of its own with its own message loop: every key press of every app waits for the
/// hook's thread, so it must never be the bar's UI thread (a slow call there lagged all typing, and Windows
/// drops a hook that times out). Returns the thread and its id (stop with `stop_thread`).
pub fn start_thread(target: HWND, msg: u32) -> Option<(std::thread::JoinHandle<()>, u32)> {
    let target = target.0 as isize;
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::spawn(move || {
        let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        // it does almost nothing, but at once: Windows passes a key on without us when the answer takes too long
        unsafe {
            use windows::Win32::System::Threading::*;
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        }
        let hook = install(HWND(target as *mut _), msg);
        let _ = tx.send(hook.is_some().then_some(tid));
        let Some(h) = hook else { return };
        follow_shell();
        let seen = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(front), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
        let mut m = MSG::default();
        unsafe {
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        unsafe {
            let _ = UnhookWinEvent(seen);
            let _ = UnhookWinEvent(SHELL.get().1);
        }
        uninstall(h);
    });
    match rx.recv().ok().flatten() {
        Some(tid) => Some((t, tid)),
        None => {
            let _ = t.join();
            None
        }
    }
}

/// End the hook's thread (the hook goes with it).
pub fn stop_thread(t: std::thread::JoinHandle<()>, tid: u32) {
    unsafe {
        let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
    }
    let _ = t.join();
}

#[cfg(test)]
mod tests {
    use super::*;
    const WIN: u32 = 0x5B;
    const E: u32 = 0x45;
    #[test]
    fn the_switcher_keeps_its_keys() {
        assert_eq!(switcher_key(0x09), Some(0x09));
        assert_eq!(switcher_key(0x41), Some(0x41));
        assert_eq!(switcher_key(0x2E), Some(0x2E));
        for vk in [0x10, 0x11, 0x12, 0xA0, 0xA1, 0xA4, 0xA5, 0x5B] {
            assert_eq!(switcher_key(vk), None);
        }
    }
    #[test]
    fn win_alone_opens_launcher() {
        let mut w = WinKey::default();
        assert_eq!(w.feed(WIN, true, false), Decision::Pass);
        assert_eq!(w.feed(WIN, true, false), Decision::Pass); // auto-repeat
        assert_eq!(w.feed(WIN, false, false), Decision::OpenLauncher);
    }
    #[test]
    fn win_combos_stay_windows_own() {
        let mut w = WinKey::default();
        w.feed(WIN, true, false);
        w.feed(E, true, false);
        w.feed(E, false, false);
        assert_eq!(w.feed(WIN, false, false), Decision::Pass);
        // next tap alone works again
        w.feed(WIN, true, false);
        assert_eq!(w.feed(WIN, false, false), Decision::OpenLauncher);
    }
    #[test]
    fn lost_release_does_not_stick() {
        let mut w = WinKey::default();
        // Win+L: the release never comes
        w.feed_at(WIN, true, false, 1000);
        w.feed_at(0x4C, true, false, 1010);
        // after unlock, a plain tap opens ours again
        w.feed_at(WIN, true, false, 60_000);
        assert_eq!(w.feed_at(WIN, false, false, 60_100), Decision::OpenLauncher);
        // held Win (auto-repeat every ~33 ms) is still one press
        w.feed_at(WIN, true, false, 70_000);
        w.feed_at(0x45, true, false, 70_010);
        w.feed_at(WIN, true, false, 70_040);
        assert_eq!(w.feed_at(WIN, false, false, 70_100), Decision::Pass);
    }
    #[test]
    fn a_press_not_heard_right_after_sign_in() {
        let young = || WinKey { young: Some(5_000), ..WinKey::default() };
        assert_eq!(young().feed_at(WIN, false, false, 9_000), Decision::OpenLauncher);
        // another key was heard just before (Win+E whose Win was missed), or it is long after the start
        let mut w = young();
        w.feed_at(E, true, false, 8_900);
        assert_eq!(w.feed_at(WIN, false, false, 9_000), Decision::Pass);
        assert_eq!(young().feed_at(WIN, false, false, 200_000), Decision::Pass);
        // a whole tap still counts once
        let mut w = young();
        w.feed_at(WIN, true, false, 9_000);
        assert_eq!(w.feed_at(WIN, false, false, 9_080), Decision::OpenLauncher);
        assert_eq!(w.feed_at(WIN, false, false, 9_090), Decision::Pass);
    }
    #[test]
    fn injected_keys() {
        let mut w = WinKey::default();
        w.feed(WIN, true, false);
        assert_eq!(w.feed(WIN, false, false), Decision::OpenLauncher);
        // our own mask key comes after the release: the next tap still opens
        w.feed(0xE8, true, true);
        w.feed(0xE8, false, true);
        w.feed(WIN, true, false);
        assert_eq!(w.feed(WIN, false, false), Decision::OpenLauncher);
        // a key up without a down never opens
        assert_eq!(w.feed(WIN, false, false), Decision::Pass);
        // a sent Win key (virtual desktop switch: Ctrl+Win+arrow) is not a press of ours
        w.feed(WIN, true, true);
        assert_eq!(w.feed(WIN, false, true), Decision::Pass);
    }
    #[test]
    fn combo_eaten_by_another_hook() {
        // Rust File Explorer's helper swallows E of Win+E and sends 0xE8 down + up while Win is held
        let mut w = WinKey::default();
        w.feed(WIN, true, false);
        w.feed(0xE8, true, true);
        w.feed(0xE8, false, true);
        assert_eq!(w.feed(WIN, false, false), Decision::Pass);
        // and the next lone tap opens again
        w.feed(WIN, true, false);
        assert_eq!(w.feed(WIN, false, false), Decision::OpenLauncher);
    }
    #[test]
    fn every_win_combo_passes() {
        // Win+E, Win+D, Win+R, Win+Tab, Win+Shift+S, Win+Left, Win+V, Win+period, Win+Ctrl+D
        for keys in [&[0x45u32][..], &[0x44], &[0x52], &[0x09], &[0xA0, 0x53], &[0x25], &[0x56], &[0xBE], &[0xA2, 0x44]] {
            let mut w = WinKey::default();
            w.feed(WIN, true, false);
            for &k in keys {
                w.feed(k, true, false);
            }
            for &k in keys.iter().rev() {
                w.feed(k, false, false);
            }
            assert_eq!(w.feed(WIN, false, false), Decision::Pass, "{keys:?}");
        }
        // Win let go before the other key: still a combo
        let mut w = WinKey::default();
        w.feed(WIN, true, false);
        w.feed(0x45, true, false);
        assert_eq!(w.feed(WIN, false, false), Decision::Pass);
        w.feed(0x45, false, false);
        // the right Win key alone opens like the left one
        w.feed(0x5C, true, false);
        assert_eq!(w.feed(0x5C, false, false), Decision::OpenLauncher);
        // LWin + RWin together is not a single Win tap
        w.feed(0x5B, true, false);
        w.feed(0x5C, true, false);
        assert_eq!(w.feed(0x5C, false, false), Decision::Pass);
        assert_eq!(w.feed(0x5B, false, false), Decision::Pass);
    }

    #[test]
    fn taskbar_win_combos_classified_accurately() {
        // Win+1..9 and Win+0 with plain / Shift / Ctrl / Alt / Ctrl+Shift
        for (vk, slot) in [(0x31, 1), (0x35, 5), (0x39, 9), (0x30, 10)] {
            for mods in [0, MOD_SHIFT, MOD_CTRL, MOD_ALT, MOD_CTRL | MOD_SHIFT] {
                assert_eq!(classify_win_combo(vk, mods), Some((slot, mods)));
            }
            assert_eq!(classify_win_combo(vk, MOD_ALT | MOD_CTRL), None);
        }
        // Named taskbar shortcuts
        assert_eq!(classify_win_combo(0x53, 0), Some((ACT_SEARCH, 0)));
        assert_eq!(classify_win_combo(0x41, 0), Some((ACT_QUICK, 0)));
        assert_eq!(classify_win_combo(0x54, 0), Some((ACT_BAR_FOCUS, 0)));
        assert_eq!(classify_win_combo(0x42, 0), Some((ACT_TRAY_FOCUS, 0)));
        assert_eq!(classify_win_combo(0x4E, 0), Some((ACT_CALENDAR, 0)));
        assert_eq!(classify_win_combo(0x58, 0), Some((ACT_WINX, 0)));
        // Windows shortcuts must pass through untouched
        assert_eq!(classify_win_combo(0x53, MOD_SHIFT), None); // Win+Shift+S Snipping Tool
        assert_eq!(classify_win_combo(0x45, 0), None);         // Win+E Explorer
        assert_eq!(classify_win_combo(0x44, MOD_CTRL), None);  // Win+Ctrl+D Virtual desktop
        assert_eq!(classify_win_combo(0x54, MOD_SHIFT), None); // Win+Shift+T
    }
}

#[cfg(test)]
mod ctrl_f_tests {
    use super::is_desktop_class;
    #[test]
    fn ctrl_f_only_from_the_desktop() {
        assert!(is_desktop_class("Progman") && is_desktop_class("WorkerW") && is_desktop_class("RustTaskbarBar"));
        // an app, and our own open search page, keep their Ctrl+F
        assert!(!is_desktop_class("Chrome_WidgetWin_1") && !is_desktop_class("RustTaskbarPanel") && !is_desktop_class("CabinetWClass"));
    }
}
