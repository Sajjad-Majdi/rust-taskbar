//! The menu's two windows. One draws: it lies over the monitor, takes no mouse and no focus, and holds every visual, so
//! shadows, small menus and a flying icon may stand anywhere. The other is empty, lies exactly on the panel (and on an
//! open small menu) and takes the mouse, the keys and the focus: a click beside the panel reaches what is there.
use super::icons::Load;
use super::input::Pointer;
use super::menu::{Menu, Out};
use super::{Look, Place, Tell};
use crate::gfx::{C, Dev, R};
use rtbcore::startmenu::Act;
use rtbcore::util::wide;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, Result, w};

const VIEW: &str = "RustTaskbarStartView";
const HAND: &str = "RustTaskbarStart";
const WM_ICONS: u32 = WM_APP + 1;
const WM_LOOKED: u32 = WM_APP + 2;
const WM_AGAIN: u32 = WM_APP + 3;
const T_JOBS: usize = 1;
const T_STEP: usize = 2;
/// only while the menu is open and could not get the keys: a click beside it must still close it
const T_WATCH: usize = 3;

type Acts = Rc<dyn Fn(Act)>;
type Files = Rc<dyn Fn(rtbcore::startmenu::files::Ask)>;
type Tells = Rc<dyn Fn(Tell)>;

#[derive(Clone)]
struct Host {
    view: HWND,
    hand: HWND,
    act: Acts,
    files: Files,
    tell: Tells,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    static CLICK: Cell<(Option<Instant>, i32, i32, u32)> = const { Cell::new((None, 0, 0, 0)) };
    static WHEEL: Cell<Option<Instant>> = const { Cell::new(None) };
    static TRACK: Cell<bool> = const { Cell::new(false) };
    static HALF: Cell<u16> = const { Cell::new(0) };
    /// the window that was in front when the menu opened (0: it gets nothing back)
    static BEFORE: Cell<isize> = const { Cell::new(0) };
    /// it closes only to open at another bar: the keys stay with us
    static MOVING: Cell<bool> = const { Cell::new(false) };
    /// who was in front when the keys were refused
    static REFUSED: Cell<isize> = const { Cell::new(0) };
}

/// Where the icons come from; tests: one colour in the place of the screen behind.
pub struct Setup {
    pub load: Load,
    pub glass: Option<C>,
}

fn host() -> Option<Host> {
    HOST.with(|h| h.borrow().clone())
}

pub fn view() -> Option<HWND> {
    host().map(|h| h.view)
}

/// Works on the menu; what it asks for outside of itself is done after it has let go.
pub fn with(f: impl FnOnce(&mut Menu)) {
    let out = MENU.with(|m| {
        let Ok(mut m) = m.try_borrow_mut() else { return None };
        let m = m.as_mut()?;
        f(m);
        Some(std::mem::take(&mut m.out))
    });
    for o in out.into_iter().flatten() {
        outside(o);
    }
    arm();
}
pub fn read<T>(f: impl FnOnce(&Menu) -> T) -> Option<T> {
    MENU.with(|m| m.try_borrow().ok().and_then(|m| m.as_ref().map(f)))
}

/// One timer for the next job; none when nothing waits.
fn arm() {
    let (Some(h), Some(at)) = (host(), read(|m| m.cx.k.next_job())) else { return };
    unsafe {
        match at {
            Some(t) => {
                let ms = t.saturating_duration_since(Instant::now()).as_millis() as u32;
                SetTimer(Some(h.hand), T_JOBS, ms.max(1), None);
            }
            None => {
                let _ = KillTimer(Some(h.hand), T_JOBS);
            }
        }
    }
}
fn jobs() {
    let Some(kit) = read(|m| m.cx.k.clone()) else { return };
    let (due, _) = kit.due();
    due.into_iter().for_each(|j| j());
    arm();
}

fn outside(o: Out) {
    let Some(h) = host() else { return };
    unsafe {
        match o {
            Out::Act(a) => {
                // something else is opened now: that comes in front, not the window from before
                if !matches!(a, Act::Favs(_) | Act::AllCats(_) | Act::MoveCat { .. } | Act::UnmoveCat { .. } | Act::DropRecent(_) | Act::KeepRecent(_) | Act::Switch { .. } | Act::Slider { .. } | Act::Facts | Act::IconSize(_) | Act::Split(_)) {
                    BEFORE.set(0);
                }
                (h.act)(a)
            }
            Out::Files(a) => (h.files)(a),
            Out::Tell(t) => {
                if t == Tell::Settings {
                    BEFORE.set(0);
                }
                (h.tell)(t)
            }
            Out::Show => {
                let Some(p) = read(|m| m.place) else { return };
                let r = p.mon;
                let fg = GetForegroundWindow();
                // (never one of the bar's own windows: it would keep the keys from the app)
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                if pid != 0 && pid != std::process::id() {
                    BEFORE.set(fg.0 as isize);
                }
                // (one row less than the monitor: Windows takes no fullscreen program for it)
                let _ = SetWindowPos(h.view, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top - 1, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                let _ = ShowWindow(h.hand, SW_SHOWNA);
                read(|m| {
                    let _ = m.cx.k.comp.RequestCommitAsync();
                });
                focus(h.hand);
                if GetForegroundWindow() != h.hand {
                    // once more, as the bar switches to a window
                    SwitchToThisWindow(h.hand, true);
                    focus(h.hand);
                }
                if GetForegroundWindow() != h.hand {
                    REFUSED.set(GetForegroundWindow().0 as isize);
                    SetTimer(Some(h.hand), T_WATCH, 50, None);
                }
            }
            Out::Hide => {
                if GetCapture() == h.hand {
                    let _ = ReleaseCapture();
                }
                // closed while it still had the keys (Esc, the Win key, its button): the app before gets them again
                let moving = MOVING.replace(false);
                let b = HWND(if moving { 0 } else { BEFORE.replace(0) } as *mut _);
                if GetForegroundWindow() == h.hand && !b.0.is_null() && IsWindow(Some(b)).as_bool() && IsWindowVisible(b).as_bool() && !IsIconic(b).as_bool() {
                    let _ = SetForegroundWindow(b);
                }
                let _ = KillTimer(Some(h.hand), T_WATCH);
                let _ = ShowWindow(h.hand, SW_HIDE);
            }
            Out::Gone => {
                let _ = ShowWindow(h.view, SW_HIDE);
            }
            Out::Region(v) => region(&h, &v),
            Out::Clip(s) => set_clip(h.hand, &s),
            Out::Paste => {
                if let Some(s) = clip(h.hand) {
                    with(|m| m.paste(&s));
                }
            }
            Out::Look(p) => {
                let to = h.hand.0 as usize;
                let _ = std::thread::Builder::new().name("start-look".into()).spawn(move || {
                    let there = p.starts_with("shell:") || p.starts_with("::") || std::path::Path::new(&p).exists();
                    let b = Box::into_raw(Box::new((p, there)));
                    if PostMessageW(Some(HWND(to as *mut _)), WM_LOOKED, WPARAM(0), LPARAM(b as isize)).is_err() {
                        drop(Box::from_raw(b));
                    }
                });
            }
            Out::Step => {
                SetTimer(Some(h.hand), T_STEP, USER_TIMER_MINIMUM, None);
            }
        }
    }
}

/// The input window lies on these parts of the panel's surroundings; the first one is the panel itself.
fn region(h: &Host, v: &[R]) {
    let Some((mon, at, rad)) = read(|m| (m.place.mon, m.at, m.cx.z.p(22.0))) else { return };
    let to = |r: &R| ((r.x + at.0) as i32 + mon.left, (r.y + at.1) as i32 + mon.top, (r.r() + at.0) as i32 + mon.left, (r.b() + at.1) as i32 + mon.top);
    let all = v.iter().map(to).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    let Some(a) = all else { return };
    unsafe {
        let whole = CreateRectRgn(0, 0, 0, 0);
        for (i, r) in v.iter().enumerate() {
            let (l, t, r, b) = to(r);
            let e = if i == 0 { rad as i32 * 2 } else { 20 };
            let one = CreateRoundRectRgn(l - a.0, t - a.1, r - a.0 + 1, b - a.1 + 1, e, e);
            let _ = CombineRgn(Some(whole), Some(whole), Some(one), RGN_OR);
            let _ = DeleteObject(one.into());
        }
        let _ = SetWindowPos(h.hand, None, a.0, a.1, a.2 - a.0, a.3 - a.1, SWP_NOACTIVATE | SWP_NOZORDER);
        if SetWindowRgn(h.hand, Some(whole), false) == 0 {
            let _ = DeleteObject(whole.into());
        }
    }
}

fn focus(h: HWND) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    unsafe {
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h {
            let _ = SetFocus(Some(h));
            return;
        }
        // the Win key gives no right to the foreground: join the input of the app in front, unless it hangs
        let fg = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let other = if fg.0.is_null() || IsHungAppWindow(fg).as_bool() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let joined = other != 0 && other != me && AttachThreadInput(me, other, true).as_bool();
        let _ = SetForegroundWindow(h);
        let _ = BringWindowToTop(h);
        let _ = SetFocus(Some(h));
        if joined {
            let _ = AttachThreadInput(me, other, false);
        }
    }
}

/// The next close is only a move to another bar.
pub fn moving() {
    MOVING.set(true);
}

/// Without the keys no message says that something else was clicked: it is looked for.
fn watch(h: HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        if fg == h || !read(|m| m.open).unwrap_or(false) {
            let _ = KillTimer(Some(h), T_WATCH);
            return;
        }
        let down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| GetAsyncKeyState(k.0 as i32) < 0);
        let beside = down && {
            let mut p = POINT::default();
            let mut pid = 0u32;
            let _ = GetCursorPos(&mut p);
            GetWindowThreadProcessId(WindowFromPoint(p), Some(&mut pid));
            // (the bar's own windows close it themselves; its button would else open it again)
            pid != std::process::id()
        };
        if beside || fg.0 as isize != REFUSED.get() {
            let _ = KillTimer(Some(h), T_WATCH);
            with(|m| m.close());
        }
    }
}

// ---- the clipboard

const TEXT: u32 = 13;

fn clip(h: HWND) -> Option<String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        OpenClipboard(Some(h)).ok()?;
        let s = GetClipboardData(TEXT).ok().and_then(|d| {
            let g = HGLOBAL(d.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let n = GlobalSize(g) / 2;
            let v = std::slice::from_raw_parts(p, n);
            let s = String::from_utf16_lossy(&v[..v.iter().position(|c| *c == 0).unwrap_or(n)]);
            let _ = GlobalUnlock(g);
            Some(s)
        });
        let _ = CloseClipboard();
        s
    }
}
fn set_clip(h: HWND, s: &str) {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let u = wide(s);
    unsafe {
        if OpenClipboard(Some(h)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
                let _ = GlobalUnlock(g);
                if SetClipboardData(TEXT, Some(HANDLE(g.0))).is_err() {
                    let _ = GlobalFree(Some(g));
                }
            }
        }
        let _ = CloseClipboard();
    }
}
fn can_paste() -> bool {
    unsafe { windows::Win32::System::DataExchange::IsClipboardFormatAvailable(TEXT).is_ok() }
}
fn mods() -> (bool, bool) {
    // (AltGr comes as Ctrl and Alt: it writes letters, it is no Ctrl)
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_MENU.0 as i32) >= 0, GetKeyState(VK_SHIFT.0 as i32) < 0) }
}

// ---- making and ending

/// Where the menu would stand on the main monitor: it is made for this before the bar tells the real place.
fn first_place() -> Place {
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut i);
        let (mut x, mut y) = (96u32, 96u32);
        let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(m, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let r = i.rcMonitor;
        let mid = (r.left + r.right) / 2;
        Place { mon: r, work: i.rcWork, scale: x as f32 / 96.0, start: RECT { left: mid - 20, top: r.bottom - 45, right: mid + 20, bottom: r.bottom - 5 } }
    }
}

type Proc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

fn classes() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        for (name, f) in [(VIEW, view_proc as Proc), (HAND, hand_proc as Proc)] {
            let n = wide(name);
            let c = WNDCLASSW { lpfnWndProc: Some(f), hInstance: inst.into(), lpszClassName: PCWSTR(n.as_ptr()), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
            RegisterClassW(&c);
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub fn create(dev: &'static Dev, look: Look, setup: Setup, place: Option<Place>, act: Acts, files: Files, tell: Tells) -> Result<()> {
    destroy();
    classes();
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let (v, n) = (wide(VIEW), wide(HAND));
        let hand = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP, PCWSTR(n.as_ptr()), w!("Start menu"), WS_POPUP, 0, 0, 1, 1, None, None, Some(inst.into()), None)?;
        let view = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED, PCWSTR(v.as_ptr()), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, Some(inst.into()), None)?;
        let _ = SetLayeredWindowAttributes(view, COLORREF(0), 255, LWA_ALPHA);
        HOST.with(|h| *h.borrow_mut() = Some(Host { view, hand, act, files, tell }));
        let made = (|| -> Result<Menu> {
            let comp = crate::gfx::compositor()?;
            let target = comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(view, true)?;
            let to = hand.0 as usize;
            let wake = move || {
                let _ = PostMessageW(Some(HWND(to as *mut _)), WM_ICONS, WPARAM(0), LPARAM(0));
            };
            Menu::new(dev, look, place.unwrap_or_else(first_place), target, view, setup.load, wake, setup.glass)
        })();
        match made {
            Ok(m) => {
                MENU.with(|x| *x.borrow_mut() = Some(m));
                Ok(())
            }
            Err(e) => {
                destroy();
                Err(e)
            }
        }
    }
}
pub fn destroy() {
    let m = MENU.with(|m| m.borrow_mut().take());
    drop(m);
    if let Some(h) = HOST.with(|h| h.borrow_mut().take()) {
        unsafe {
            let _ = DestroyWindow(h.view);
            let _ = DestroyWindow(h.hand);
        }
    }
}

unsafe extern "system" fn view_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

/// A point of the message in the panel.
fn at(h: HWND, l: LPARAM, screen: bool) -> (f32, f32) {
    let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
    if !screen {
        unsafe {
            let _ = ClientToScreen(h, &mut p);
        }
    }
    read(|m| ((p.x - m.place.mon.left) as f32 - m.at.0, (p.y - m.place.mon.top) as f32 - m.at.1)).unwrap_or((-1e4, -1e4))
}

unsafe extern "system" fn hand_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let zero = LRESULT(0);
    unsafe {
        match m {
            WM_ICONS => {
                let mut more = false;
                with(|m| {
                    more = m.cx.ic.take();
                    m.icons_came();
                });
                if more {
                    let _ = PostMessageW(Some(h), WM_ICONS, WPARAM(0), LPARAM(0));
                }
                return zero;
            }
            WM_LOOKED => {
                let b = Box::from_raw(l.0 as *mut (String, bool));
                with(|m| m.looked(&b.0, b.1));
                return zero;
            }
            WM_TIMER => {
                match w.0 {
                    T_JOBS => {
                        let _ = KillTimer(Some(h), T_JOBS);
                        jobs();
                    }
                    T_STEP => {
                        let mut more = false;
                        with(|m| more = m.step());
                        if !more {
                            let _ = KillTimer(Some(h), T_STEP);
                        }
                    }
                    T_WATCH => watch(h),
                    _ => {}
                }
                return zero;
            }
            WM_MOUSEMOVE => {
                if !TRACK.replace(true) {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                let (x, y) = at(h, l, false);
                with(|m| m.mouse_move(x, y));
                return zero;
            }
            WM_MOUSELEAVE => {
                TRACK.set(false);
                with(|m| m.mouse_leave());
                return zero;
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (px, py) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
                let (t, ox, oy, n) = CLICK.get();
                let near = (px - ox).abs() <= GetSystemMetrics(SM_CXDOUBLECLK) / 2 && (py - oy).abs() <= GetSystemMetrics(SM_CYDOUBLECLK) / 2;
                let n = if near && t.is_some_and(|t| t.elapsed() < Duration::from_millis(GetDoubleClickTime() as u64)) { n % 3 + 1 } else { 1 };
                CLICK.set((Some(Instant::now()), px, py, n));
                SetCapture(h);
                let (x, y) = at(h, l, false);
                with(|m| m.mouse_down(x, y, n, mods().1));
                return zero;
            }
            WM_LBUTTONUP => {
                let (x, y) = at(h, l, false);
                with(|m| m.mouse_up(x, y));
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                return zero;
            }
            WM_CAPTURECHANGED => {
                with(|m| m.stop_hold());
                return zero;
            }
            WM_RBUTTONUP => {
                let (x, y) = at(h, l, false);
                let p = can_paste();
                with(|m| m.right_up(x, y, p));
                return zero;
            }
            WM_XBUTTONUP => {
                // the mouse's back button
                if (w.0 >> 16) & 0xffff == 1 {
                    with(|m| m.back());
                }
                return LRESULT(1);
            }
            WM_MOUSEWHEEL => {
                let fresh = WHEEL.replace(Some(Instant::now())).is_none_or(|t| t.elapsed() > Duration::from_millis(260));
                let (x, y) = at(h, l, true);
                // (MK_CONTROL; a touchpad's pinch comes this way too)
                with(|m| m.wheel(x, y, (w.0 >> 16) as i16 as f32 / 120.0, fresh, w.0 & 0x0008 != 0));
                return zero;
            }
            WM_SETCURSOR => {
                let c = match read(|m| m.pointer()).unwrap_or(Pointer::Arrow) {
                    Pointer::Arrow => IDC_ARROW,
                    Pointer::Text => IDC_IBEAM,
                    Pointer::Wide => IDC_SIZEWE,
                    Pointer::High => IDC_SIZENS,
                    Pointer::Both(true) => IDC_SIZENESW,
                    Pointer::Both(false) => IDC_SIZENWSE,
                };
                if let Ok(c) = LoadCursorW(None, c) {
                    SetCursor(Some(c));
                }
                return LRESULT(1);
            }
            WM_KEYDOWN => {
                let (c, s) = mods();
                let p = can_paste();
                let mut used = false;
                with(|m| used = m.key(w.0 as u16, c, s, p));
                if used {
                    // the letter that would come of it is not wanted
                    let mut x = MSG::default();
                    let _ = PeekMessageW(&mut x, Some(h), WM_CHAR, WM_CHAR, PM_REMOVE);
                }
                return zero;
            }
            // Alt+F4
            WM_SYSKEYDOWN if w.0 == 0x73 => {
                with(|m| m.close());
                return zero;
            }
            // (F10 would go to a menu bar that is not there)
            WM_SYSKEYDOWN if w.0 == 0x79 => {
                let (c, s) = mods();
                let p = can_paste();
                with(|m| {
                    m.key(0x79, c, s, p);
                });
                return zero;
            }
            WM_CHAR => {
                let u = w.0 as u16;
                if (0xD800..0xDC00).contains(&u) {
                    HALF.set(u);
                    return zero;
                }
                let s = if (0xDC00..0xE000).contains(&u) { String::from_utf16_lossy(&[HALF.replace(0), u]) } else { String::from_utf16_lossy(&[u]) };
                if !s.chars().any(|c| c.is_control()) {
                    with(|m| m.letter(&s));
                }
                return zero;
            }
            WM_IME_STARTCOMPOSITION => {
                ime_place(h);
                return zero;
            }
            WM_IME_COMPOSITION => {
                ime(h, l);
                return zero;
            }
            WM_IME_ENDCOMPOSITION => {
                with(|m| m.composing(None));
                return zero;
            }
            WM_IME_SETCONTEXT => {
                // the text that is put together is drawn in the field itself, Windows shows only its list
                return DefWindowProcW(h, m, w, LPARAM(l.0 & !0x8000_0000isize));
            }
            WM_ACTIVATE => {
                if w.0 & 0xffff == 0 {
                    // it may come while the menu itself works (then a little later)
                    if MENU.with(|m| m.try_borrow_mut().is_err()) {
                        let _ = PostMessageW(Some(h), WM_AGAIN, WPARAM(0), LPARAM(0));
                    } else {
                        with(|m| m.close());
                    }
                }
                return zero;
            }
            WM_AGAIN => {
                if GetForegroundWindow() != h {
                    with(|m| m.close());
                }
                return zero;
            }
            WM_CLOSE => {
                with(|m| m.close());
                return zero;
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

/// The input method's list opens under the caret.
fn ime_place(h: HWND) {
    let Some((x, y, hh, at, mon)) = read(|m| {
        let z = &m.cx.z;
        let (e, dx, dy) = if m.s.home.name.focus { (&m.s.home.name, z.bx + z.fx, z.by) } else { (&m.s.search.edit, 0.0, 0.0) };
        let (x, y, hh) = e.caret_at();
        (x + dx, y + dy, hh, m.at, m.place.mon)
    }) else {
        return;
    };
    unsafe {
        let c = ImmGetContext(h);
        if c.0.is_null() {
            return;
        }
        let mut p = POINT { x: (x + at.0) as i32 + mon.left, y: (y + at.1) as i32 + mon.top };
        let _ = ScreenToClient(h, &mut p);
        let _ = ImmSetCompositionWindow(c, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, rcArea: RECT::default() });
        let area = RECT { left: p.x, top: p.y, right: p.x + 2, bottom: p.y + hh as i32 };
        let _ = ImmSetCandidateWindow(c, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: POINT { x: p.x, y: p.y + hh as i32 }, rcArea: area });
        let _ = ImmReleaseContext(h, c);
    }
}
fn ime(h: HWND, l: LPARAM) {
    unsafe {
        let c = ImmGetContext(h);
        if c.0.is_null() {
            return;
        }
        let get = |what: IME_COMPOSITION_STRING| -> String {
            let n = ImmGetCompositionStringW(c, what, None, 0);
            if n <= 0 {
                return String::new();
            }
            let mut v = vec![0u16; n as usize / 2];
            ImmGetCompositionStringW(c, what, Some(v.as_mut_ptr() as *mut _), n as u32);
            String::from_utf16_lossy(&v)
        };
        let f = l.0 as u32;
        let done = (f & GCS_RESULTSTR.0 != 0).then(|| get(GCS_RESULTSTR));
        let now = (f & GCS_COMPSTR.0 != 0).then(|| (get(GCS_COMPSTR), ImmGetCompositionStringW(c, GCS_CURSORPOS, None, 0).max(0) as usize));
        let _ = ImmReleaseContext(h, c);
        if let Some(s) = done {
            with(|m| {
                m.composing(None);
                m.letter(&s);
            });
        }
        if let Some((s, at)) = now {
            with(|m| m.composing((!s.is_empty()).then_some((s, at))));
        }
        ime_place(h);
    }
}
