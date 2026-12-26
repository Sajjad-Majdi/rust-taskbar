//! The running bar: one window per monitor (shaped to its islands), the quick panel and menu windows, the
//! taskbar owner thread, the tray host, the progress pipe, window events and a 1 s tick.
//!
//! Every window is drawn by Direct2D into a DirectComposition swap chain (premultiplied alpha). One window per
//! island and per page: clicks between them go to the windows below. The glass blur behind is a backdrop visual
//! clipped to the glass's own rounded shape (gfx::Backdrop); our tint, sheen and light edge are drawn on top.
//! On Windows 11 the bar's parts are pictures of their own that the compositor moves (motion.rs); the painting for
//! every frame here is the way without it.
//! On Windows 10 the blur is DWM's acrylic (SetWindowCompositionAttribute) over the whole window rectangle, with
//! a rounded window region.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::*;
use rtbcore::settings::Mode;
use rtbcore::*;
use std::cell::RefCell;
use std::collections::HashMap;
use crate::field::Field;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

/// real drag and drop on the apps island (a child module: it works on the bar's own state)
#[path = "dnd.rs"]
mod dnd;
/// the bar's motion, moved by Windows' compositor (a child module as well)
#[path = "motion.rs"]
mod motion;
/// the Start menu's place on the bar and what it asks for
#[path = "menuhost.rs"]
mod menuhost;
/// the clipboard list, the window switcher, the screenshot on the bar, login codes, carried windows
#[path = "pops.rs"]
mod pops;

const WM_STATUS: u32 = WM_APP + 10;
const WM_APPS: u32 = WM_APP + 11;
const WM_ACTS: u32 = WM_APP + 12;
const WM_WINS: u32 = WM_APP + 13;
const WM_WINKEY: u32 = WM_APP + 14;
const WM_ICONS: u32 = WM_APP + 16;
const WM_AIWALL: u32 = WM_APP + 18;
/// the open Quick Settings page's data (or an action's answer) is ready
const WM_QDATA: u32 = WM_APP + 19;
/// Windows' virtual desktops changed (registry watcher)
const WM_VDESK: u32 = WM_APP + 22;
/// time.ir's occasions arrived (calendar page)
const WM_CALDATA: u32 = WM_APP + 23;
/// one motion frame, posted by the frame clock thread once per compositor frame
const WM_FRAME: u32 = WM_APP + 24;
/// a program picked by "Pin a program…" waits in PIN_PICK
const WM_PINPICK: u32 = WM_APP + 25;
/// notification-area tray icons changed (coalesced)
const WM_TRAY: u32 = WM_APP + 26;
/// background fill worker finished rendering strip(s)
const WM_FILL_READY: u32 = WM_APP + 27;
/// the screen beside the islands was read (behind.rs)
const WM_BEHIND: u32 = WM_APP + 42;
/// background meter worker produced a fresh sample
const WM_METER: u32 = WM_APP + 28;
/// background live window-icon worker produced updated WM_SETICON handles
const WM_LIVE_ICONS: u32 = WM_APP + 29;
const WM_POWERBROADCAST_MSG: u32 = 0x0218;
const PBT_APMSUSPEND_CODE: usize = 0x4;
const PBT_APMRESUMESUSPEND_CODE: usize = 0x7;
const PBT_APMRESUMEAUTOMATIC_CODE: usize = 0x12;
const WM_WTSSESSION_CHANGE_MSG: u32 = 0x02B1;
const WTS_SESSION_UNLOCK_CODE: usize = 0x8;
static LIVE_ICON_SLOT: Mutex<Option<HashMap<isize, isize>>> = Mutex::new(None);
static WINS_PENDING: AtomicBool = AtomicBool::new(false);
static TRAY_PENDING: AtomicBool = AtomicBool::new(false);
static METER_ACTIVE: AtomicBool = AtomicBool::new(false);
static METER_GPU: AtomicBool = AtomicBool::new(false);
type FillReq = (isize, RECT, i32);
type FillDone = (isize, crate::fill::Band, Vec<u8>, (i32, i32));
/// monitor, the mean colour beside its islands
static BEHIND_SLOT: Mutex<Vec<(isize, C)>> = Mutex::new(Vec::new());
static BEHIND_BUSY: AtomicBool = AtomicBool::new(false);
static FILL_SLOT: Mutex<Vec<FillDone>> = Mutex::new(Vec::new());
static PIN_PICK: Mutex<Option<String>> = Mutex::new(None);
/// the tray host asks where an icon is (`ask_tray_rect`)
const WM_TRAY_RECT: u32 = WM_APP + 34;
/// async jump list loaded for the open dock right-click menu
const WM_JUMPLIST: u32 = WM_APP + 32;
/// months of occasions a worker read: ((year, month), its events or never fetched)
#[allow(clippy::type_complexity)]
static CAL_MONTHS: Mutex<Vec<((i64, i64), Option<Vec<rtbcore::timeir::Event>>)>> = Mutex::new(Vec::new());
/// news for the small signs (signs::NEWS): USB drives, printers, unread notifications, words to say
const WM_SIGNS: u32 = WM_APP + 33;

/// Work for the quick worker: read a page's data (bool: Bluetooth also looks for nearby devices), or run a change
/// for row `key` and read the page again.
enum QJob {
    Load(QPage, bool),
    Act(QPage, String, Box<dyn FnOnce() -> Result<String, String> + Send>),
}

/// Hand news to the small signs (signs::NEWS) from any thread.
fn tell_signs(f: impl FnOnce(&mut crate::signs::News)) {
    if let Ok(mut g) = crate::signs::NEWS.lock() {
        f(&mut g);
    }
    let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), WM_SIGNS, WPARAM(0), LPARAM(0));
    }
}

/// The programs that use the microphone or the camera: read every 2 s on a worker (a few registry keys), told only
/// when it changed.
fn watch_mic_camera() {
    std::thread::spawn(|| {
        let mut last: (Vec<String>, Vec<String>) = (vec![], vec![]);
        loop {
            let now = if crate::signs::MEDIA.load(Ordering::SeqCst) { (rtbcore::privacy::in_use(rtbcore::privacy::MIC), rtbcore::privacy::in_use(rtbcore::privacy::CAM)) } else { (vec![], vec![]) };
            if now != last {
                last = now.clone();
                tell_signs(|x| x.inuse = Some(now));
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

/// Read the USB drives on a worker.
fn read_usb() {
    std::thread::spawn(|| {
        let v = rtbcore::hwstatus::usb_devices();
        tell_signs(|x| x.usb = Some(v));
    });
}

/// An app's volume (and mute) in the mixer, on a thread of its own: the page's worker may wait seconds for a Wi-Fi
/// scan or a pairing. Only the newest of a drag is applied.
fn mix(pid: u32, level: u32, mute: bool) {
    type Last = (Mutex<Vec<(u32, u32, bool)>>, std::sync::Condvar);
    static MIX: std::sync::OnceLock<Arc<Last>> = std::sync::OnceLock::new();
    let q = MIX.get_or_init(|| {
        let q: Arc<Last> = Arc::new((Mutex::new(vec![]), std::sync::Condvar::new()));
        let w = q.clone();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            // a test copy never changes the PC
            let mode = if std::env::var("RTB_SELFTEST").is_ok() { Mode::DryRun } else { Mode::Apply };
            loop {
                let todo = {
                    let Ok(mut g) = w.0.lock() else { return };
                    while g.is_empty() {
                        g = match w.1.wait(g) {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                    }
                    std::mem::take(&mut *g)
                };
                for (pid, level, mute) in todo {
                    let _ = audio::set_session_volume(pid, level, mode);
                    let _ = audio::set_session_mute(pid, mute, mode);
                }
            }
        });
        q
    });
    if let Ok(mut g) = q.0.lock() {
        g.retain(|x| x.0 != pid);
        g.push((pid, level, mute));
        q.1.notify_one();
    }
}
type QSlot = Arc<Mutex<Option<(QPage, QData, Option<(String, String, bool)>)>>>;

pub fn q_load(p: QPage, nearby: bool) -> QData {
    let mut d = QData { loaded: true, ..Default::default() };
    match p {
        QPage::Wifi => d.wifi = Some(rtbcore::wlan::state()),
        QPage::Bt => d.bt = Some(rtbcore::bt::devices(nearby).unwrap_or_default()),
        QPage::Sound => {
            // the default device first; a short list like Windows (virtual mixers add many devices)
            let short = |mut v: Vec<audio::Device>, n: usize| {
                v.sort_by_key(|d| !d.default);
                v.truncate(n);
                v
            };
            // all of them: the page scrolls
            d.outputs = short(audio::outputs().unwrap_or_default(), 32);
            d.inputs = short(audio::inputs().unwrap_or_default(), 32);
            d.sessions = audio::sessions().unwrap_or_default();
            d.sessions.truncate(16);
        }
        QPage::Project => d.project = rtbcore::quick::project_mode(),
        QPage::A11y => d.a11y = rtbcore::quick::a11y(),
        QPage::Vpn | QPage::Background | QPage::AiWall | QPage::None => {}
    }
    // the Project tile shows the mode on the tiles too
    if p != QPage::Project {
        d.project = rtbcore::quick::project_mode();
    }
    d
}

/// One long-lived thread (COM stays up) runs every Quick Settings read and change, one after the other; only the
/// newest page read of a burst is run.
fn q_worker(rx: std::sync::mpsc::Receiver<QJob>, slot: QSlot) {
    let _c = util::Com::init();
    let post = || {
        let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            let _ = PostMessageW(Some(h), WM_QDATA, WPARAM(0), LPARAM(0));
        }
    };
    let put = |v: (QPage, QData, Option<(String, String, bool)>)| {
        if let Ok(mut s) = slot.lock() {
            *s = Some(v);
        }
        post();
    };
    let mut queued: std::collections::VecDeque<QJob> = Default::default();
    loop {
        let Some(mut job) = queued.pop_front().or_else(|| rx.recv().ok()) else { break };
        // a burst of reads: only the last one (any other job waits its turn)
        loop {
            let same = |a: &QJob, b: &QJob| matches!((a, b), (QJob::Load(..), QJob::Load(..)));
            match rx.try_recv() {
                Ok(next) if queued.is_empty() && same(&job, &next) => job = next,
                Ok(next) => queued.push_back(next),
                Err(_) => break,
            }
        }
        // a panic in a read or change never stops the page (it shows the error)
        let job = match job {
            QJob::Act(p, key, f) => QJob::Act(p, key, Box::new(move || std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("Something went wrong".into())))),
            other => other,
        };
        match job {
            QJob::Load(p, nearby) => {
                let load = |p, n| std::panic::catch_unwind(|| q_load(p, n)).unwrap_or_default();
                let mut first = load(p, false);
                // Bluetooth "Add device": the page knows the search runs until the second answer
                first.bt_scanning = p == QPage::Bt && nearby;
                put((p, first, None));
                if p == QPage::Wifi {
                    // a fresh scan, read again when it has had time
                    let _ = rtbcore::wlan::scan();
                    std::thread::sleep(std::time::Duration::from_millis(2500));
                    put((p, q_load(p, false), None));
                }
                if p == QPage::Bt && nearby {
                    put((p, load(p, true), None));
                }
            }
            QJob::Act(p, key, f) => {
                let r = f();
                let msg = match r {
                    Ok(t) => (key, t, false),
                    Err(e) => (key, e, true),
                };
                taskbar::log(&format!("quick page {p:?}: {} {}", if msg.2 { "failed" } else { "done" }, msg.1));
                put((p, std::panic::catch_unwind(|| q_load(p, false)).unwrap_or_default(), Some(msg)));
            }
        }
    }
}
/// quit cleanly (also sent by `rtb quit` to the window of class RustTaskbarMain)
pub const WM_RTB_QUIT: u32 = WM_APP + 20;
/// `RustTaskbar.exe --settings` while the bar runs: open the Settings page
pub const WM_RTB_SETTINGS: u32 = WM_APP + 21;
const MAIN_CLASS: &str = "RustTaskbarMain";
const T_TICK: usize = 1;
const T_QUIT: usize = 2;
const T_PREVIEW: usize = 4;
const T_PREVIEW_CLOSE: usize = 5;
const T_SELFTEST: usize = 6;
const T_CARET: usize = 7;
const T_SETTING: usize = 8;
/// the drag-and-drop test of a test copy (RTB_DND_TEST), once
const T_DNDTEST: usize = 31;
/// the language mark follows the foreground window's layout (a ~1 us check, so the mark changes at once)
const T_LANG: usize = 10;
/// a tooltip shows after the pointer rests 600 ms on a bar item
const T_TIP: usize = 11;
/// an island that hides and is out checks every 400 ms whether the pointer, its page or a drag still keeps it
/// out (else it slides away again)
const T_FOLD: usize = 12;
/// a rebuild of the bar windows once quick setting changes settle
const T_REBUILD: usize = 13;
/// the strip under the islands reads the app's lowest rows again ("Reserve space", only while a strip shows)
const T_FILL: usize = 14;
/// Liquid Glass: what lies behind the islands is read again; a new look comes in
const T_BEHIND: usize = 34;
const T_TONE: usize = 35;
/// broadcast TaskbarCreated once the message loop is actively pumping
const T_ANNOUNCE: usize = 15;
/// bring a running app forward when external files hover over its dock icon for 550 ms
const T_DND_HOVER: usize = 16;
/// a USB device came or went: the list is read once that settles
const T_USB: usize = 17;
/// words said at the tray's place go after some seconds
const T_SAY: usize = 18;
/// a tray icon was clicked in the overflow popup: it stays for a possible second click
const T_TRAY_CLOSE: usize = 19;

/// The island a page belongs to: while it is open, that island stays out. The Settings page belongs to none
/// (an island set to hide there goes away at once, so the choice shows on the bar itself).
fn page_island(k: PanelKind) -> Option<usize> {
    match k {
        PanelKind::Menu(_) | PanelKind::Preview(_) | PanelKind::ThumbMenu(_) | PanelKind::DockOverflow | PanelKind::BarMenu(BarMenu::Start) => Some(APPS),
        PanelKind::Quick | PanelKind::Tray | PanelKind::Calendar | PanelKind::BarMenu(BarMenu::Clock | BarMenu::Status | BarMenu::Lang | BarMenu::Usb) => Some(STATUS),
        PanelKind::WsMenu(_) => Some(LEFT),
        _ => None,
    }
}

/// What a window looks like for the maximized check.
#[derive(Clone, Copy, Debug, Default)]
struct MaxProbe {
    monitor: isize,
    maximized: bool,
    minimized: bool,
    visible: bool,
    cloaked: bool,
}

fn probe_window(hw: isize) -> MaxProbe {
    let h = HWND(hw as *mut _);
    unsafe {
        if !IsWindow(Some(h)).as_bool() {
            return MaxProbe::default();
        }
        MaxProbe {
            monitor: windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST).0 as isize,
            maximized: IsZoomed(h).as_bool(),
            minimized: IsIconic(h).as_bool(),
            visible: IsWindowVisible(h).as_bool(),
            cloaked: winlist::cloaked(h),
        }
    }
}

/// left, top, right, bottom in screen pixels
type ScreenRect = (i32, i32, i32, i32);

/// Does a window's frame lie over some of an island? (touching edges do not count)
fn reaches(win: ScreenRect, isl: ScreenRect) -> bool {
    win.0 < isl.2 && win.2 > isl.0 && win.1 < isl.3 && win.3 > isl.1
}

/// The monitor and visible frame (without the invisible resize border) of a window that is on the screen now.
fn shown_frame(hw: isize) -> Option<(isize, ScreenRect)> {
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    let h = HWND(hw as *mut _);
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || winlist::cloaked(h) {
            return None;
        }
        let mut r = windows::Win32::Foundation::RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, 16).is_err() && GetWindowRect(h, &mut r).is_err() {
            return None;
        }
        let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST).0 as isize;
        Some((mon, (r.left, r.top, r.right, r.bottom)))
    }
}

/// Is the window in front being moved or sized by hand right now?
fn window_in_move() -> bool {
    let mut gi = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(0, &mut gi) }.is_ok() && gi.flags.0 & GUI_INMOVESIZE.0 != 0
}

/// The screen edges (ABE_*) that hold an island: the edge each was dragged to, else the bottom.
fn island_edges(left_off: bool, pos: &[Option<(Edge, f32)>; 3]) -> Vec<u32> {
    let mut out = vec![];
    for k in [LEFT, APPS, STATUS] {
        if k == LEFT && left_off {
            continue;
        }
        let edge = match pos[k].map(|p| p.0) {
            None | Some(Edge::Bottom) => taskbar::ABE_BOTTOM,
            Some(Edge::Top) => taskbar::ABE_TOP,
            Some(Edge::Left) => taskbar::ABE_LEFT,
            Some(Edge::Right) => taskbar::ABE_RIGHT,
        };
        if !out.contains(&edge) {
            out.push(edge);
        }
    }
    out
}

/// Is an app window of this monitor above `h` in the stacking order?
fn covered(h: HWND, monitor: isize) -> bool {
    let mut w = h;
    for _ in 0..500 {
        let Ok(above) = (unsafe { GetWindow(w, GW_HWNDPREV) }) else { return false };
        if above.0.is_null() {
            return false;
        }
        w = above;
        let same = unsafe { !IsIconic(w).as_bool() && windows::Win32::Graphics::Gdi::MonitorFromWindow(w, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST).0 as isize == monitor };
        if same && winlist::is_app_window(w) {
            return true;
        }
    }
    false
}

/// The monitors with a maximized app on them (pure rule, for tests).
fn maxed_monitors(probes: &[MaxProbe]) -> Vec<isize> {
    let mut v: Vec<isize> = probes.iter().filter(|p| p.maximized && !p.minimized && p.visible && !p.cloaked && p.monitor != 0).map(|p| p.monitor).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// An eased move from one value to another (cubic ease-out): the value now, and whether it still runs.
fn ease_val(a: &(f32, f32, std::time::Instant), dur: f32) -> (f32, bool) {
    let k = (a.2.elapsed().as_secs_f32() / dur).min(1.0);
    let e = 1.0 - (1.0 - k).powi(3);
    (a.0 + (a.1 - a.0) * e, k < 1.0)
}
/// How far a drop has come out at `k` (0..1) of its time: it passes its size by a few percent and settles.
fn drop_out(k: f32) -> f32 {
    let (z, w) = (5.6, 8.0);
    1.0 - (-z * k).exp() * ((w * k).cos() + z / w * (w * k).sin())
}
const MAG_S: f32 = 0.16 * ANIM;
const FOLD_S: f32 = 0.22 * ANIM;

/// Run the 60 fps animation timer (stops itself when nothing moves).
/// Motion is wanted (the frame clock runs while this is on), and a frame message waits in the queue.
static ANIM_ON: AtomicBool = AtomicBool::new(false);
static FRAME_PENDING: AtomicBool = AtomicBool::new(false);
static FRAME_CLOCK: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();

/// The compositor's clock. dcomp.dll has it from Windows 11 on only, and an import of it would keep the whole
/// exe from starting on Windows 10: it is looked up while the program runs.
type CompositorClock = unsafe extern "system" fn(count: u32, handles: *const windows::Win32::Foundation::HANDLE, timeout_ms: u32) -> u32;

fn compositor_clock() -> Option<CompositorClock> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    static CLOCK: std::sync::OnceLock<Option<CompositorClock>> = std::sync::OnceLock::new();
    *CLOCK.get_or_init(|| unsafe {
        let dll = LoadLibraryW(windows::core::w!("dcomp.dll")).ok()?;
        let f = GetProcAddress(dll, windows::core::s!("DCompositionWaitForCompositorClock"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, CompositorClock>(f))
    })
}

/// Waits for the next frame of the screen: the compositor's clock, or DWM's flush where there is none (Windows 10)
/// or it fails (`clock` is emptied then). A wait that fails or comes back at once (display off, no composition)
/// is followed by a short sleep, so the thread never spins.
fn wait_frame(clock: &mut Option<CompositorClock>) {
    let t0 = std::time::Instant::now();
    // WAIT_OBJECT_0 (0): the compositor began a frame; WAIT_TIMEOUT after 25 ms: no compositor frame (a hidden
    // desktop draws none), so motion still runs at 40 frames a second there
    if let Some(wait) = *clock
        && unsafe { wait(0, std::ptr::null(), 25) } == u32::MAX
    {
        *clock = None;
    }
    // older Windows: DWM's own flush, or a plain 8 ms when that does not wait either
    let flush_failed = clock.is_none() && unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }.is_err();
    if flush_failed || t0.elapsed().as_micros() < 1000 {
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

/// Motion frames come from the compositor's own clock (60, 120 or 144 Hz, whatever the screen shows), one per
/// frame, on a thread of their own: the UI thread never waits for it, and a hidden desktop only slows the clock
/// (the wait ends after 25 ms). A 15 ms timer was not in step with the screen and every mouse move restarted it,
/// so the magnifier skipped frames (Sajjad 2026-11-28; Fable advisor).
fn start_anim() {
    if ANIM_ON.swap(true, Ordering::SeqCst) {
        return;
    }
    let th = FRAME_CLOCK.get_or_init(|| {
        std::thread::spawn(|| {
            let mut clock = compositor_clock();
            loop {
                if !ANIM_ON.load(Ordering::SeqCst) {
                    std::thread::park();
                    continue;
                }
                wait_frame(&mut clock);
                let main_h = MAIN_HWND.load(Ordering::SeqCst);
                if main_h != 0 && ANIM_ON.load(Ordering::SeqCst) && !FRAME_PENDING.swap(true, Ordering::SeqCst) {
                    let main = HWND(main_h as *mut _);
                    unsafe {
                        if PostMessageW(Some(main), WM_FRAME, WPARAM(0), LPARAM(0)).is_err() {
                            FRAME_PENDING.store(false, Ordering::SeqCst);
                        }
                    }
                }
            }
        })
        .thread()
        .clone()
    });
    th.unpark();
}

/// A DWM live thumbnail of `src` drawn into `dst` at `r` (window coordinates), keeping its shape.
/// Skips hung or 0x0 windows so they never block or leave a blank stretched frame over the fallback icon.
fn thumbnail(dst: HWND, src: HWND, r: R) -> Option<isize> {
    use windows::Win32::Graphics::Dwm::*;
    unsafe {
        if !IsWindow(Some(src)).as_bool() || IsHungAppWindow(src).as_bool() {
            return None;
        }
        let th = DwmRegisterThumbnail(dst, src).ok()?;
        let sz = DwmQueryThumbnailSourceSize(th).unwrap_or_default();
        if sz.cx <= 0 || sz.cy <= 0 {
            let _ = DwmUnregisterThumbnail(th);
            return None;
        }
        let (sw, sh) = (sz.cx as f32, sz.cy as f32);
        let k = (r.w / sw).min(r.h / sh);
        let (w, h) = (sw * k, sh * k);
        let (x, y) = (r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0);
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT { left: x as i32, top: y as i32, right: (x + w) as i32, bottom: (y + h) as i32 },
            opacity: 255,
            fVisible: true.into(),
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        let _ = DwmUpdateThumbnailProperties(th, &props);
        Some(th)
    }
}
const WM_MOUSELEAVE: u32 = 0x02A3;
const BAR_CLASS: &str = "RustTaskbarBar";
const PANEL_CLASS: &str = "RustTaskbarPanel";
/// the magnifier: a window above the apps island that only shows the grown icons (the pointer passes through)
const MAG_CLASS: &str = "RustTaskbarMag";
/// the islands' shadows: one window per bar under them
const SHADE_CLASS: &str = "RustTaskbarShade";

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
/// How the bar was started (its own arguments, without --settings) and its Run value name: the on/off switch
/// writes them back as the autostart command.
static LAUNCH: std::sync::OnceLock<(Vec<String>, String)> = std::sync::OnceLock::new();

/// The on/off switch: off = no autostart and quit (the taskbar comes back); on = autostart and start the bar.
fn switch_bar(on: bool) {
    let (args, name) = LAUNCH.get().cloned().unwrap_or_else(|| (vec!["--real-taskbar".into(), "--win-key".into()], rtbcore::onoff::DEFAULT_RUN_NAME.into()));
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    if on {
        let cmd = rtbcore::onoff::command_line(&exe, &args);
        let r = rtbcore::onoff::set_autostart(&name, Some(&cmd));
        let started = std::process::Command::new(&exe).args(&args).spawn().is_ok();
        taskbar::log(&format!("switch on: autostart {name} {r:?}, bar started {started}"));
    } else {
        let r = rtbcore::onoff::set_autostart(&name, None);
        taskbar::log(&format!("switch off: autostart {name} removed {r:?}"));
        // a taskbar an earlier session left hidden (for a sign-in without a flash) while no bar runs now comes back
        // here; a running bar of this process restores its own on quit
        let target = if args.iter().any(|a| a == "--real-taskbar") {
            Some(taskbar::Target::Real)
        } else {
            args.iter().position(|a| a == "--fake-taskbar").and_then(|i| args.get(i + 1)).and_then(|c| taskbar::Target::fake(c).ok())
        };
        if let Some(t) = target {
            taskbar::restore_if_orphaned(&t);
        }
    }
    unsafe { PostQuitMessage(0) };
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum PanelKind {
    Quick,
    Tray,
    /// overflowed dock apps popup
    DockOverflow,
    /// right-click menu of dock item i
    Menu(usize),
    /// right-click menu of workspace i
    WsMenu(usize),
    Settings,
    /// window previews of dock item i (never takes the focus)
    Preview(usize),
    /// right-click menu for a single window from a preview card
    ThumbMenu(isize),
    /// a menu of the bar itself (language list, empty bar, clock)
    BarMenu(BarMenu),
    /// the tooltip of a bar item (never takes the focus)
    Tip(Hit),
    /// the calendar page (a click on the clock)
    Calendar,
}

struct Surface {
    hwnd: HWND,
    cv: Canvas<'static>,
    swap: Option<Swap>,
    icons: IconCache,
    /// the blurred screen behind this window's glass, shaped like the glass (None: DWM's acrylic fills the
    /// whole window instead, or the window shows no glass)
    glass: Option<Backdrop>,
}

/// One island = one window (a strip-wide window would take the clicks between the islands).
struct Island {
    surf: Surface,
    /// the window, in strip coordinates
    rect: R,
    /// the window region set now: None = not set yet, Some(None) = the whole window, Some(Some(..)) = that part
    rgn: Option<Option<(i32, i32, i32, i32)>>,
}

struct Bar {
    isl: Vec<Island>,
    mon: monitors::Monitor,
    origin: (i32, i32),
    size: (i32, i32),
    lay: BarLayout,
    dock: Vec<DockItem>,
    hover: Option<Hit>,
    hidden_for_fullscreen: bool,
    /// hover plate gliding: from, to, start
    glide: Option<(R, R, std::time::Instant)>,
    /// a dock item waiting for its preview (hover delay)
    preview_wait: Option<usize>,
    /// magnifier: pointer x (strip), strength move (from, to, start); its window
    mag_x: f32,
    mag: (f32, f32, std::time::Instant),
    magwin: Option<Island>,
    /// the islands' shadow window
    shade: Option<Island>,
    /// each island's slide (LEFT, APPS, STATUS): 1 out .. 0 away at its screen edge; from, to, start
    fold: [(f32, f32, std::time::Instant); 3],
    /// a maximized app is on this monitor (Full screen: its islands go away; Reserve space: the strip under them
    /// shows the app's colours)
    maxed: bool,
    /// islands a window reaches under (snapped, tall or dragged there): they step aside as for a maximized one
    under: [bool; 3],
    /// a motion of this bar is running (one more frame after it ends)
    moving: bool,
    /// "Reserve space" with a maximized app: the window under the islands that fills the strip (fill.rs), and
    /// whether it still has to go under the islands
    fill: Option<isize>,
    fill_new: bool,
    /// its pieces, moved by the compositor (motion.rs); `paints`: that failed here, it paints itself
    stage: Option<Box<motion::Stage>>,
    paints: bool,
}

struct Panel {
    kind: PanelKind,
    surf: Surface,
    bar: usize,
    origin: (i32, i32),
    /// the panel window in monitor coordinates (includes a transparent shadow margin when Win11 shaped glass is used)
    rect: R,
    /// the glass plate itself inside `rect`, in monitor coordinates
    glass_rect: R,
    hits: Vec<(R, Hit)>,
    hover: Option<Hit>,
    sliders: Vec<R>,
    drag: Option<usize>,
    /// opening time (motion)
    born: std::time::Instant,
    rise: i32,
    /// DWM thumbnails in a preview, and the frames they were made for
    thumbs: Vec<isize>,
    thumbs_for: Vec<(R, isize)>,
    /// the dock item a tile menu or preview was opened for
    item_key: Option<String>,
    /// closing: the page goes back into its button for CLOSE_S, then the window goes
    out: Option<std::time::Instant>,
    /// the bar button the page came out of (it grows out of it and goes back into it)
    from: Option<Hit>,
}

/// The button of bar `i` whose page is open: it shows the mark an app in front has.
fn page_on(panel: Option<&Panel>, menu: Option<usize>, i: usize) -> Option<Hit> {
    match panel.filter(|p| p.bar == i).map(|p| p.kind) {
        Some(PanelKind::DockOverflow) => Some(Hit::DockOverflow),
        _ => (menu == Some(i)).then_some(Hit::Start),
    }
}

/// How long a page takes to come out of its button, and to go back into it (Sajjad 2026-11-28: everything that comes
/// out of an island comes out of it with a motion, and goes back the same way).
const OPEN_S: f32 = 0.24 * ANIM;
/// .. of a page of liquid glass: it settles like a drop
fn open_s(liquid: bool) -> f32 {
    if liquid { OPEN_S * 2.3 } else { OPEN_S }
}
const CLOSE_S: f32 = 0.17 * ANIM;
/// how big a page starts when it comes out of its button
const FLY_FROM: f32 = 0.42;

/// The bar button a page belongs to.
fn panel_from(kind: PanelKind) -> Option<Hit> {
    Some(match kind {
        PanelKind::Quick => Hit::Quick,
        PanelKind::Tray => Hit::Tray,
        PanelKind::DockOverflow => Hit::DockOverflow,
        PanelKind::Calendar => Hit::Clock,
        PanelKind::Menu(i) => Hit::Dock(i),
        PanelKind::WsMenu(i) => Hit::Workspace(i),
        PanelKind::BarMenu(BarMenu::Lang) => Hit::Lang,
        PanelKind::BarMenu(BarMenu::Clock) => Hit::Clock,
        PanelKind::BarMenu(BarMenu::Start | BarMenu::Power) => Hit::Start,
        PanelKind::BarMenu(BarMenu::Status) => Hit::Quick,
        PanelKind::BarMenu(BarMenu::Usb) => Hit::Sign(crate::signs::USB),
        // a window preview holds DWM's live pictures (they cannot grow): it only fades, like a tooltip
        // the Settings window opens from Start's footer or the bar's menu: it fades in the middle of the screen
        PanelKind::BarMenu(BarMenu::Bar) | PanelKind::Preview(_) | PanelKind::ThumbMenu(_) | PanelKind::Tip(_) | PanelKind::Settings => return None,
    })
}

struct App {
    /// the windows seen full screen, one per monitor: (monitor, window)
    full_wins: Vec<(isize, isize)>,
    /// the open preview was missed by the pointer at the last look: it closes at the second miss
    preview_miss: bool,
    /// the window that had the keys before the bar took them (Win+T, Win+B): Esc gives them back
    focus_back: isize,
    dev: &'static Dev,
    /// text measuring for layout (no target)
    meas: Canvas<'static>,
    m: Model,
    bars: Vec<Bar>,
    panel: Option<Panel>,
    acts: Arc<Mutex<progress::Activities>>,
    status_slot: Arc<Mutex<Option<Status>>>,
    apps_slot: Arc<Mutex<Option<Vec<rtbcore::apps::App>>>>,
    /// the AI wallpaper's answer (a saved picture, or one short line)
    ai_slot: Arc<Mutex<Option<Result<String, String>>>>,
    /// the graphics device is gone: everything is made again on the next tick
    device_lost: bool,
    /// a settings broadcast waiting for its debounce timer
    setting_due: bool,
    /// the first half of a character outside the BMP (emoji) typed as two WM_CHARs
    high_surrogate: Option<u16>,
    /// app icons read ahead on a worker (cache key, picture)
    icon_slot: Arc<Mutex<Vec<(String, Option<rtbcore::icons::Image>)>>>,
    /// background fill-strip worker
    fill_tx: std::sync::mpsc::Sender<Vec<FillReq>>,
    /// latest live meter sample produced by the background meter worker
    meter_slot: Arc<Mutex<Option<meter::Sample>>>,
    /// background live window-icon scanner (checks WM_GETICON off the UI thread)
    live_icon_tx: std::sync::mpsc::Sender<Vec<isize>>,
    /// background jump list loader (off UI thread so right-clicking an app never stalls)
    jump_tx: std::sync::mpsc::Sender<(u64, String, String)>,
    jump_slot: Arc<Mutex<Option<(u64, Vec<rtbcore::jumplist::JumpSection>)>>>,
    jump_seq: u64,
    /// tick counter for periodic live window-icon checks
    live_icon_age: u8,
    last_minute: String,
    tray_on: bool,
    /// next self-test step (RTB_SELFTEST)
    selftest_i: usize,
    /// ticks the self-test waited for the app list
    selftest_wait: u32,
    /// where the empty-bar menu was asked for (bar coordinates)
    menu_at: R,
    /// the app window the language list switches (the foreground window when the list opened)
    lang_target: isize,
    /// the quick worker (Quick Settings pages) and its answers
    q_tx: std::sync::mpsc::Sender<QJob>,
    q_slot: QSlot,
    /// ticks since the open page was read
    q_age: u32,
    /// a page that is fading out (its window takes no input meanwhile)
    closing: Option<Panel>,
    /// a pinned app being dragged to a new place on the bar: (bar, app id, start x, moved yet)
    drag_pin: Option<(usize, String, f32, bool)>,
    /// an unpinned running app being reordered along the bar: (bar, dock key, start along, moved yet)
    drag_run: Option<(usize, String, f32, bool)>,
    /// a tray icon being carried along the bar, off it, or out of the popup onto it; its picture under the pointer
    drag_tray: Option<crate::trayui::TrayDrag>,
    tray_ghost: crate::trayui::Ghost,
    /// floating glass tooltip for hovered icons inside the tray overflow popup
    overflow_tip: crate::trayui::OverflowTip,
    /// an island carried by the pointer: (bar, island, where the press was, the press inside the island, moved)
    drag_isl: Option<(usize, usize, (f32, f32), (f32, f32), bool)>,
    /// the bar item whose tooltip waits for T_TIP
    tip_wait: Option<(usize, Hit)>,
    /// the settings sliders moved: repaint everything on the next motion frame
    look_dirty: bool,
    /// when the bar windows were last made, and a rebuild waiting for quick changes to settle
    last_rebuild: Option<std::time::Instant>,
    rebuild_due: bool,
    /// the strip under the islands is read again on a timer (only while a strip shows)
    fill_timer: bool,
    /// each monitor's glass follows what lies behind it (Liquid Glass)
    tones: HashMap<isize, crate::behind::Tone>,
    behind_timer: bool,
    /// when time.ir last failed (no new try for 10 minutes)
    cal_fail: Option<std::time::Instant>,
    /// the self-test's own maximized window (test copies on a hidden desktop only)
    test_win: isize,
    show_desk: crate::showdesk::ShowDesktop,
    /// the clock's seconds are shown: the tick keeps to full seconds
    secs_on: bool,
    /// a pinned tray icon was double-clicked: the release that comes is not a click of its own
    tray_dbl: bool,
    /// bar island HWND currently holding keyboard focus (WS_EX_NOACTIVATE temporarily cleared)
    focus_hwnd: isize,
    /// `taskbar::shell_came` the bar has answered already
    shell_seen: u32,
    /// the Start menu is open on this bar; what it needs from Windows is read and done by its service
    menu_on: Option<usize>,
    /// the list of apps came empty: ask again at the next tick
    apps_again: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

// ---------------------------------------------------------------------------------------------------------------
// window helpers

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    gradient: u32,
    anim: u32,
}

#[repr(C)]
struct CompAttr {
    attrib: u32,
    data: *mut core::ffi::c_void,
    size: usize,
}

/// DWM acrylic blur behind the window (undocumented SetWindowCompositionAttribute; silently skipped when missing).
fn set_acrylic(h: HWND, on: bool) {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    type SwcaFn = unsafe extern "system" fn(HWND, *mut CompAttr) -> BOOL32;
    static FN: std::sync::OnceLock<Option<SwcaFn>> = std::sync::OnceLock::new();
    let Some(f) = *FN.get_or_init(|| unsafe {
        let u = LoadLibraryW(windows::core::w!("user32.dll")).ok()?;
        let p = GetProcAddress(u, windows::core::s!("SetWindowCompositionAttribute"))?;
        Some(std::mem::transmute::<_, SwcaFn>(p))
    }) else {
        return;
    };
    unsafe {
        // ACCENT_ENABLE_ACRYLICBLURBEHIND with an almost clear tint: our own tint is drawn on top
        let mut p = AccentPolicy { state: if on { 4 } else { 0 }, flags: 0, gradient: 0x0110_1010, anim: 0 };
        let mut d = CompAttr { attrib: 19, data: &mut p as *mut _ as *mut _, size: size_of::<AccentPolicy>() };
        f(h, &mut d);
    }
}
type BOOL32 = i32;

fn create_window(class: &str, ex: WINDOW_EX_STYLE, x: i32, y: i32, w: i32, h: i32) -> Option<HWND> {
    unsafe {
        let inst = GetModuleHandleW(None).ok()?;
        let cls = rtbcore::util::wide(class);
        // the shadow and magnifier windows only show a picture. WS_EX_TRANSPARENT alone does not let a click through
        // to another program: that takes a layered window too (which shows once its alpha is set)
        let through = class == MAG_CLASS || class == SHADE_CLASS;
        let ex = if through { ex | WS_EX_LAYERED } else { ex };
        let hw = CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP, PCWSTR(cls.as_ptr()), PCWSTR(cls.as_ptr()), WS_POPUP, x, y, w, h, None, None, Some(inst.into()), None).ok()?;
        if through {
            let _ = SetLayeredWindowAttributes(hw, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA);
        }
        Some(hw)
    }
}

fn set_region(h: HWND, rects: &[(i32, i32, i32, i32)], rad: i32) {
    unsafe {
        let rgn = CreateRectRgn(0, 0, 0, 0);
        for &(l, t, r, b) in rects {
            let one = CreateRoundRectRgn(l, t, r + 1, b + 1, rad, rad);
            let _ = CombineRgn(Some(rgn), Some(rgn), Some(one), RGN_OR);
            let _ = DeleteObject(one.into());
        }
        // the system owns the region after this call, when it took it
        if SetWindowRgn(h, Some(rgn), false) == 0 {
            let _ = DeleteObject(rgn.into());
        }
    }
}

fn surface(dev: &'static Dev, hwnd: HWND, w: i32, h: i32) -> Option<Surface> {
    let cv = Canvas::new(dev).ok()?;
    let swap = Swap::new(dev, &cv, hwnd, w as u32, h as u32).ok();
    Some(Surface { hwnd, cv, swap, icons: IconCache(HashMap::new()), glass: None })
}

/// Glass gets its blur from a backdrop visual shaped like it (Windows 11). Off when bar.json says
/// "old_glass": true, and after the visual could not be made on a PC where it never worked (Windows 10).
static HOST_GLASS: AtomicBool = AtomicBool::new(true);
/// backdrop visuals that failed in a row
static GLASS_FAILS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// true once Backdrop::new succeeded at least once (proves Windows 11 host backdrop is supported)
static GLASS_WORKED: AtomicBool = AtomicBool::new(false);

/// The surface of a window that shows glass, with the blur behind it: a backdrop visual shaped like the glass,
/// or (`shaped` false, Windows 10, or the visual failed) DWM's acrylic over the whole window rectangle.
fn glass_surface(dev: &'static Dev, hwnd: HWND, blur: bool, shaped: bool) -> Option<Surface> {
    static SAID: AtomicBool = AtomicBool::new(false);
    let mut surf = surface(dev, hwnd, 1, 1)?;
    if shaped && HOST_GLASS.load(Ordering::SeqCst) {
        match Backdrop::new(hwnd) {
            Ok(b) => {
                GLASS_FAILS.store(0, Ordering::SeqCst);
                GLASS_WORKED.store(true, Ordering::SeqCst);
                surf.glass = Some(b);
                if !SAID.swap(true, Ordering::SeqCst) {
                    taskbar::log("glass: backdrop visual (blur shaped like the glass)");
                }
            }
            Err(e) => {
                // On Windows 10 (where backdrop never worked), three consecutive failures switch to DWM acrylic
                // for good. Once backdrop has worked on this PC, transient failures only fall back for that window.
                let n = GLASS_FAILS.fetch_add(1, Ordering::SeqCst) + 1;
                if n >= 3 && !GLASS_WORKED.load(Ordering::SeqCst) {
                    HOST_GLASS.store(false, Ordering::SeqCst);
                    taskbar::log(&format!("glass: no backdrop visual ({}), {n} times; DWM acrylic from now on", e.message()));
                } else {
                    taskbar::log(&format!("glass: no backdrop visual this time ({}); acrylic for this window", e.message()));
                }
            }
        }
    }
    if surf.glass.is_none() {
        set_acrylic(hwnd, blur);
    }
    Some(surf)
}

/// Tear down WinRT Backdrop and DirectComposition targets BEFORE destroying the HWND, so DWM releases
/// DesktopWindowTarget cleanly and rapid rebuilds never fail Backdrop::new.
fn destroy_surface(mut surf: Surface) {
    let hwnd = surf.hwnd;
    surf.glass = None;
    surf.swap = None;
    drop(surf);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

fn destroy_panel(p: Panel) {
    if matches!(p.kind, PanelKind::Preview(_)) {
        dnd::revoke(p.surf.hwnd);
    }
    unsafe {
        for th in p.thumbs {
            let _ = windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail(th);
        }
    }
    destroy_surface(p.surf);
}

/// Bring a page to the front with the keyboard focus, also when another app holds the foreground (the Win key
/// and the bar's no-activate islands do not give this process the right to take it).
fn force_foreground(h: HWND) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    unsafe {
        // a window of an app that hangs is asked once and never waited for
        if IsHungAppWindow(h).as_bool() {
            let _ = SetForegroundWindow(h);
            return;
        }
        // a click on our island already gives the right to take the foreground
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h {
            let _ = SetFocus(Some(h));
            return;
        }
        // the Win key does not: join the input of the app in front for a moment, but never a hung app's (its
        // deactivate messages would then wait, and the bar with them)
        let fg = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let other = if fg.0.is_null() || IsHungAppWindow(fg).as_bool() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let attach = other != 0 && other != me && AttachThreadInput(me, other, true).as_bool();
        let _ = SetForegroundWindow(h);
        let _ = BringWindowToTop(h);
        let _ = SetFocus(Some(h));
        if attach {
            let _ = AttachThreadInput(me, other, false);
        }
    }
}

/// Start an app on a worker: ShellExecute can take a while, and the UI thread must stay free.
fn launch_bg(id: &str) {
    // a test copy never starts anything (its self-test presses Enter in text boxes)
    if std::env::var("RTB_SELFTEST").is_ok() {
        taskbar::log(&format!("self-test: start of {id} held back"));
        return;
    }
    // every start from the bar counts: the menu's order of results comes from it
    menuhost::started(id);
    // a pinned file or folder opens with the shell
    if let Some(path) = id.strip_prefix(PATH_PIN) {
        return shell_open(path);
    }
    let id = id.to_string();
    std::thread::spawn(move || {
        let _c = util::Com::init();
        let _ = apps::launch(&id, false);
    });
}

/// Run a setting change on a worker (radios take 1-3 s), then read the status again and repaint.
/// Brightness and volume go to one worker that applies only the newest value: a WMI or COM call takes tens of ms,
/// and the UI thread never waits for it (a slider drag stayed smooth only while nothing blocked).
static LEVELS: std::sync::OnceLock<Arc<(Mutex<(Option<u32>, Option<u32>)>, std::sync::Condvar)>> = std::sync::OnceLock::new();

/// When a slider last set a level: status reads made before the worker applied it would show the old level.
static LEVEL_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn set_level(brightness: Option<u32>, volume: Option<u32>) {
    if let Ok(mut g) = LEVEL_AT.lock() {
        *g = Some(std::time::Instant::now());
    }
    let lv = LEVELS.get_or_init(|| {
        let lv = Arc::new((Mutex::new((None, None)), std::sync::Condvar::new()));
        let w = lv.clone();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            // a test copy never changes the PC
            let mode = if std::env::var("RTB_SELFTEST").is_ok() { Mode::DryRun } else { Mode::Apply };
            loop {
                let (b, v) = {
                    let Ok(mut g) = w.0.lock() else { return };
                    while g.0.is_none() && g.1.is_none() {
                        g = match w.1.wait(g) {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                    }
                    (g.0.take(), g.1.take())
                };
                if let Some(b) = b {
                    if let Err(e) = settings::set_brightness(b, mode) {
                        taskbar::log(&format!("brightness {b}: {e}"));
                    }
                }
                if let Some(v) = v {
                    if let Err(e) = audio::set_volume(v, mode) {
                        taskbar::log(&format!("volume {v}: {e}"));
                    }
                }
            }
        });
        lv
    });
    if let Ok(mut g) = lv.0.lock() {
        if brightness.is_some() {
            g.0 = brightness;
        }
        if volume.is_some() {
            g.1 = volume;
        }
        lv.1.notify_one();
    }
}

fn on_worker(slot: Arc<Mutex<Option<Status>>>, f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let _c = util::Com::init();
        f();
        let st = read_status();
        if let Ok(mut s) = slot.lock() {
            *s = Some(st);
        }
        let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            let _ = PostMessageW(Some(h), WM_STATUS, WPARAM(0), LPARAM(0));
        }
    });
}

fn bar_theme(m: &Model) -> Theme {
    // no blur (Transparency 0 %, or Windows shows no transparency now): the solid look
    Theme::styled(m.dark(), m.accent(), m.cfg.tint(), if m.cfg.blur { m.cfg.clear() } else { 0 }, m.cfg.liquid)
}

/// Whether glass may blur now: the user's Transparency is above 0 and Windows itself shows transparency (with
/// DWM's acrylic nothing is asked: it has its own rules).
fn blur_now(transp: u8) -> bool {
    transp > 0 && (!HOST_GLASS.load(Ordering::SeqCst) || blur_allowed())
}

// ---------------------------------------------------------------------------------------------------------------
// building

impl App {
    fn destroy_bars(&mut self) {
        winlist::clear_min_rects();
        for b in self.bars.drain(..) {
            // the pictures let go of the windows first
            drop(b.stage);
            for w in [b.magwin, b.shade].into_iter().flatten() {
                destroy_surface(w.surf);
            }
            if let Some(f) = b.fill {
                crate::fill::forget(HWND(f as *mut _));
                unsafe {
                    let _ = DestroyWindow(HWND(f as *mut _));
                }
            }
            for i in b.isl {
                dnd::revoke(i.surf.hwnd);
                destroy_surface(i.surf);
            }
        }
    }

    fn build_bars(&mut self) {
        // each monitor's islands go on where they were in the new windows (out, away, or sliding)
        let old: Vec<(isize, [(f32, f32, std::time::Instant); 3], bool, [bool; 3])> = self.bars.iter().map(|b| (b.mon.handle, b.fold, b.maxed, b.under)).collect();
        self.destroy_bars();
        for mon in monitors::list() {
            let now = std::time::Instant::now();
            // a new monitor: the left island turned off starts away, with no motion
            let first = |k: usize| if k == LEFT && self.m.cfg.left >= 2 { 0.0 } else { 1.0 };
            let (fold, maxed, under) = old.iter().find(|o| o.0 == mon.handle).map(|o| (o.1, o.2, o.3)).unwrap_or(([0, 1, 2].map(|k| (first(k), first(k), now)), false, [false; 3]));
            let s = mon.scale();
            let strip = crate::baropts::strip_height(&self.m.cfg, s);
            let (x, w) = (mon.rect.left, mon.rect.right - mon.rect.left);
            // the islands lie on a strip of the whole screen: any island can be dragged to any screen edge
            // (Sajjad 2026-11-29/30); the full bar keeps its top or bottom band
            let whole = !self.m.cfg.full;
            let (y, h) = if whole {
                (mon.rect.top, mon.rect.bottom - mon.rect.top)
            } else if self.m.cfg.full_top {
                (mon.rect.top, strip)
            } else {
                (mon.rect.bottom - strip, strip)
            };
            self.bars.push(Bar { isl: vec![], mon, origin: (x, y), size: (w, h), lay: BarLayout::default(), dock: vec![], hover: None, hidden_for_fullscreen: false, glide: None, preview_wait: None, mag_x: 0.0, mag: (0.0, 0.0, std::time::Instant::now()), magwin: None, shade: None, fold, maxed, under, moving: false, fill: None, fill_new: false, stage: None, paints: false });
        }
        self.last_rebuild = Some(std::time::Instant::now());
        self.reserve_strip();
        self.fill_sync();
    }

    /// A setting that needs new bar windows: made now, or (another change came within 300 ms: a setting flipped
    /// again and again) once the changes settle, 150 ms after the last. Every flip still shows at once on the
    /// windows there are (Sajjad 2026-12-01: toggling lagged and froze, and the bar lost its glass)
    fn request_rebuild(&mut self) {
        let recent = self.last_rebuild.is_some_and(|t| t.elapsed().as_millis() < 300);
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        if recent || self.rebuild_due {
            self.rebuild_due = true;
            unsafe {
                SetTimer(Some(main), T_REBUILD, 150, None);
            }
            return;
        }
        self.rebuild_now();
    }

    fn rebuild_now(&mut self) {
        self.rebuild_due = false;
        self.build_bars();
        self.fold_check();
        self.paint_all();
        self.raise_panel();
    }

    /// Every edge of its monitor the bar keeps free in "Reserve space": (ABE_* edge, pixels).
    fn keeps(&self, b: &Bar) -> Vec<(u32, i32)> {
        let c = &self.m.cfg;
        if !c.reserves() || self.m.standalone {
            return vec![];
        }
        if c.full {
            return self.strip_px(b).map(|p| (if p < 0 { taskbar::ABE_TOP } else { taskbar::ABE_BOTTOM }, p.abs())).into_iter().collect();
        }
        // an upright island is as wide as a lying one is tall
        let px = ((crate::baropts::size_metrics(c.icon_size).isl_h + EDGE * 2.0) * b.mon.scale()).ceil() as i32;
        island_edges(c.left >= 2, &c.isl_pos).into_iter().map(|e| (e, px)).collect()
    }

    /// The strip on the bar's main edge in "Reserve space" (pixels at the bottom, negative: at the top): the
    /// full-width bar's height, or the islands' band when one of them is in the bottom row. None: no strip there.
    /// The strip window under the islands follows it.
    fn strip_px(&self, b: &Bar) -> Option<i32> {
        let c = &self.m.cfg;
        if !c.reserves() || self.m.standalone {
            return None;
        }
        let s = b.mon.scale();
        let sm = crate::baropts::size_metrics(c.icon_size);
        if c.full {
            let px = (sm.full_h * s).ceil() as i32;
            return Some(if c.full_top { -px } else { px });
        }
        let bottom = [LEFT, APPS, STATUS].iter().any(|&k| !(k == LEFT && c.left >= 2) && c.isl_pos[k].is_none_or(|p| p.0 == Edge::Bottom));
        bottom.then(|| ((sm.isl_h + EDGE * 2.0) * s).ceil() as i32)
    }

    /// "Reserve space" with a maximized app on a monitor: the strip under its islands shows a heavily blurred wash
    /// of the app's own colours (read again every tick, never while one of our pages covers the app's lowest rows).
    /// The full-width bar fills its strip itself. No maximized app or Full screen: no strip window.
    fn fill_sync(&mut self) {
        let panel_open = self.panel.is_some() || self.closing.is_some();
        let px: Vec<Option<i32>> = self.bars.iter().map(|b| if self.m.cfg.full { None } else { self.strip_px(b).filter(|&p| p > 0) }).collect();
        let mut pt = POINT { x: i32::MIN / 2, y: i32::MIN / 2 };
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let mut reqs: Vec<FillReq> = vec![];
        for (i, b) in self.bars.iter_mut().enumerate() {
            let want = px[i].filter(|_| b.maxed && !b.hidden_for_fullscreen);
            match want {
                Some(px) => {
                    if b.fill.is_none() {
                        b.fill = crate::fill::create().map(|h| h.0 as isize);
                        b.fill_new = true;
                    }
                    let Some(h) = b.fill.map(|f| HWND(f as *mut _)) else { continue };
                    // the app's lowest rows are read and blurred off the UI thread: not while something of ours lies
                    // over them (a page, a menu, a preview or the grown icons while the pointer is at the bar)
                    let r = b.mon.rect;
                    let near = pt.x >= r.left && pt.x < r.right && pt.y >= r.bottom - 3 * px && pt.y < r.bottom;
                    if (!panel_open && !near) || !crate::fill::has_picture(h) {
                        reqs.push((h.0 as isize, r, px));
                    }
                    if b.fill_new {
                        b.fill_new = false;
                        let r = b.mon.rect;
                        unsafe {
                            let _ = SetWindowPos(h, Some(HWND_TOPMOST), r.left, r.bottom - px, r.right - r.left, px, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                            // under the islands and their shadows
                            for w in b.shade.iter().chain(b.isl.iter()).map(|x| x.surf.hwnd) {
                                let _ = SetWindowPos(w, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                            }
                        }
                    }
                }
                None => {
                    if let Some(f) = b.fill.take() {
                        crate::fill::forget(HWND(f as *mut _));
                        unsafe {
                            let _ = DestroyWindow(HWND(f as *mut _));
                        }
                    }
                }
            }
        }
        if !reqs.is_empty() {
            let _ = self.fill_tx.send(reqs);
        }
        // the strip follows the app: read again every 500 ms on the fill worker while a strip shows
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        let any = self.bars.iter().any(|b| b.fill.is_some());
        if !main.0.is_null() && any != self.fill_timer {
            self.fill_timer = any;
            unsafe {
                if any {
                    SetTimer(Some(main), T_FILL, 500, None);
                } else {
                    let _ = KillTimer(Some(main), T_FILL);
                }
            }
        }
    }

    /// "Reserve space" keeps the bar's strip of every screen free, like Windows' taskbar: maximized and snapped
    /// windows end above it (the full-width bar, or the islands' band at the bottom). "Full screen" keeps none.
    /// Applied by the taskbar holder (only while it hides Windows' taskbar), once quick changes settle; every
    /// restore gives the strip back.
    fn reserve_strip(&self) {
        let v = self.bars.iter().flat_map(|b| self.keeps(b).into_iter().map(|(edge, px)| (b.mon.rect, edge, px))).collect();
        rtbcore::taskbar::set_reserve(v);
    }

    // ---- Liquid Glass follows what lies behind it

    fn tone_of(&self, i: usize) -> Option<&crate::behind::Tone> {
        let c = &self.m.cfg;
        if !c.liquid || !c.blur || !blur_now(c.clear()) {
            return None;
        }
        self.tones.get(&self.bars.get(i)?.mon.handle)
    }
    /// The colours of bar `i`: those for the picture behind its glass, else the ones of every page.
    fn glass_theme(&self, i: usize) -> Theme {
        self.tone_of(i).map_or_else(|| bar_theme(&self.m), |t| t.theme(self.m.accent()))
    }
    /// The timer runs while the glass is liquid; the first look comes at once.
    fn behind_sync(&mut self) {
        let want = self.m.cfg.liquid && self.m.cfg.blur;
        if want == self.behind_timer {
            return;
        }
        self.behind_timer = want;
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            if want {
                SetTimer(Some(main), T_BEHIND, 1000, None);
                let _ = PostMessageW(Some(main), WM_TIMER, WPARAM(T_BEHIND), LPARAM(0));
            } else {
                let _ = KillTimer(Some(main), T_BEHIND);
                self.tones.clear();
            }
        }
    }
    /// Ask for the colours beside the islands: never while something of ours lies there (a page, the Start menu, a
    /// preview or grown icons at the pointer), nor under a full-screen app.
    fn behind_ask(&self) {
        if self.panel.is_some() || self.closing.is_some() || crate::startmenu::is_open() || pops::any_open() || BEHIND_BUSY.load(Ordering::SeqCst) {
            return;
        }
        let mut pt = POINT { x: i32::MIN / 2, y: i32::MIN / 2 };
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let mut asks: Vec<(isize, Vec<RECT>)> = vec![];
        for b in self.bars.iter().filter(|b| !b.hidden_for_fullscreen) {
            let s = b.mon.scale();
            let (near, far) = (12.0 * s, 34.0 * s);
            let mut v = vec![];
            for k in [LEFT, APPS, STATUS] {
                let r = b.lay.rest[k];
                if r.w <= 0.0 || r.h <= 0.0 {
                    continue;
                }
                let (x0, y0, x1, y1) = match b.lay.edge[k] {
                    Edge::Bottom => (r.x, r.y - far, r.r(), r.y - near),
                    Edge::Top => (r.x, r.b() + near, r.r(), r.b() + far),
                    Edge::Left => (r.r() + near, r.y, r.r() + far, r.b()),
                    Edge::Right => (r.x - far, r.y, r.x - near, r.b()),
                };
                let (ox, oy) = (b.origin.0 as f32, b.origin.1 as f32);
                v.push(RECT { left: (ox + x0) as i32, top: (oy + y0) as i32, right: (ox + x1) as i32, bottom: (oy + y1) as i32 });
            }
            let room = (90.0 * s) as i32;
            let at = v.iter().any(|r| pt.x >= r.left - room && pt.x < r.right + room && pt.y >= r.top - room && pt.y < r.bottom + room);
            if !v.is_empty() && !at {
                asks.push((b.mon.handle, v));
            }
        }
        if asks.is_empty() {
            return;
        }
        BEHIND_BUSY.store(true, Ordering::SeqCst);
        std::thread::spawn(move || {
            let got: Vec<(isize, C)> = asks.into_iter().filter_map(|(m, v)| Some((m, crate::behind::mean(&v)?))).collect();
            if let Ok(mut g) = BEHIND_SLOT.lock() {
                *g = got;
            }
            BEHIND_BUSY.store(false, Ordering::SeqCst);
            unsafe {
                let _ = PostMessageW(Some(HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _)), WM_BEHIND, WPARAM(0), LPARAM(0));
            }
        });
    }
    fn behind_ready(&mut self) {
        let got = BEHIND_SLOT.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default();
        let (accent, soft) = (self.m.accent(), settings::animations_on());
        let mut new = false;
        for (m, c) in got {
            let changed = match self.tones.get_mut(&m) {
                Some(t) => t.follow(c, accent, soft),
                None => {
                    self.tones.insert(m, crate::behind::Tone::new(c));
                    true
                }
            };
            if changed {
                new = true;
                for i in (0..self.bars.len()).filter(|&i| self.bars[i].mon.handle == m).collect::<Vec<_>>() {
                    self.paint_bar(i);
                }
            }
        }
        if new {
            unsafe {
                SetTimer(Some(HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _)), T_TONE, 16, None);
            }
        }
    }
    /// One frame of a look that comes in (and a last one when it is there).
    fn tone_step(&mut self) {
        let mut more = false;
        for i in 0..self.bars.len() {
            more |= self.tone_of(i).is_some_and(|t| t.moving());
            self.paint_bar(i);
        }
        if !more {
            unsafe {
                let _ = KillTimer(Some(HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _)), T_TONE);
            }
        }
    }

    fn paint_bar(&mut self, i: usize) {
        if self.m.standalone {
            return;
        }
        // tests: how long each bar frame takes (RTB_SELFTEST / RTB_TRACE_FRAMES)
        let t0 = std::time::Instant::now();
        self.behind_sync();
        self.m.on_glass = self.tone_of(i).map(|_| self.glass_theme(i).dark);
        self.paint_bar_now(i);
        self.m.on_glass = None;
        if motion::tracing().is_some() {
            motion::trace(if self.staged(i) { "stage" } else { "paint" }, t0);
        }
        if trace_frames() {
            if let Ok(mut v) = PAINT_MS.lock() {
                v.push(t0.elapsed().as_secs_f32() * 1000.0);
            }
        }
    }

    fn paint_bar_now(&mut self, i: usize) {
        // a dialog in front stands for its app's window
        let front = winlist::front_of(self.m.fg, &self.m.windows);
        let t = self.glass_theme(i);
        let multi = self.bars.len() > 1;
        self.m.bar_i = i;
        let staged = self.staged(i);
        if !staged {
            self.stage_leave(i, false);
        }
        let Some(b) = self.bars.get_mut(i) else { return };
        let s = b.mon.scale();
        // one bar per monitor: more than one bar means more than one screen (no monitor walk on every frame)
        let monitor = if multi { Some(b.mon.handle) } else { None };
        let old_keys: Vec<String> = b.dock.iter().map(|d| d.key.clone()).collect();
        let mut lost = false;
        b.dock = if self.m.cfg.never_combine {
            crate::baropts::dock_uncombined(&self.m.cfg.pins, &self.m.apps, &self.m.windows, front, monitor)
        } else {
            dock(&self.m.cfg.pins, &self.m.apps, &self.m.windows, front, monitor)
        };
        dnd::apply_run_order(&mut b.dock, &self.m.run_order);
        crate::signs::forget_gone(&mut self.m);
        // the tiles moved (a window opened or closed): the hover follows the pointer, not the old index
        let moved = b.dock.iter().map(|d| &d.key).ne(old_keys.iter());
        if moved && matches!(b.hover, Some(Hit::Dock(_))) {
            b.hover = None;
            b.glide = None;
        }
        let (w, h) = (b.size.0 as f32, b.size.1 as f32);
        let mo = Motion {
            mag: if self.m.cfg.magnify { Some((b.mag_x, ease_val(&b.mag, MAG_S).0)) } else { None },
            fold: b.fold.map(|f| ease_val(&f, FOLD_S).0),
        };
        let lay = layout_bar(&self.meas, &self.m, &b.dock, w, h, s, &mo);
        if staged {
            return self.stage_bar(i, lay, moved);
        }
        // motion: the hover plate glides between tiles in 120 ms
        self.m.hover_glide = match b.glide {
            Some((from, to, t0)) => {
                let k = (t0.elapsed().as_secs_f32() / (0.12 * ANIM)).min(1.0);
                let e = 1.0 - (1.0 - k).powi(3);
                if k >= 1.0 {
                    b.glide = None;
                    None
                } else {
                    Some(R::new(from.x + (to.x - from.x) * e, from.y + (to.y - from.y) * e, from.w + (to.w - from.w) * e, from.h + (to.h - from.h) * e))
                }
            }
            None => None,
        };
        let pills: Vec<R> = lay.islands().iter().map(|r| R::new(r.x.floor(), r.y.floor(), r.w.ceil(), r.h.ceil())).collect();
        let plates = lay.plates(s);
        let apps_k = lay.apps_index();
        let blur = self.m.cfg.blur;
        let show = if b.hidden_for_fullscreen { SWP_HIDEWINDOW } else { SWP_SHOWWINDOW };
        let t_prep = std::time::Instant::now();
        let mut flush_ms = 0.0f32;
        // one window per island: add and remove to match the layout
        while b.isl.len() > pills.len() {
            if let Some(i) = b.isl.pop() {
                dnd::revoke(i.surf.hwnd);
                destroy_surface(i.surf);
            }
        }
        // only a new window changes the stacking order. A window that moves or grows keeps its place: putting
        // an island on top again each frame hid the magnifier's icons behind it until the magnifier window was
        // raised a few milliseconds later (the blink, Sajjad 2026-11-28)
        let mut restack = false;
        while b.isl.len() < pills.len() {
            let Some(hwnd) = create_window(BAR_CLASS, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, 0, 0, 1, 1) else { break };
            let Some(surf) = glass_surface(self.dev, hwnd, blur, true) else {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                break;
            };
            dnd::register(hwnd);
            b.isl.push(Island { surf, rect: R::default(), rgn: None });
            restack = true;
        }
        for (k, isl) in b.isl.iter_mut().enumerate() {
            let pill = pills[k];
            let glassy = isl.surf.glass.is_some();
            // the apps island's window: with a backdrop visual the glass may be smaller than its window, so the
            // window is made once for the widest magnified island plus the room the icons grow into. While the
            // magnifier works nothing about the window changes: a window call and the picture drawn for it reach
            // the screen in different frames, and that shows as a jump
            let roomy = glassy && self.m.cfg.magnify && Some(k) == apps_k && !lay.handle[APPS];
            let win = if roomy {
                // never past the screen's sides (the next monitor), whatever edge the island is at
                let r = lay.mag_window(s);
                let (x0, y0) = (r.x.max(0.0), r.y.max(0.0));
                R::new(x0, y0, (r.r().min(w) - x0).max(1.0), (r.b().min(h) - y0).max(1.0))
            } else {
                pill
            };
            let moved_win = win != isl.rect;
            if moved_win {
                isl.rect = win;
                unsafe {
                    let _ = SetWindowPos(isl.surf.hwnd, None, b.origin.0 + win.x as i32, b.origin.1 + win.y as i32, win.w as i32, win.h as i32, SWP_NOACTIVATE | SWP_NOZORDER | show);
                }
                if let Some(sw) = isl.surf.swap.as_mut() {
                    lost |= sw.resize(&isl.surf.cv, win.w as u32, win.h as u32).is_err();
                }
            }
            if glassy {
                // no rounded region: a region cuts our picture with a hard stepped edge. Only the roomy apps
                // window gets one, a plain rectangle: at rest it takes the pointer on the island alone; while
                // the magnifier is on, on all of itself. It changes when the magnifier starts and ends, never
                // in between
                let want = if roomy && !lay.mag_on { Some(((pill.x - win.x) as i32, (pill.y - win.y) as i32, (pill.r() - win.x) as i32, (pill.b() - win.y) as i32)) } else { None };
                if isl.rgn != Some(want) {
                    isl.rgn = Some(want);
                    unsafe {
                        // the system owns the region after this call
                        let rgn = want.map(|(x0, y0, x1, y1)| CreateRectRgn(x0, y0, x1, y1));
                        if SetWindowRgn(isl.surf.hwnd, rgn, false) == 0 {
                            if let Some(g) = rgn {
                                let _ = DeleteObject(g.into());
                            }
                        }
                    }
                }
            } else if moved_win {
                // DWM's acrylic: pills are fully round (a thin handle too)
                let rad = if win.w <= (HANDLE_W * s).ceil() + 1.0 { 0 } else { win.h.min(win.w).min(RAD * 2.0 * s) as i32 };
                set_region(isl.surf.hwnd, &[(0, 0, win.w as i32, win.h as i32)], rad);
            }
            let cv = &isl.surf.cv;
            unsafe {
                cv.dc.BeginDraw();
                cv.offset(0.0, 0.0);
                cv.clear(C(0.0, 0.0, 0.0, 0.0));
            }
            cv.offset(-win.x, -win.y);
            // this island only: the window may be wider than it, and every other island has its own window
            cv.clip(pill);
            self.m.page_on = page_on(self.panel.as_ref(), self.menu_on, i);
            self.m.draw_only = Some(pill);
            draw_bar(cv, &t, &mut self.m, &mut isl.surf.icons, &b.dock, &lay, s, None, b.hover);
            self.m.draw_only = None;
            cv.unclip();
            // the grown icons, in the same picture as the island under them: one present shows both
            if roomy && lay.mag_on {
                draw_mag(cv, &t, &mut self.m, &mut isl.surf.icons, &b.dock, &lay, s);
            }
            cv.offset(0.0, 0.0);
            let tf = std::time::Instant::now();
            let drawn = unsafe { cv.dc.EndDraw(None, None) };
            if drawn.is_err_and(|e| e.code() == windows::Win32::Foundation::D2DERR_RECREATE_TARGET) {
                lost = true;
            }
            if let Some(sw) = &isl.surf.swap {
                lost |= !sw.present();
            }
            flush_ms += tf.elapsed().as_secs_f32() * 1000.0;
            // the blur behind the glass takes the plate's own shape (after the present, so both go together)
            if let Some(g) = isl.surf.glass.as_mut() {
                let shape = plates.get(k).copied().flatten().filter(|_| blur).map(|(r, rad)| (R::new(r.x - win.x, r.y - win.y, r.w, r.h), rad));
                if g.set(shape, crate::theme::blur_k(self.m.cfg.clear())) {
                    g.commit();
                }
            }
        }
        if trace_frames() {
            if let Ok(mut v) = PART_MS.lock() {
                v.push((t_prep.elapsed().as_secs_f32() * 1000.0, flush_ms));
            }
        }
        // the magnifier window: only with DWM's acrylic, where the apps island's window must be exactly the
        // island (the acrylic fills the window). Above the island while icons are grown, hidden otherwise
        let own_mag_window = apps_k.and_then(|k| b.isl.get(k)).is_some_and(|isl| isl.surf.glass.is_none());
        if lay.mag_on && own_mag_window && !b.hidden_for_fullscreen {
            if b.magwin.is_none() {
                if let Some(hwnd) = create_window(MAG_CLASS, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, 0, 0, 1, 1) {
                    if let Some(surf) = surface(self.dev, hwnd, 1, 1) {
                        b.magwin = Some(Island { surf, rect: R::default(), rgn: None });
                    } else {
                        unsafe {
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                }
            }
            if let Some(mw) = b.magwin.as_mut() {
                let room = (MAG_ROOM * s).ceil();
                let a = lay.apps_isl;
                // the island and the room its icons grow into, away from its wall
                let r = match lay.edge[APPS] {
                    Edge::Bottom => R::new(a.x, a.y - room, a.w, a.h + room),
                    Edge::Top => R::new(a.x, a.y, a.w, a.h + room),
                    Edge::Left => R::new(a.x, a.y, a.w + room, a.h),
                    Edge::Right => R::new(a.x - room, a.y, a.w + room, a.h),
                };
                let r = R::new(r.x.floor(), r.y.floor(), r.w.ceil(), r.h.ceil());
                if r != mw.rect {
                    // to the top when it shows; after that it keeps its place above the islands
                    let first = mw.rect == R::default();
                    mw.rect = r;
                    unsafe {
                        let _ = SetWindowPos(mw.surf.hwnd, Some(HWND_TOPMOST), b.origin.0 + r.x as i32, b.origin.1 + r.y as i32, r.w as i32, r.h as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW | if first { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOZORDER });
                    }
                    if let Some(sw) = mw.surf.swap.as_mut() {
                        lost |= sw.resize(&mw.surf.cv, r.w as u32, r.h as u32).is_err();
                    }
                }
                if restack {
                    unsafe {
                        let _ = SetWindowPos(mw.surf.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                    }
                }
                unsafe {
                    let a = lay.apps_isl;
                    let rgn = CreateRectRgn((a.x - r.x) as i32, (a.y - r.y) as i32, (a.r() - r.x) as i32, (a.b() - r.y) as i32);
                    for (hr, hh) in &lay.hits {
                        if let Hit::Dock(i) = hh {
                            let g = lay.mag_icon(*hr, *i, s);
                            let one = CreateRectRgn((g.x - r.x) as i32 - 2, (g.y - r.y) as i32 - 2, (g.r() - r.x) as i32 + 2, (g.b() - r.y) as i32 + 2);
                            let _ = CombineRgn(Some(rgn), Some(rgn), Some(one), RGN_OR);
                            let _ = DeleteObject(one.into());
                        }
                    }
                    SetWindowRgn(mw.surf.hwnd, Some(rgn), false);
                }
                let cv = &mw.surf.cv;
                unsafe {
                    cv.dc.BeginDraw();
                    cv.offset(0.0, 0.0);
                    cv.clear(C(0.0, 0.0, 0.0, 0.0));
                }
                cv.offset(-r.x, -r.y);
                draw_mag(cv, &t, &mut self.m, &mut mw.surf.icons, &b.dock, &lay, s);
                cv.offset(0.0, 0.0);
                let drawn = unsafe { cv.dc.EndDraw(None, None) };
                if drawn.is_err_and(|e| e.code() == windows::Win32::Foundation::D2DERR_RECREATE_TARGET) {
                    lost = true;
                }
                if let Some(sw) = &mw.surf.swap {
                    lost |= !sw.present();
                }
            }
        } else if let Some(mw) = b.magwin.as_mut() {
            if mw.rect != R::default() {
                mw.rect = R::default();
                unsafe {
                    let _ = ShowWindow(mw.surf.hwnd, SW_HIDE);
                }
            }
        }
        if lost {
            self.device_lost = true;
        }
        self.bar_painted(i, lay, moved);
    }

    /// What follows once bar `i` shows `lay` (`moved`: its tiles are others than before).
    fn bar_painted(&mut self, i: usize, lay: BarLayout, moved: bool) {
        let multi = self.bars.len() > 1;
        let b = &mut self.bars[i];
        // where each window's button is on the screen: Windows minimizes the window into it and brings it back out
        // of it (the tile's resting place, also while its island is away)
        let mut mins = vec![];
        for (k, d) in b.dock.iter().enumerate() {
            if let Some(r) = lay.rest_hit(Hit::Dock(k)) {
                let (x, y) = (b.origin.0 as f32 + r.x, b.origin.1 as f32 + r.y);
                let rc = [x.round() as i16, y.round() as i16, (x + r.w).round() as i16, (y + r.h).round() as i16];
                // a pin may stand for windows of another screen: those minimize into their own bar
                let here = |w: &&isize| !multi || self.m.windows.iter().any(|x| x.hwnd == **w && x.monitor == b.mon.handle);
                mins.extend(d.windows.iter().filter(here).map(|w| (*w, rc)));
            }
        }
        winlist::set_min_rects(b.mon.handle, mins);
        b.lay = lay;
        // a tile's menu or preview belongs to that app: when the tiles moved under it, it closes (its index now
        // points at another app, and "Close window" would close the wrong one)
        // tiles began to slide in this frame: the motion timer paints the rest
        if self.m.fxb.running() {
            start_anim();
        }
        if moved {
            let stale = self.panel.as_ref().is_some_and(|p| {
                p.bar == i
                    && match p.kind {
                        PanelKind::Menu(d) | PanelKind::Preview(d) => self.bars[i].dock.get(d).map(|x| &x.key) != p.item_key.as_ref(),
                        _ => false,
                    }
            });
            if stale {
                self.close_panel();
            }
        }
    }

    /// Blur on or off, from the Transparency setting and from Windows itself (Transparency effects, energy
    /// saver). A backdrop visual follows at the next paint; DWM's acrylic is switched here. True when it changed.
    fn blur_changed(&mut self) -> bool {
        let on = blur_now(self.m.cfg.clear());
        if on == self.m.cfg.blur {
            return false;
        }
        self.m.cfg.blur = on;
        for s in self.bars.iter().flat_map(|b| b.isl.iter().map(|i| &i.surf)).chain(self.panel.iter().map(|p| &p.surf)) {
            if s.glass.is_none() {
                set_acrylic(s.hwnd, on);
            }
        }
        true
    }

    fn paint_all(&mut self) {
        menuhost::follow_look(&self.m);
        menuhost::follow_conf(&self.m);
        self.icons_follow_theme();
        for i in 0..self.bars.len() {
            self.paint_bar(i);
        }
        self.paint_panel();
    }

    /// A new light or dark look: every icon is made again. Windows gives apps (packaged apps, tray icons) other
    /// pictures for a light and a dark bar, and the old ones stayed white on a light bar (Sajjad 2026-11-28).
    fn icons_follow_theme(&mut self) {
        static LAST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
        let now = if self.m.dark() { 2 } else { 1 };
        let was = LAST.swap(now, Ordering::SeqCst);
        if was == 0 || was == now {
            return;
        }
        self.m.icons.retain(|k, _| k.contains("|thumb:"));
        for b in self.bars.iter_mut() {
            for i in b.isl.iter_mut() {
                i.surf.icons.0.clear();
            }
            if let Some(w) = b.magwin.as_mut() {
                w.surf.icons.0.clear();
            }
        }
        if let Some(p) = self.panel.as_mut() {
            p.surf.icons.0.clear();
        }
    }

    fn open_panel(&mut self, kind: PanelKind, bar: usize) {
        let t_open = std::time::Instant::now();
        self.drop_drag_state();
        self.open_panel_inner(kind, bar);
        if page_island(kind).is_some() {
            self.fold_check();
        }
        if matches!(kind, PanelKind::Settings | PanelKind::DockOverflow) {
            self.mark_page_buttons();
        }
        // how long a page takes from the click (or key) to its first frame on screen
        if std::env::var("RTB_SELFTEST").is_ok() || std::env::var("RTB_TRACE_OPEN").is_ok() {
            selftest_log(&format!("open {kind:?}: {:.1} ms", t_open.elapsed().as_secs_f64() * 1000.0));
        }
    }

    fn open_panel_inner(&mut self, kind: PanelKind, bar: usize) {
        self.unfocus_bar();
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        if !main.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(main), T_TRAY_CLOSE);
            }
        }
        let Some(b) = self.bars.get(bar) else { return };
        let mon = b.mon.clone();
        let (x, y) = (mon.rect.left, mon.rect.top);
        // the window is made tiny and hidden; the first paint measures the panel and sizes the window to it,
        // so the blur behind covers the panel only (Sajjad: nothing else on the screen may blur)
        let ex = match kind {
            PanelKind::Tip(_) => WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            PanelKind::Preview(_) => WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            _ => WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        };
        let Some(hwnd) = create_window(PANEL_CLASS, ex, x, y, 1, 1) else { return };
        // window previews keep DWM's acrylic: DWM draws its live thumbnails into that window, and whether they
        // lie above a backdrop visual was never seen on a real screen
        let Some(surf) = glass_surface(self.dev, hwnd, self.m.cfg.blur, !matches!(kind, PanelKind::Preview(_))) else {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return;
        };
        if surf.glass.is_none() {
            // DWM's acrylic fills the window: its rounded corners come from DWM too
            round_corners(hwnd);
        }
        let item_key = match kind {
            PanelKind::Menu(d) | PanelKind::Preview(d) => self.bars.get(bar).and_then(|b| b.dock.get(d)).map(|x| x.key.clone()),
            _ => None,
        };
        // the old page goes only now: the focus never falls back to another app in between (a page opened from
        // another page used to lose the focus and close itself)
        let old = self.panel.take();
        let m = &mut self.m;
        m.hover = None;
        m.pressed = None;
        m.panel_focus = None;
        m.panel_focus_snap = true;
        m.plate = None;
        m.armed = None;
        m.caret = true;
        if let Some((EditField::AiPrompt, f)) = m.edit.take() {
            m.ai_prompt = f.text;
        }
        m.fptr = None;
        m.fdrag = false;
        m.flast = None;
        if kind == PanelKind::DockOverflow {
            m.ovf_scroll = 0.0;
        }
        if matches!(kind, PanelKind::Preview(_)) {
            m.prev_scroll = 0.0;
            dnd::register_preview(hwnd);
        }
        if kind == PanelKind::Quick {
            m.ai_last = rtbcore::aiwall::last_saved();
            // it always opens on the first tile page
            m.qtpage = 0;
            m.qdrag = None;
            m.qland = None;
            m.fx.snap("qgrid", 0.0);
            for k in 0..4 {
                m.fx.snap(&format!("qdot:{k}"), if k == 0 { 1.0 } else { 0.0 });
            }
        }
        if kind == PanelKind::Quick {
            m.ai_on = rtbcore::aiwall::enabled();
            m.ai_key = rtbcore::aiwall::has_key();
            m.ai_gemini = rtbcore::aiwall::use_gemini();
        }
        if kind == PanelKind::Quick {
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                SetTimer(Some(main), T_CARET, 530, None);
            }
        }
        // Quick Settings shows everything: full status reads while it is open, and one right now
        crate::model::STATUS_FULL.store(kind == PanelKind::Quick, Ordering::SeqCst);
        if kind == PanelKind::Quick {
            unsafe {
                SetTimer(Some(HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _)), T_SETTING, 1, None);
            }
            self.load_thumbs();
            m_reset_qpage(&mut self.m);
            let _ = self.q_tx.send(QJob::Load(QPage::Project, false));
        }
        self.panel = Some(Panel { kind, surf, bar, origin: (x, y), rect: R::default(), glass_rect: R::default(), hits: vec![], hover: None, sliders: vec![], drag: None, born: std::time::Instant::now(), rise: 0, thumbs: vec![], thumbs_for: vec![], item_key, out: None, from: panel_from(kind) });
        self.paint_panel();
        unsafe {
            if matches!(kind, PanelKind::Tip(_)) {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE);
            } else if matches!(kind, PanelKind::Preview(_)) {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE);
                let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                self.preview_miss = false;
                SetTimer(Some(main), T_PREVIEW_CLOSE, 250, None);
            } else {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                force_foreground(hwnd);
            }
        }
        if let Some(p) = old {
            destroy_panel(p);
        }
    }

    /// Make an AI wallpaper for this monitor from the prompt (on a worker; a light runs along Create meanwhile).
    fn ai_create(&mut self) {
        // the prompt box keeps the keys (change a word, Enter again)
        if let Some((EditField::AiPrompt, b)) = self.m.edit.as_ref() {
            self.m.ai_prompt = b.text.clone();
        }
        if matches!(self.m.ai, AiState::Working(_)) {
            return;
        }
        if !self.m.ai_on || (self.m.ai_gemini && !self.m.ai_key) {
            self.m.ai = AiState::Failed(if !self.m.ai_on { "Turn on AI wallpapers in Settings".into() } else { "Add your Gemini key in Settings".into() });
            return;
        }
        if self.m.ai_prompt.trim().is_empty() {
            self.m.ai = AiState::Failed("Type what the picture should show".into());
            return;
        }
        let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
        let Some(mon) = self.bars.get(bar).map(|b| b.mon.rect) else { return };
        let (w, h) = ((mon.right - mon.left).max(1) as u32, (mon.bottom - mon.top).max(1) as u32);
        let prompt = self.m.ai_prompt.clone();
        self.m.ai = AiState::Working(std::time::Instant::now());
        let slot = self.ai_slot.clone();
        let icons = self.icon_slot.clone();
        // its preview in the AI page's frame (and the small one of the background rows)
        let tw: Vec<u32> = self.bars.iter().flat_map(|b| [crate::ui::thumb_px(true, b.mon.scale()), crate::ui::thumb_px(false, b.mon.scale())]).collect();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            let r = rtbcore::aiwall::generate(&prompt, w, h, false);
            if let Ok(p) = &r {
                // its preview, read here too
                let mut batch = vec![];
                for n in tw {
                    batch.push((format!("{n}|thumb:{p}"), rtbcore::icons::picture_thumb(p, n, n * 5 / 8)));
                }
                if let Ok(mut v) = icons.lock() {
                    v.append(&mut batch);
                }
            }
            if let Ok(mut s) = slot.lock() {
                *s = Some(r);
            }
            let hw = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = PostMessageW(Some(hw), WM_ICONS, WPARAM(0), LPARAM(0));
                let _ = PostMessageW(Some(hw), WM_AIWALL, WPARAM(0), LPARAM(0));
            }
        });
        // the frame's light moves on the motion timer while the picture is made
        start_anim();
    }

    /// Enter in a text field: keep what was typed (the AI prompt starts a picture).
    fn commit_edit(&mut self) {
        let Some((f, fld)) = self.m.edit.take() else { return };
        let b = fld.text;
        match f {
            EditField::AiPrompt => {
                self.m.ai_prompt = b;
                self.ai_create();
            }
            EditField::WifiPass => self.m.qpass = b,
            EditField::WifiSsid => self.m.qssid = b,
            EditField::BtPin => self.m.qbt_pin = b,
        }
    }

    /// Read the background pictures' thumbnails on a worker (a 4K picture takes ~50 ms to decode).
    fn load_thumbs(&self) {
        let bg = &self.m.status.background;
        let mut paths: Vec<String> = self.m.cfg.recent_wallpapers(bg);
        if !bg.current.is_empty() && !paths.iter().any(|p| p.eq_ignore_ascii_case(&bg.current)) {
            paths.push(bg.current.clone());
        }
        // the small size (rows, recent tiles) for every picture, the page's preview size too for the current one
        let sizes: Vec<u32> = self.bars.iter().flat_map(|b| [crate::ui::thumb_px(false, b.mon.scale()), crate::ui::thumb_px(true, b.mon.scale())]).collect();
        let current = bg.current.clone();
        // the AI page shows the newest AI picture big
        let ai_last = self.m.ai_last.clone().unwrap_or_default();
        if !ai_last.is_empty() {
            paths.push(ai_last.clone());
        }
        let have: Vec<String> = self.m.icons.keys().cloned().collect();
        let slot = self.icon_slot.clone();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            let mut batch = vec![];
            for p in &paths {
                for (k, &n) in sizes.iter().enumerate() {
                    if k % 2 == 1 && *p != current && *p != ai_last {
                        continue;
                    }
                    let key = format!("{n}|thumb:{p}");
                    if !have.contains(&key) {
                        batch.push((key, rtbcore::icons::picture_thumb(p, n, n * 5 / 8)));
                    }
                }
            }
            if batch.is_empty() {
                return;
            }
            if let Ok(mut v) = slot.lock() {
                v.append(&mut batch);
            }
            let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = PostMessageW(Some(h), WM_ICONS, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn close_panel(&mut self) {
        self.overflow_tip.hide();
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        if !main.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(main), T_TRAY_CLOSE);
            }
        }
        crate::model::STATUS_FULL.store(false, Ordering::SeqCst);
        self.drop_drag_state();
        if let Some(mut p) = self.panel.take() {
            if matches!(p.kind, PanelKind::Preview(_) | PanelKind::Tip(_)) || self.m.standalone || self.device_lost {
                destroy_panel(p);
            } else {
                // it sinks and fades out; clicks go nowhere meanwhile
                if let Some(old) = self.closing.take() {
                    destroy_panel(old);
                }
                unsafe {
                    let _ = EnableWindow(p.surf.hwnd, false);
                }
                p.out = Some(std::time::Instant::now());
                self.closing = Some(p);
                start_anim();
            }
            // the Settings-only window ends with its page
            if self.m.standalone {
                unsafe { PostQuitMessage(0) };
            }
        }
        self.m.hover = None;
        self.m.pressed = None;
        self.mark_page_buttons();
    }

    /// Start and Search show whether their page is open (the mark fades).
    fn mark_page_buttons(&mut self) {
        for i in 0..self.bars.len() {
            self.paint_bar(i);
        }
        start_anim();
    }

    fn paint_panel(&mut self) {
        let t = bar_theme(&self.m);
        let Some(p) = self.panel.as_mut() else { return };
        let has_shadow = p.surf.glass.is_some() && !matches!(p.kind, PanelKind::Tip(_) | PanelKind::Preview(_));
        let Some(b) = self.bars.get(p.bar) else { return };
        let s = b.mon.scale();
        let (w, h) = ((b.mon.rect.right - b.mon.rect.left) as f32, (b.mon.rect.bottom - b.mon.rect.top) as f32);
        // islands in panel (monitor) coordinates
        let off_y = (b.origin.1 - p.origin.1) as f32;
        let shift = |r: R| R::new(r.x, r.y + off_y, r.w, r.h);
        // pages open where the islands are when out (never at one that slides, or at a handle)
        let hit_rect = |want: Hit| b.lay.rest_hit(want).map(shift);
        // motion: a page grows out of the button it belongs to and fades in (a soft landing), and goes back into
        // it when it closes; one without a button only fades
        let k = (p.born.elapsed().as_secs_f32() / open_s(t.liquid)).min(1.0);
        let grow_in = 1.0 - (1.0 - k).powi(4);
        let mut ease = (k / if t.liquid { 0.24 } else { 0.55 }).min(1.0);
        // (Liquid Glass: like a drop, a little too far and back)
        let mut grow = if t.liquid && k < 1.0 { drop_out(k) } else { grow_in };
        if let Some(t0) = p.out {
            // closing: back into the button, faster, picking up speed
            let ko = (t0.elapsed().as_secs_f32() / CLOSE_S).min(1.0);
            grow = grow.min(1.0 - ko * ko);
            ease = ease.min(1.0 - ko.powi(3));
        }
        // the blur behind the page comes and goes with the page (a page that only changes keeps it)
        let glass_op = ease;
        // where the page grows from: the point of its edge nearest its button (monitor coordinates)
        let fly = p.from.and_then(|hh| hit_rect(hh).or_else(|| if let Hit::Workspace(i) = hh { hit_rect(Hit::Desk(i)) } else { None })).filter(|_| p.rect.w > 0.0 && (grow - 1.0).abs() > 0.001).map(|a| {
            let r = if p.glass_rect.w > 0.0 { p.glass_rect } else { p.rect };
            let cx = within(a.cx(), r.x + 12.0 * s, r.r() - 12.0 * s);
            let cy = if a.cy() >= r.b() { r.b() } else if a.cy() <= r.y { r.y } else { a.cy() };
            (FLY_FROM + (1.0 - FLY_FROM) * grow, cx, cy)
        });
        let cv = &p.surf.cv;
        let (ox, oy) = (p.rect.x, p.rect.y);
        unsafe {
            cv.dc.BeginDraw();
            cv.offset(0.0, 0.0);
            cv.clear(C(0.0, 0.0, 0.0, 0.0));
        }
        let layer = p.rect.w > 0.0 && ease < 1.0 && cv.push_opacity(R::new(0.0, 0.0, p.rect.w, p.rect.h), ease);
        match fly {
            Some((k, cx, cy)) => cv.offset_scaled(-ox, -oy, k, cx - ox, cy - oy),
            None => cv.offset(-ox, -oy),
        }
        let mut frames = vec![];
        // pages, menus and tooltips open beside their island, toward the middle of the screen
        self.m.scr_w = w;
        self.m.scr_h = h;
        let isl_k = match p.kind {
            PanelKind::Tip(hh) => hit_island(&hh),
            k => page_island(k),
        };
        self.m.pop_edge = isl_k.map(|k| b.lay.edge[k]).unwrap_or(Edge::Bottom);
        // the calendar and Quick Settings line up with the status island's end at a screen wall
        self.m.pop_isl = match (p.kind, isl_k) {
            // only the pages that open from the island's wall end (Sajjad 2026-12-01): the tray's overflow stays
            // right above its own button, the menus beside theirs
            (PanelKind::Calendar | PanelKind::Quick, Some(STATUS)) => shift(b.lay.rest[STATUS]),
            _ => R::default(),
        };
        let (panel_r, hits, sliders) = match p.kind {
            PanelKind::Quick => {
                self.m.scr_h = (b.mon.rect.bottom - b.mon.rect.top) as f32;
                let q = draw_quick(cv, &t, &mut self.m, &mut p.surf.icons, shift(b.lay.rest[STATUS]), s, None);
                (q.panel, q.hits, q.sliders)
            }
            PanelKind::Tray => {
                let anchor = hit_rect(Hit::Tray).unwrap_or(shift(b.lay.rest[STATUS]));
                crate::trayui::draw_tray(cv, &t, &mut self.m, &mut p.surf.icons, anchor, s)
            }
            PanelKind::DockOverflow => {
                let anchor = hit_rect(Hit::DockOverflow).unwrap_or(shift(b.lay.rest[APPS]));
                let start = b.lay.overflow_start.unwrap_or(b.dock.len());
                crate::overflow::draw_dock_overflow(cv, &t, &mut self.m, &mut p.surf.icons, &b.dock, start, anchor, s)
            }
            PanelKind::Menu(i) => {
                let rows = b.dock.get(i).map(|d| dock_menu(d, &self.m)).unwrap_or_default();
                let anchor = hit_rect(Hit::Dock(i)).or_else(|| hit_rect(Hit::DockOverflow)).unwrap_or(shift(b.lay.rest[APPS]));
                let (r, hs) = draw_menu(cv, &t, &self.m, &rows, anchor, w, s, p.hover);
                (r, hs, vec![])
            }
            PanelKind::WsMenu(i) => {
                let rows = ws_menu(&self.m);
                let anchor = hit_rect(Hit::Workspace(i)).or_else(|| hit_rect(Hit::Desk(i))).unwrap_or(shift(b.lay.rest[LEFT]));
                let (r, hs) = draw_menu(cv, &t, &self.m, &rows, anchor, w, s, p.hover);
                (r, hs, vec![])
            }
            PanelKind::Tip(hh) => {
                let anchor = hit_rect(hh).unwrap_or(shift(b.lay.rest[STATUS]));
                let text = tip_text(&self.m, hh, &b.dock).unwrap_or_default();
                (draw_tip(cv, &t, &self.m, &text, anchor, w, s), vec![], vec![])
            }
            PanelKind::BarMenu(k) => {
                let rows = bar_menu(k, &self.m);
                let anchor = match k {
                    BarMenu::Lang => hit_rect(Hit::Lang),
                    BarMenu::Clock => hit_rect(Hit::Clock),
                    BarMenu::Start | BarMenu::Power => hit_rect(Hit::Start),
                    BarMenu::Status => hit_rect(Hit::Quick),
                    BarMenu::Usb => hit_rect(Hit::Sign(crate::signs::USB)),
                    BarMenu::Bar => None,
                }
                .unwrap_or(shift(self.menu_at));
                let (r, hs) = draw_menu(cv, &t, &self.m, &rows, anchor, w, s, p.hover);
                (r, hs, vec![])
            }
            PanelKind::Calendar => {
                let anchor = hit_rect(Hit::Clock).unwrap_or(shift(b.lay.rest[STATUS]));
                let (r, hs) = crate::calpage::draw_calendar(cv, &t, &self.m, anchor, w, h, s, p.hover);
                (r, hs, vec![])
            }
            PanelKind::Settings => {
                crate::setpage::draw_settings(cv, &t, &mut self.m, w, h, s, p.hover, None)
            }
            PanelKind::Preview(i) => {
                let d = b.dock.get(i).cloned().unwrap_or_default();
                let anchor = hit_rect(Hit::Dock(i)).or_else(|| hit_rect(Hit::DockOverflow)).unwrap_or(shift(b.lay.rest[APPS]));
                let (r, hs, fr) = crate::preview::draw_preview_grid(cv, &t, &mut self.m, &mut p.surf.icons, &d, anchor, w, h, s, p.hover);
                frames = fr;
                (r, hs, vec![])
            }
            PanelKind::ThumbMenu(hw) => {
                let rows = crate::preview::thumb_menu(hw);
                let anchor = shift(self.menu_at);
                let (r, hs) = draw_menu(cv, &t, &self.m, &rows, anchor, w, s, p.hover);
                (r, hs, vec![])
            }
        };
        // Gliding keyboard focus ring on panels, menus, and in-page context menus (G6)
        if let Some(fh) = self.m.panel_focus {
            if let Some((fr, _)) = hits.iter().find(|(_, hh)| *hh == fh) {
                if self.m.panel_focus_snap {
                    crate::kbnav::snap_focus_ring(&mut self.m.fx, "kbp", *fr);
                    self.m.panel_focus_snap = false;
                }
                let ring_rad = match fh {
                    Hit::Menu(_) => 10.0 * s,
                    Hit::Thumb(_) | Hit::ThumbClose(_) => 8.0 * s,
                    _ => 12.0 * s,
                };
                if crate::kbnav::draw_focus_ring(cv, &t, &mut self.m.fx, "kbp", *fr, ring_rad, s) {
                    start_anim();
                }
            }
        }
        cv.offset(0.0, 0.0);
        if layer {
            cv.pop_layer();
        }
        let drawn = unsafe { cv.dc.EndDraw(None, None) };
        if drawn.is_err_and(|e| e.code() == windows::Win32::Foundation::D2DERR_RECREATE_TARGET) {
            self.device_lost = true;
        }
        p.hits = hits;
        p.sliders = sliders;
        // the window follows the panel: with Win11's shaped glass it has room for the whole shadow around the plate,
        // as far as the screen goes (over the bar too: there the pointer goes to the bar, see WM_NCHITTEST)
        p.glass_rect = panel_r;
        let want = if has_shadow && panel_r.w > 0.0 {
            let m = (crate::ui::FLOAT_SHADOW * s).floor();
            let (x0, y0) = ((panel_r.x - m).floor().max(0.0), (panel_r.y - m).floor().max(0.0));
            let (x1, y1) = ((panel_r.r() + m).ceil().min(w), (panel_r.b() + m).ceil().min(h));
            R::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0))
        } else {
            R::new(panel_r.x.floor(), panel_r.y.floor(), panel_r.w.ceil(), panel_r.h.ceil())
        };
        let (mx, my) = (b.mon.rect.left, b.mon.rect.top);
        let rise = 0;
        // the page's corner radius, as its glass is drawn
        let rad = match p.kind {
            PanelKind::Settings => 24.0,
            PanelKind::Quick | PanelKind::Calendar => 20.0,
            PanelKind::Preview(_) => 16.0,
            PanelKind::Tray | PanelKind::DockOverflow | PanelKind::Menu(_) | PanelKind::ThumbMenu(_) | PanelKind::WsMenu(_) | PanelKind::BarMenu(_) => 14.0,
            PanelKind::Tip(_) => 8.0,
        } * s;
        if want != p.rect {
            p.rect = want;
            unsafe {
                let _ = SetWindowPos(p.surf.hwnd, None, mx + want.x as i32, my + want.y as i32 + rise, want.w as i32, want.h as i32, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            if let Some(sw) = p.surf.swap.as_mut() {
                if sw.resize(&p.surf.cv, want.w as u32, want.h as u32).is_err() {
                    self.device_lost = true;
                    return;
                }
            }
            if p.surf.glass.is_none() {
                // DWM's acrylic: a rounded region (a backdrop visual has the page's own smooth shape)
                set_region(p.surf.hwnd, &[(0, 0, want.w as i32, want.h as i32)], (rad * 2.0) as i32);
            }
            p.thumbs_for = vec![];
            self.paint_panel();
            return;
        }
        if rise != p.rise {
            p.rise = rise;
            unsafe {
                let _ = SetWindowPos(p.surf.hwnd, None, mx + want.x as i32, my + want.y as i32 + rise, 0, 0, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE);
            }
        }
        // live window previews: DWM draws each window's thumbnail into its frame
        if p.thumbs_for != frames {
            for th in p.thumbs.drain(..) {
                unsafe {
                    let _ = windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail(th);
                }
            }
            for (fr, hw) in &frames {
                if let Some(th) = thumbnail(p.surf.hwnd, HWND(*hw as *mut _), R::new(fr.x - want.x, fr.y - want.y, fr.w, fr.h)) {
                    p.thumbs.push(th);
                }
            }
            p.thumbs_for = frames;
        }
        if let Some(sw) = &p.surf.swap {
            if !sw.present() {
                self.device_lost = true;
            }
        }
        // the blur behind the page, in the page's own rounded shape (after the present: both go together); it
        // grows with the page
        if let Some(g) = p.surf.glass.as_mut() {
            let (blur, transp) = (self.m.cfg.blur, self.m.cfg.clear());
            let shape = (blur && panel_r.w > 0.0).then(|| {
                let r = R::new(panel_r.x - want.x, panel_r.y - want.y, panel_r.w, panel_r.h);
                match fly {
                    Some((k, cx, cy)) => {
                        let (cx, cy) = (cx - want.x, cy - want.y);
                        (R::new(cx + (r.x - cx) * k, cy + (r.y - cy) * k, r.w * k, r.h * k), rad * k)
                    }
                    None => (r, rad),
                }
            });
            if g.set(shape, glass_op * crate::theme::blur_k(transp)) {
                g.commit();
            }
        }
        if ease < 1.0 {
            start_anim();
        }
        // a hover or switch began to move in this frame: the motion timer paints the rest
        if self.m.fx.running() || self.m.fxh.borrow().running() {
            start_anim();
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // ticks and data

    /// A new graphics device and new windows for everything (the old device was lost).
    fn rebuild_device(&mut self) {
        let Ok(d) = Dev::new() else {
            taskbar::log("graphics device lost; a new one could not be made yet");
            return;
        };
        taskbar::log("graphics device lost: drawing again on a new one");
        // everything of the dead device goes first, a page that is just closing too (it would report the loss again)
        self.device_lost = true;
        self.close_panel();
        self.overflow_tip.hide();
        for p in [self.panel.take(), self.closing.take()].into_iter().flatten() {
            destroy_panel(p);
        }
        self.destroy_bars();
        crate::gfx::forget_compositor();
        self.device_lost = false;
        // (the old one stays in memory, a few hundred bytes with its device let go: it may still be borrowed)
        let dev: &'static Dev = Box::leak(Box::new(d));
        self.dev = dev;
        if let Ok(c) = Canvas::new(dev) {
            self.meas = c;
        }
        self.build_bars();
        self.paint_all();
        menuhost::remake(dev, &self.m);
        // (a new menu is closed: no bar holds its island out for it)
        self.menu_on = None;
    }

    /// Explorer came after the bar (sign-in) or started again: what it could not give before is asked for again.
    fn shell_check(&mut self) {
        let n = taskbar::shell_came();
        if n == self.shell_seen && !self.apps_again {
            return;
        }
        self.shell_seen = n;
        self.apps_again = false;
        self.m.icons.retain(|_, v| v.is_some());
        load_apps(self.apps_slot.clone());
        menuhost::refresh();
    }

    fn tick(&mut self) {
        if self.device_lost {
            self.rebuild_device();
        }
        self.shell_check();
        // the settings file was held by another program at the start: taken up as soon as it opens
        if let Some(mut c) = Config::read_held() {
            c.blur = blur_now(c.clear());
            self.m.cfg = c;
            if self.m.ws.list.len() == 1 {
                self.m.ws = crate::workspaces::Workspaces::new(&self.m.cfg.workspaces);
            }
            self.request_rebuild();
        }
        menuhost::follow_look(&self.m);
        // a window of an admin app that hid or closed sends us nothing: look again every second (cheap)
        winlist::resync();
        if self.kind() == Some(PanelKind::Quick) && matches!(self.m.qpage, QPage::Wifi | QPage::Sound | QPage::A11y) && self.m.qbusy.is_none() {
            self.q_age += 1;
            let every = if self.m.qpage == QPage::Wifi { 8 } else { 3 };
            if self.q_age >= every {
                self.q_age = 0;
                let _ = self.q_tx.send(QJob::Load(self.m.qpage, false));
            }
        }
        let c = &self.m.cfg;
        METER_ACTIVE.store(c.meter || c.meter_cpu || c.meter_ram || c.meter_gpu, Ordering::SeqCst);
        METER_GPU.store(c.meter_gpu, Ordering::SeqCst);
        self.m.clock = datetime::now();
        // with seconds shown the next tick comes right after the next full second
        if c.more.clock_secs || self.secs_on {
            self.secs_on = c.more.clock_secs;
            let ms = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }.wMilliseconds as u32;
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                SetTimer(Some(main), T_TICK, if self.secs_on { 1015 - ms.min(999) } else { 1000 }, None);
            }
        }
        if let Ok(mut a) = self.acts.lock() {
            a.expire(std::time::Instant::now());
            self.m.activities = a.sorted().into_iter().cloned().collect();
        }
        if self.tray_on {
            tray::keep_on_top();
            self.m.tray = tray::icons();
            self.m.read_badges();
        }
        self.live_icon_age = self.live_icon_age.wrapping_add(1);
        if self.tray_on && self.live_icon_age % 32 == 0 {
            tray::overlays_alive();
        }
        if self.live_icon_age % 2 == 0 && !self.m.windows.is_empty() {
            let hs: Vec<isize> = self.m.windows.iter().map(|w| w.hwnd).collect();
            let _ = self.live_icon_tx.send(hs);
        }
        self.check_fullscreen();
        self.check_maximized();
        // Windows stopped or started showing transparency (energy saver, the Transparency effects switch)
        let blur_flip = self.blur_changed();
        for i in 0..self.bars.len() {
            self.paint_bar(i);
        }
        // the open media card's time moves on while something plays
        let plays = self.kind() == Some(PanelKind::Quick) && self.m.qpage == QPage::None && self.m.status.media_all.iter().any(|x| x.status == "playing");
        if blur_flip || plays {
            self.paint_panel();
        }
    }

    /// The bar is there now: the programs that were running before it tell their state again, the tray icons and what
    /// stands on their buttons.
    fn announce(&mut self) {
        let real = LAUNCH.get().is_some_and(|l| l.0.iter().any(|x| x == "--real-taskbar"));
        let _ = tray::announce(if real { Mode::Apply } else { Mode::DryRun });
        let open: Vec<isize> = self.m.windows.iter().map(|w| w.hwnd).collect();
        let n = tray::buttons_created(&open);
        taskbar::log(&format!("announced to {n} of {} windows", open.len()));
    }

    /// Pictures of windows that closed go once there are many (a day with hundreds of windows kept them all).
    fn forget_old_icons(&mut self) {
        if self.m.icons.len() < 600 {
            return;
        }
        let open: Vec<String> = self.m.windows.iter().map(|w| w.hwnd.to_string()).collect();
        // Live keys hold the picture's number, not HWNDs. Evicting active icons here caused
        // a periodic switch between the shell and window images.
        let live: std::collections::HashSet<_> = self.m.live_icons.values().copied().collect();
        let gone = |k: &str| {
            if let Some((_, h)) = k.split_once("|liveicon:") {
                return !h.parse::<isize>().is_ok_and(|id| live.contains(&id));
            }
            k.contains("|overlay:") || k.split_once("|hwnd:").is_some_and(|(_, h)| !open.iter().any(|x| x == h))
                || k.strip_prefix("overlay_rgba:").is_some_and(|h| !open.iter().any(|x| h.split(':').next() == Some(x)))
        };
        self.m.icons.retain(|k, _| !gone(k));
        for i in self.bars.iter_mut().flat_map(|b| b.isl.iter_mut()) {
            i.surf.icons.0.retain(|k, _| !gone(k));
        }
    }

    fn check_fullscreen(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        let full = fullscreen::fullscreen_monitor(fg);
        if let Some(mon) = full {
            self.full_wins.retain(|x| x.0 != mon);
            self.full_wins.push((mon, fg.0 as isize));
        }
        self.full_wins.retain(|&(mon, h)| {
            let h = HWND(h as *mut _);
            fullscreen::fullscreen_monitor(h) == Some(mon) && !unsafe { IsIconic(h).as_bool() }
        });
        let fg_mon = monitors::of_window(fg).map(|m| m.handle);
        for b in &mut self.bars {
            // a film on this screen stays without the bar while the user works on another one, until something
            // comes over it or takes the keys on its own screen
            let hide = full == Some(b.mon.handle) || self.full_wins.iter().any(|&(mon, h)| mon == b.mon.handle && fg_mon != Some(mon) && !covered(HWND(h as *mut _), mon));
            if hide != b.hidden_for_fullscreen {
                b.hidden_for_fullscreen = hide;
                for i in &b.isl {
                    unsafe {
                        let _ = ShowWindow(i.surf.hwnd, if hide { SW_HIDE } else { SW_SHOWNA });
                    }
                }
            }
        }
    }

    /// Is island `k` of bar `i` set to go away now: a maximized app on that monitor in "Full screen" (the whole
    /// full-width bar together; an island dragged to another edge stays)? The left island turned off goes away for
    /// good (no handle). With no maximized app, or in "Reserve space", the islands float as always.
    fn hiding(&self, i: usize, k: usize) -> bool {
        let c = &self.m.cfg;
        let Some(b) = self.bars.get(i) else { return false };
        (k == LEFT && c.left >= 2) || c.auto_hide || ((b.maxed || b.under[k]) && c.gives_way())
    }

    /// The pointer reached island `k` (its handle, or the island on its way out): it slides in.
    fn reveal(&mut self, i: usize, k: usize) {
        if !self.hiding(i, k) || (k == LEFT && self.m.cfg.left >= 2) {
            return;
        }
        let Some(b) = self.bars.get_mut(i) else { return };
        if b.fold[k].1 < 1.0 {
            b.fold[k] = (ease_val(&b.fold[k], FOLD_S).0, 1.0, std::time::Instant::now());
            b.moving = true;
            start_anim();
        }
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            SetTimer(Some(main), T_FOLD, 400, None);
        }
    }

    /// Every island out or away. One that hides goes away unless the pointer is in it (or in its handle), one
    /// of its pages is open, or an app is carried over the bar; one that does not hide comes out. T_FOLD runs
    /// while an island that hides is out.
    fn fold_check(&mut self) {
        self.stage_catch_up();
        let mut pt = POINT { x: i32::MIN / 2, y: i32::MIN / 2 };
        unsafe {
            if GetCursorPos(&mut pt).is_err() {
                pt = POINT { x: i32::MIN / 2, y: i32::MIN / 2 };
            }
        }
        let page = self.panel.as_ref().and_then(|p| page_island(p.kind).map(|k| (p.bar, k)));
        let carried = self.m.ddrag.is_some() || self.drag_pin.is_some() || self.drag_run.is_some();
        let now = std::time::Instant::now();
        let mut watch = false;
        let mut moved = false;
        for i in 0..self.bars.len() {
            for k in 0..3 {
                let hide = self.hiding(i, k);
                let gone = k == LEFT && self.m.cfg.left >= 2;
                let b = &self.bars[i];
                let s = b.mon.scale();
                let (px, py) = ((pt.x - b.origin.0) as f32, (pt.y - b.origin.1) as f32);
                let here = b.lay.isl(k).has(px, py) || (b.fold[k].1 >= 1.0 && b.lay.rest[k].inset(-(EDGE * s + 3.0), -(EDGE * s + 3.0)).has(px, py));
                // an app on this screen asks for attention: the apps come back for as long as it pulses
                let calls = k == APPS && self.m.cfg.more.call_shows && self.m.windows.iter().any(|w| (w.monitor == b.mon.handle || self.bars.len() == 1) && self.m.calls.get(&w.hwnd).is_some_and(|t| t.elapsed().as_secs_f32() < crate::ui::CALL_S));
                let focused = self.m.bar_focus.is_some_and(|(bi, hh)| bi == i && hit_island(&hh) == Some(k));
                let keep = !gone && (here || focused || calls || (k == STATUS && self.m.sign_say.is_some()) || page == Some((i, k)) || (k == APPS && (carried || self.menu_on == Some(i))));
                let want = if !hide || keep { 1.0 } else { 0.0 };
                let b = &mut self.bars[i];
                if want != b.fold[k].1 {
                    b.fold[k] = (ease_val(&b.fold[k], FOLD_S).0, want, now);
                    b.moving = true;
                    moved = true;
                }
                watch |= hide && !gone && want == 1.0;
            }
        }
        if moved {
            start_anim();
        }
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            if watch {
                SetTimer(Some(main), T_FOLD, 400, None);
            } else {
                let _ = KillTimer(Some(main), T_FOLD);
            }
        }
    }

    /// Which monitors have a maximized app now (a window of the bar's list, or the self-test's own window,
    /// that is maximized, shown, not minimized and on this virtual desktop). Its islands go away (option).
    /// The same pass finds the islands a window reaches under. While a window is being moved or sized nothing
    /// changes (the islands would come and go under it): it is decided when the move ends.
    fn check_maximized(&mut self) {
        if window_in_move() {
            return;
        }
        let frames: Vec<(isize, ScreenRect)> = self.m.windows.iter().map(|w| w.hwnd).chain((self.test_win != 0).then_some(self.test_win)).filter_map(shown_frame).collect();
        let mut probes: Vec<MaxProbe> = self.m.windows.iter().map(|w| probe_window(w.hwnd)).collect();
        if self.test_win != 0 {
            probes.push(probe_window(self.test_win));
        }
        let on = maxed_monitors(&probes);
        let mut changed = false;
        for b in &mut self.bars {
            let m = on.contains(&b.mon.handle);
            if m != b.maxed {
                b.maxed = m;
                changed = true;
            }
            // each island's resting place on the screen (the same while it is away)
            let mut under = [0, 1, 2].map(|k| {
                let r = b.lay.rest[k];
                let (x, y) = (b.origin.0 as f32 + r.x, b.origin.1 as f32 + r.y);
                let mut isl = (x as i32, y as i32, (x + r.w) as i32, (y + r.h) as i32);
                // the full-width bar reaches from side to side, also between its groups
                if self.m.cfg.full {
                    (isl.0, isl.2) = (b.mon.rect.left, b.mon.rect.right);
                }
                r.w > 0.0 && r.h > 0.0 && frames.iter().any(|f| f.0 == b.mon.handle && reaches(f.1, isl))
            });
            // the full-width bar is one bar: under any part of it, all of it goes
            if self.m.cfg.full {
                under = [under.contains(&true); 3];
            }
            if under != b.under {
                b.under = under;
                changed = true;
            }
        }
        if changed {
            self.fold_check();
            self.fill_sync();
            for i in 0..self.bars.len() {
                self.paint_bar(i);
            }
        }
    }

    /// The bar an island window belongs to, and the island's offset (strip coordinates).
    fn bar_of(&self, h: HWND) -> Option<(usize, f32, f32)> {
        self.bars.iter().enumerate().find_map(|(i, b)| b.isl.iter().find(|x| x.surf.hwnd == h).map(|x| (i, x.rect.x, x.rect.y)))
    }

    // -----------------------------------------------------------------------------------------------------------
    /// Release keyboard focus from the bar and restore WS_EX_NOACTIVATE.
    fn unfocus_bar(&mut self) {
        let had = self.m.bar_focus.take().is_some();
        if self.focus_hwnd != 0 {
            crate::kbnav::set_noactivate(HWND(self.focus_hwnd as *mut _), true);
            self.focus_hwnd = 0;
        }
        if had {
            self.fold_check();
            for i in 0..self.bars.len() {
                self.paint_bar(i);
            }
        }
    }

    /// The app that was in front before the bar took the keys gets them again.
    fn give_focus_back(&mut self) {
        let h = HWND(std::mem::take(&mut self.focus_back) as *mut _);
        unsafe {
            if !h.0.is_null() && IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() {
                let _ = SetForegroundWindow(h);
            }
        }
    }

    /// Focus a bar island (`Win+T` -> APPS, `Win+B` -> STATUS); pressing `Win+T` again cycles items.
    fn focus_bar(&mut self, bar: usize, island: usize) {
        let fg = unsafe { GetForegroundWindow() };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
        // a second Win+T, or one of our own pages in front: the app remembered before stays
        if pid != 0 && pid != std::process::id() {
            self.focus_back = fg.0 as isize;
        }
        self.close_panel();
        let Some(b) = self.bars.get(bar) else { return };
        let next_hit = if let Some((bi, cur)) = self.m.bar_focus {
            if bi == bar && hit_island(&cur) == Some(island) {
                crate::kbnav::step_bar(&b.lay, Some(cur), 1, Some(island))
            } else {
                crate::kbnav::first_bar_hit(&b.lay, island)
            }
        } else {
            self.m.bar_focus_snap = true;
            crate::kbnav::first_bar_hit(&b.lay, island)
        };
        let Some(hit) = next_hit else { return };
        self.m.bar_focus = Some((bar, hit));
        self.reveal(bar, island);
        self.fold_check();
        // Focus the first island window of this bar (temporarily drop WS_EX_NOACTIVATE)
        let target_h = self.bars.get(bar).and_then(|b| b.isl.first()).map(|x| x.surf.hwnd);
        if let Some(h) = target_h {
            if self.focus_hwnd != 0 && self.focus_hwnd != h.0 as isize {
                crate::kbnav::set_noactivate(HWND(self.focus_hwnd as *mut _), true);
            }
            crate::kbnav::set_noactivate(h, false);
            self.focus_hwnd = h.0 as isize;
            unsafe {
                force_foreground(h);
                let _ = SetFocus(Some(h));
            }
        }
        start_anim();
        self.paint_bar(bar);
    }

    /// Activate a bar item via keyboard (Enter / Space).
    fn activate_bar_hit(&mut self, i: usize, hit: Hit) {
        self.unfocus_bar();
        match hit {
            Hit::Start => self.toggle_menu(i, true),
            Hit::Search => self.search_menu(i, true),
            Hit::Dock(d) => self.activate_item(i, d, false),
            Hit::DockOverflow => self.open_panel(PanelKind::DockOverflow, i),
            Hit::Quick => self.open_panel(PanelKind::Quick, i),
            Hit::Tray => self.open_panel(PanelKind::Tray, i),
            Hit::TrayPinned(idx) => {
                if let Some(ic) = self.m.tray.get(idx).cloned() {
                    let (cx, cy) = self.tray_click_point(ic.owner, ic.uid, ic.guid);
                    let _ = tray::click(ic.owner, ic.uid, tray::Click::Left, cx, cy);
                }
            }
            Hit::Clock => self.open_calendar(i),
            Hit::Sign(k) => self.sign_click(k, i),
            Hit::Notifs => self.open_notifs(),
            Hit::ShowDesktop => self.show_desk.toggle(&self.m.windows),
            Hit::Lang => {
                let front = self.app_front();
                let list = settings::keyboard_layouts();
                if front != 0 && list.len() > 1 {
                    let cur = list.iter().position(|(h, _, _)| *h == self.m.kb_hkl).or_else(|| list.iter().position(|(_, l, _)| settings::lang_mark(*l) == self.m.status.kb_mark)).unwrap_or(0);
                    let (hkl, lang, _) = list[(cur + 1) % list.len()].clone();
                    let _ = settings::set_keyboard_layout(front, hkl, Mode::Apply);
                    self.set_mark(settings::lang_mark(lang), hkl);
                }
            }
            Hit::Meter => shell_open("taskmgr.exe"),
            Hit::Workspace(w) => self.switch_ws(w),
            Hit::WsAdd => {
                let idx = self.m.ws.add();
                self.m.cfg.workspaces = self.m.ws.names();
                self.m.cfg.save();
                self.switch_ws(idx);
            }
            Hit::Desk(d) => {
                std::thread::spawn(move || { let _ = rtbcore::vdesk::switch_to(d, Mode::Apply); });
            }
            Hit::DeskAdd => {
                std::thread::spawn(|| { let _ = rtbcore::vdesk::create(Mode::Apply); });
            }
            Hit::QSettings => self.settings_menu(i, None),
            _ => {}
        }
    }

    /// Open the right-click menu of dock item `d`: at once, its jump list comes from a worker a moment later.
    fn open_dock_menu(&mut self, d: usize, bar: usize) {
        let id = self.bars.get(bar).and_then(|b| b.dock.get(d)).and_then(|x| x.app_id.clone()).unwrap_or_default();
        let exe = self.m.apps.iter().find(|x| x.id == id).map(|x| x.path.clone()).unwrap_or_default();
        self.m.jump_sections.clear();
        self.jump_seq = self.jump_seq.wrapping_add(1);
        let _ = self.jump_tx.send((self.jump_seq, id, exe));
        self.m.dmenu = self.dock_menu_info(bar, d);
        self.open_panel(PanelKind::Menu(d), bar);
    }

    /// The first row of the open menu gets the keyboard's ring.
    fn focus_first_row(&mut self) {
        self.m.panel_focus_snap = true;
        self.m.panel_focus = self.panel.as_ref().and_then(|p| crate::kbnav::step_linear(&p.hits, None, 1));
        self.paint_panel();
    }

    /// Run a dock item's app as administrator (Windows asks first).
    fn run_dock_admin(&mut self, bar: usize, d: usize) {
        let id = self.bars.get(bar).and_then(|b| b.dock.get(d)).and_then(|x| x.app_id.clone());
        if let Some(tg) = id.and_then(|id| crate::model::admin_target(&id, &self.m.apps)) {
            shell_bg("runas", util::wide(&tg));
        }
    }

    /// A click on a small sign (signs.rs).
    fn sign_click(&mut self, k: u8, bar: usize) {
        match k {
            crate::signs::USB => {
                if self.panel.as_ref().is_some_and(|p| p.kind == PanelKind::BarMenu(BarMenu::Usb) && p.bar == bar) {
                    self.close_panel();
                } else {
                    self.open_panel(PanelKind::BarMenu(BarMenu::Usb), bar);
                }
            }
            crate::signs::PRINT => {
                self.close_panel();
                // the printer that waits for the user first
                let Some(p) = self.m.prints.iter().find(|p| p.stuck).or_else(|| self.m.prints.first()).cloned() else { return };
                if std::env::var_os("RTB_SELFTEST").is_none() {
                    std::thread::spawn(move || {
                        use std::os::windows::process::CommandExt;
                        let _ = std::process::Command::new("rundll32.exe").raw_arg(format!("printui.dll,PrintUIEntry /o /n\"{}\"", p.name.replace('"', ""))).spawn();
                    });
                }
            }
            _ => {
                self.close_panel();
                shell_open("ms-settings:windowsupdate");
            }
        }
    }

    /// Windows' own notification centre; what it holds now counts as read.
    fn open_notifs(&mut self) {
        self.close_panel();
        rtbcore::notifs::mark_seen();
        self.m.status.unread = self.m.status.unread.map(|_| 0);
        shell_open("ms-actioncenter:");
        self.paint_all();
    }

    /// Read the number of unread notifications on a worker.
    fn count_notifs(&self) {
        std::thread::spawn(|| {
            let _c = util::Com::init();
            let n = rtbcore::notifs::unread();
            tell_signs(|x| x.unread = Some(n));
        });
    }

    /// Open the context menu for a focused bar item (Menu key / Shift+F10).
    fn context_bar_hit(&mut self, i: usize, hit: Hit) {
        self.unfocus_bar();
        match hit {
            Hit::Dock(d) => {
                self.open_dock_menu(d, i);
                self.focus_first_row();
                return;
            }
            Hit::Sign(k) => {
                self.sign_click(k, i);
                self.focus_first_row();
                return;
            }
            Hit::Start => {
                self.open_panel(PanelKind::BarMenu(BarMenu::Start), i);
                self.m.panel_focus = Some(Hit::Menu(0));
            }
            Hit::Clock => {
                self.open_panel(PanelKind::BarMenu(BarMenu::Clock), i);
                self.m.panel_focus = Some(Hit::Menu(0));
            }
            Hit::Quick => {
                self.open_panel(PanelKind::BarMenu(BarMenu::Status), i);
                self.m.panel_focus = Some(Hit::Menu(0));
            }
            Hit::Lang => {
                self.m.layouts = settings::keyboard_layouts();
                self.open_panel(PanelKind::BarMenu(BarMenu::Lang), i);
                self.m.panel_focus = Some(Hit::Menu(0));
            }
            Hit::Workspace(w) | Hit::Desk(w) => {
                self.open_panel(PanelKind::WsMenu(w), i);
                self.m.panel_focus = Some(Hit::Menu(0));
            }
            _ => {
                self.open_panel(PanelKind::BarMenu(BarMenu::Bar), i);
                self.m.panel_focus = Some(Hit::Menu(0));
            }
        }
        self.paint_panel();
    }

    /// Handle Win + [Shift | Ctrl | Alt | Ctrl+Shift] + 1..9, 0 for dock slot `idx` (0..=9).
    fn dock_win_shortcut(&mut self, bar: usize, idx: usize, mods: usize) {
        let Some(d) = self.bars.get(bar).and_then(|b| b.dock.get(idx)).cloned() else { return };
        use rtbcore::winkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT};
        if mods == (MOD_CTRL | MOD_SHIFT) {
            self.close_panel();
            self.run_dock_admin(bar, idx);
        } else if mods == MOD_SHIFT {
            self.close_panel();
            if let Some(id) = d.app_id {
                launch_bg(&id);
            }
        } else if mods == MOD_ALT {
            self.open_dock_menu(idx, bar);
            self.focus_first_row();
        } else if mods == MOD_CTRL {
            // Cycle windows of this app without minimizing a single window
            self.close_panel();
            if d.windows.is_empty() {
                if let Some(id) = d.app_id {
                    launch_bg(&id);
                }
                return;
            }
            let fg = winlist::front_of(unsafe { GetForegroundWindow().0 as isize }, &self.m.windows);
            let pos = d.windows.iter().position(|w| *w == fg).map(|p| (p + 1) % d.windows.len()).unwrap_or_else(|| newest_used(&d.windows, &self.m.windows));
            let h = HWND(d.windows[pos] as *mut _);
            unsafe {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindowAsync(h, SW_RESTORE);
                }
                if !IsHungAppWindow(h).as_bool() {
                    SwitchToThisWindow(h, true);
                }
            }
        } else {
            self.close_panel();
            self.activate_item(bar, idx, false);
        }
    }

    /// Keyboard navigation for all bar and app menus and all panels (G6).
    fn handle_panel_kb(&mut self, k: VIRTUAL_KEY, shift: bool) -> bool {
        let Some(kind) = self.kind() else { return false };
        let hits = self.panel.as_ref().map(|p| p.hits.clone()).unwrap_or_default();
        let is_menu = matches!(kind, PanelKind::Menu(_) | PanelKind::ThumbMenu(_) | PanelKind::WsMenu(_) | PanelKind::BarMenu(_));
        match k {
            VK_ESCAPE => {
                if kind == PanelKind::Quick && self.m.qpage != QPage::None {
                    self.panel_click(Hit::QBack, 0.0);
                    self.m.panel_focus = None;
                } else {
                    self.close_panel();
                }
                true
            }
            VK_TAB => {
                if self.m.panel_focus.is_none() {
                    self.m.panel_focus_snap = true;
                }
                self.m.panel_focus = crate::kbnav::step_linear(&hits, self.m.panel_focus, if shift { -1 } else { 1 });
                if let Some(p) = self.panel.as_mut() {
                    p.hover = self.m.panel_focus;
                }
                self.m.hover = self.m.panel_focus;
                self.paint_panel();
                true
            }
            VK_HOME | VK_END => {
                let ord = crate::kbnav::ordered_panel_hits(&hits);
                if self.m.panel_focus.is_none() {
                    self.m.panel_focus_snap = true;
                }
                self.m.panel_focus = if k == VK_HOME { ord.first() } else { ord.last() }.map(|(_, h)| *h);
                if let Some(p) = self.panel.as_mut() {
                    p.hover = self.m.panel_focus;
                }
                self.m.hover = self.m.panel_focus;
                self.paint_panel();
                true
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                // Left/Right on a focused slider adjusts it by 5%
                if matches!(k, VK_LEFT | VK_RIGHT) {
                    if let Some(Hit::QSlider(idx)) = self.m.panel_focus {
                        // the main page's volume is the only slider where nothing has a brightness
                        let at = if kind == PanelKind::Quick && self.m.qpage == QPage::None && self.m.status.brightness.is_none() { 0 } else { idx };
                        if let Some(sr) = self.panel.as_ref().and_then(|p| p.sliders.get(at).copied()).filter(|r| r.w > 1.0) {
                            let cur = match (kind, idx) {
                                (PanelKind::Quick, 0) if self.m.qpage == QPage::Sound => self.m.status.volume as f32 / 100.0,
                                (PanelKind::Quick, k) if self.m.qpage == QPage::Sound => self.m.qdata.sessions.get(k - 1).map(|x| x.volume).unwrap_or(50) as f32 / 100.0,
                                (PanelKind::Quick, 0) => self.m.status.brightness.unwrap_or(50) as f32 / 100.0,
                                (PanelKind::Quick, 1) => self.m.status.volume as f32 / 100.0,
                                _ => 0.5,
                            };
                            let next = (cur + if k == VK_RIGHT { 0.05 } else { -0.05 }).clamp(0.0, 1.0);
                            self.panel_click(Hit::QSlider(idx), sr.x + sr.w * next);
                            return true;
                        }
                    }
                }
                let dir = match k {
                    VK_LEFT => crate::kbnav::Dir::Left,
                    VK_RIGHT => crate::kbnav::Dir::Right,
                    VK_UP => crate::kbnav::Dir::Up,
                    _ => crate::kbnav::Dir::Down,
                };
                if self.m.panel_focus.is_none() {
                    self.m.panel_focus_snap = true;
                }
                self.m.panel_focus = if is_menu {
                    crate::kbnav::step_linear(&hits, self.m.panel_focus, if k == VK_UP || k == VK_LEFT { -1 } else { 1 })
                } else {
                    crate::kbnav::step_spatial(&hits, self.m.panel_focus, dir)
                };
                if let Some(p) = self.panel.as_mut() {
                    p.hover = self.m.panel_focus;
                }
                self.m.hover = self.m.panel_focus;
                self.paint_panel();
                true
            }
            VK_RETURN | VK_SPACE => {
                let target = self.m.panel_focus.or_else(|| crate::kbnav::step_linear(&hits, None, 1));
                if let Some(hit) = target {
                    let cx = hits.iter().find(|(_, hh)| *hh == hit).map(|(r, _)| r.cx()).unwrap_or(0.0);
                    self.panel_click(hit, cx);
                }
                true
            }
            VK_APPS | VK_F10 if k == VK_APPS || shift => {
                let Some(hit) = self.m.panel_focus else { return true };
                let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
                let rect = hits.iter().find(|(_, hh)| *hh == hit).map(|(r, _)| *r).unwrap_or_default();
                match (kind, hit) {
                    (PanelKind::DockOverflow, Hit::Dock(d)) => {
                        self.open_dock_menu(d, bar);
                        self.focus_first_row();
                    }
                    (PanelKind::Tray, Hit::Dock(idx)) => {
                        if let Some(ic) = self.m.tray.get(idx).cloned() {
                            let (ox, oy) = self.panel.as_ref().map(|p| p.origin).unwrap_or((0, 0));
                            self.close_panel();
                            let _ = tray::click(ic.owner, ic.uid, tray::Click::Right, ox + rect.cx() as i32, oy + rect.cy() as i32);
                        }
                    }
                    (PanelKind::Preview(i), Hit::Thumb(idx)) => {
                        if let Some(hw) = self.bars.get(bar).and_then(|b| b.dock.get(i)).and_then(|d| d.windows.get(idx).copied()) {
                            let (bx, by) = self.bars.get(bar).map(|b| b.origin).unwrap_or((0, 0));
                            let (px, py) = self.panel.as_ref().map(|p| p.origin).unwrap_or((0, 0));
                            self.menu_at = R::new(rect.cx() + (px - bx) as f32, rect.cy() + (py - by) as f32, 1.0, 1.0);
                            self.open_panel(PanelKind::ThumbMenu(hw), bar);
                            self.m.panel_focus = Some(Hit::Menu(0));
                            self.paint_panel();
                        }
                    }
                    _ => {
                        
                    }
                }
                true
            }
            _ => false,
        }
    }

    // actions (real: they run only from the user's own clicks and keys)

    /// A tile clicked. `page_was_open`: a page was in front, so the app is brought forward, never minimized.
    fn activate_item(&mut self, bar: usize, i: usize, page_was_open: bool) {
        let Some(d) = self.bars.get(bar).and_then(|b| b.dock.get(i)).cloned() else { return };
        if d.windows.is_empty() {
            if let Some(id) = &d.app_id {
                launch_bg(id);
            }
            return;
        }
        let fg = winlist::front_of(unsafe { GetForegroundWindow().0 as isize }, &self.m.windows);
        unsafe {
            if d.windows.len() == 1 && d.windows[0] == fg && !page_was_open {
                let _ = ShowWindowAsync(HWND(fg as *mut _), SW_MINIMIZE);
                return;
            }
            let pos = d.windows.iter().position(|w| *w == fg).map(|p| if page_was_open { p } else { (p + 1) % d.windows.len() }).unwrap_or_else(|| newest_used(&d.windows, &self.m.windows));
            let h = HWND(d.windows[pos] as *mut _);
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            SwitchToThisWindow(h, true);
        }
    }

    fn kind(&self) -> Option<PanelKind> {
        self.panel.as_ref().map(|p| p.kind)
    }

    /// The page's text box that has the keys now.
    fn focused_field(&mut self) -> Option<&mut Field> {
        self.m.edit.as_mut().map(|e| &mut e.1)
    }

    /// The text box under a press, if it can take the keys: Some(None) = the folder name or the search text,
    /// Some(Some(f)) = a page's box.
    fn field_hit(&self, hit: Option<Hit>) -> Option<Option<EditField>> {
        match hit? {
            Hit::QAiField => Some(Some(EditField::AiPrompt)),
            Hit::QField(0) => Some(Some(EditField::WifiPass)),
            Hit::QField(1) => Some(Some(EditField::WifiSsid)),
            Hit::QField(2) => Some(Some(EditField::BtPin)),
            _ => None,
        }
    }

    /// Leave the page box being typed in: the AI prompt stays as typed, the others are kept as with Enter.
    fn leave_edit(&mut self) {
        match self.m.edit.as_ref().map(|e| e.0) {
            Some(EditField::AiPrompt) => {
                if let Some((_, f)) = self.m.edit.take() {
                    self.m.ai_prompt = f.text;
                }
            }
            Some(_) => self.commit_edit(),
            None => {}
        }
    }

    /// Page box `which` takes the keys, holding what it stores, the caret at its end.
    fn focus_edit(&mut self, which: EditField) {
        if self.m.edit.as_ref().map(|e| e.0) == Some(which) {
            return;
        }
        self.leave_edit();
        let start = match which {
            EditField::AiPrompt => self.m.ai_prompt.clone(),
            EditField::WifiPass => self.m.qpass.clone(),
            EditField::WifiSsid => self.m.qssid.clone(),
            EditField::BtPin => self.m.qbt_pin.clone(),
        };
        self.m.edit = Some((which, Field::new(&start)));
        self.m.caret = true;
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            SetTimer(Some(main), T_CARET, 530, None);
        }
    }

    /// The calendar page on today; time.ir's occasions are read from the cache, and fetched again on a worker when
    /// the month was never fetched or the copy is a day old.
    fn open_calendar(&mut self, bar: usize) {
        let (jy, jm, jd) = crate::calpage::today_jalali();
        self.m.cal_month = (jy, jm);
        self.m.cal_sel = (jy, jm, jd);
        self.open_panel(PanelKind::Calendar, bar);
        self.count_notifs();
        self.load_cal_month(true);
    }

    /// The shown month's cached occasions (and the months around it), read on a worker (CAL_MONTHS, WM_CALDATA 2).
    /// `fetch`: a year never read, or read over a day ago, is read again from the web after that (WM_CALDATA 0 / 1).
    fn load_cal_month(&mut self, fetch: bool) {
        let (jy, jm) = self.m.cal_month;
        let fetch = fetch && !self.cal_fail.is_some_and(|t| t.elapsed().as_secs() < 600);
        std::thread::spawn(move || {
            let post = |w: usize| {
                let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                unsafe {
                    let _ = PostMessageW(Some(h), WM_CALDATA, WPARAM(w), LPARAM(0));
                }
            };
            let read: Vec<_> = (-1..=1).map(|d| crate::calpage::add_months(jy, jm, d)).map(|k| (k, rtbcore::timeir::month(k.0, k.1))).collect();
            if let Ok(mut g) = CAL_MONTHS.lock() {
                g.extend(read);
            }
            post(2);
            if fetch && rtbcore::timeir::stale(jy, jm) {
                post(rtbcore::timeir::refresh_year(jy).is_ok() as usize);
            }
        });
    }

    fn panel_click(&mut self, hit: Hit, x: f32) {
        let kind = self.panel.as_ref().map(|p| p.kind);
        let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
        match hit {
            Hit::CalPrev | Hit::CalNext => {
                let (jy, jm) = self.m.cal_month;
                self.m.cal_month = crate::calpage::add_months(jy, jm, if hit == Hit::CalNext { 1 } else { -1 });
                self.load_cal_month(true);
                self.paint_panel();
                return;
            }
            Hit::CalDay(d) => {
                let (jy, jm) = self.m.cal_month;
                self.m.cal_sel = (jy, jm, d as i64);
                self.paint_panel();
                return;
            }
            Hit::CalToday => {
                let (jy, jm, jd) = crate::calpage::today_jalali();
                self.m.cal_month = (jy, jm);
                self.m.cal_sel = (jy, jm, jd);
                self.load_cal_month(true);
                self.paint_panel();
                return;
            }
            Hit::CalDnd => {
                let want = self.m.status.dnd != Some(true);
                self.m.status.dnd = Some(want);
                let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                on_worker(self.status_slot.clone(), move || {
                    if rtbcore::dnd_focus::set(want, mode).is_err() {
                        let _ = settings::open_uri("ms-settings:quietmomentshome", mode);
                    }
                });
                for bi in 0..self.bars.len() {
                    self.paint_bar(bi);
                }
                self.paint_panel();
                return;
            }
            Hit::CalLink(0) => {
                self.open_notifs();
                return;
            }
            Hit::CalLink(_) => {
                self.close_panel();
                shell_open("ms-settings:dateandtime");
                return;
            }
            Hit::QTile(i) => {
                let tiles = quick_tiles(&self.m);
                // a greyed tile (no proxy server, no radio) does nothing: it never flips and fails silently
                if let Some(tl) = tiles.get(i).filter(|t| t.enabled || t.on) {
                    let st = self.m.status.clone();
                    let name = tl.name;
                    // the tile shows its new state at once; the change itself runs on a worker
                    match name {
                        "Wi-Fi" => self.m.status.wifi_radio = Some(st.wifi_radio != Some(true)),
                        "Bluetooth" => self.m.status.bt_radio = Some(st.bt_radio != Some(true)),
                        "Dark mode" => {
                            // the bar follows Windows from now on, so this switch changes the bar too (Sajjad
                            // 2026-11-28: it changed nothing on the bar, which was set to Dark in its own settings)
                            self.m.status.dark = !st.dark;
                            if self.m.cfg.theme != ThemeMode::Auto {
                                self.m.cfg.theme = ThemeMode::Auto;
                                self.m.cfg.save();
                            }
                            self.paint_all();
                        }
                        "Proxy" => self.m.status.proxy_on = !st.proxy_on,
                        "Airplane mode" => self.m.status.quick.airplane = st.quick.airplane.map(|a| !a),
                        "Mobile hotspot" => self.m.status.quick.hotspot = st.quick.hotspot.map(|a| !a),
                        "Accessibility" => {
                            self.open_qpage(QPage::A11y);
                            return;
                        }
                        "Project" => {
                            self.open_qpage(QPage::Project);
                            return;
                        }
                        // a VPN app (Windscribe, OpenVPN, WARP, NordVPN ...) connects or disconnects in the
                        // background through its own command line; its window stays closed (Sajjad 2026-11-28/29).
                        // One switch at a time. An app with no switch of its own opens instead
                        vname if st.vpns.iter().any(|v| v.name == vname && v.id != "v2rayn") => {
                            let Some(v) = st.vpns.iter().find(|v| v.name == vname).cloned() else { return };
                            // a test copy never changes the PC
                            let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                            if !v.can_switch {
                                std::thread::spawn(move || {
                                    let _c = util::Com::init();
                                    let _ = settings::set_vpn(v.id, true, mode);
                                });
                                self.close_panel();
                                return;
                            }
                            {
                                let Ok(mut b) = crate::model::VPN_BUSY.lock() else { return };
                                if b.is_some() {
                                    return;
                                }
                                *b = Some((v.name, !v.connected, std::time::Instant::now()));
                            }
                            if let Ok(mut f) = crate::model::VPN_FAILED.lock() {
                                *f = None;
                            }
                            let on = !v.connected;
                            on_worker(self.status_slot.clone(), move || {
                                // the busy mark ends however the switch ends (an error, a panic)
                                struct Done;
                                impl Drop for Done {
                                    fn drop(&mut self) {
                                        if let Ok(mut b) = crate::model::VPN_BUSY.lock() {
                                            *b = None;
                                        }
                                    }
                                }
                                let _done = Done;
                                if let Err(e) = settings::set_vpn(v.id, on, mode) {
                                    taskbar::log(&format!("quick tile {}: {e}", v.name));
                                    if let Ok(mut f) = crate::model::VPN_FAILED.lock() {
                                        *f = Some((v.name, on));
                                    }
                                }
                            });
                            start_anim();
                            self.paint_panel();
                            return;
                        }
                        "Cast" => {
                            shell_open("ms-settings-connectabledevices:devicediscovery");
                            self.close_panel();
                            return;
                        }
                        "VPN" => {
                            // Native Windows VPN tile: toggle connected profile (or first profile); chevron opens full list
                            let target_prof = st.ras_vpns.iter().find(|p| p.connected).or_else(|| st.ras_vpns.first()).cloned();
                            if let Some(p) = target_prof {
                                let want = !p.connected;
                                let pname = p.name.clone();
                                let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                                on_worker(self.status_slot.clone(), move || {
                                    if let Err(e) = rtbcore::rasvpn::set_profile(&pname, want, mode) {
                                        taskbar::log(&format!("windows vpn {pname}: {e}"));
                                    }
                                });
                            }
                            return;
                        }
                        _ => {}
                    }
                    // a test copy never changes the PC
                    let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                    on_worker(self.status_slot.clone(), move || {
                        let r = match name {
                            "Wi-Fi" => settings::set_radio("wifi", st.wifi_radio != Some(true), mode),
                            "Bluetooth" => settings::set_radio("bluetooth", st.bt_radio != Some(true), mode),
                            "Dark mode" => settings::set_dark_mode(!st.dark, mode),
                            "Proxy" => settings::set_vpn("v2rayn", !st.proxy_on, mode),
                            "Airplane mode" => rtbcore::quick::set_airplane(st.quick.airplane != Some(true), mode),
                            "Mobile hotspot" => rtbcore::quick::set_hotspot(st.quick.hotspot != Some(true), mode),
                            "Night light" => rtbcore::quick::set_night_light(st.quick.night_light != Some(true), mode)
                                .or_else(|_| settings::open_uri("ms-settings:nightlight", mode)),
                            "Do not disturb" => rtbcore::dnd_focus::set(st.dnd != Some(true), mode)
                                .or_else(|_| settings::open_uri("ms-settings:quietmomentshome", mode)),
                            "Energy saver" => rtbcore::quick::set_energy_saver(st.quick.energy_saver != Some(true), mode)
                                .or_else(|_| settings::open_uri("ms-settings:batterysaver", mode)),
                            _ => Ok(serde_json::Value::Null),
                        };
                        if let Err(e) = r {
                            taskbar::log(&format!("quick tile {name}: {e}"));
                        }
                    });
                }
            }
            Hit::QMute => {
                let want = !self.m.status.muted;
                self.m.status.muted = want;
                let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                on_worker(self.status_slot.clone(), move || {
                    let _ = audio::set_mute(want, mode);
                });
                for bi in 0..self.bars.len() {
                    self.paint_bar(bi);
                }
                self.paint_panel();
                return;
            }
            Hit::QMicMute => {
                let want = !self.m.status.mic_muted.unwrap_or(false);
                self.m.status.mic_muted = Some(want);
                let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                on_worker(self.status_slot.clone(), move || {
                    let _ = audio::set_mic_mute(want, mode);
                });
                self.paint_panel();
                return;
            }
            Hit::QPowerMode(pm) => {
                self.m.status.quick.power_mode = Some(pm);
                let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                on_worker(self.status_slot.clone(), move || {
                    let _ = rtbcore::quick::set_power_mode(pm, mode);
                });
                start_anim();
                self.paint_panel();
                return;
            }
            Hit::QSlider(i) => {
                if let Some(p) = self.panel.as_mut() {
                    p.drag = Some(i);
                }
                self.slider_to(i, x);
            }
            Hit::QMedia(i) => {
                let cmd = ["previous", "play_pause", "next"][i];
                let app = crate::qextra::active_media(&self.m).map(|t| t.app);
                let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                on_worker(self.status_slot.clone(), move || {
                    let _ = media::command_for(app.as_deref(), cmd, mode);
                });
            }
            Hit::QMediaSwitch(dir) => {
                let n = crate::qextra::media_session_count(&self.m);
                if n > 1 {
                    self.m.media_idx = if dir < 0 { (self.m.media_idx + n - 1) % n } else { (self.m.media_idx + 1) % n };
                    if let Some(tr) = crate::qextra::active_media(&self.m) {
                        let app = tr.app.clone();
                        on_worker(self.status_slot.clone(), move || {
                            let _ = media::art_for(Some(&app));
                        });
                    }
                    self.paint_panel();
                }
                return;
            }
            Hit::QMediaSeek => {
                let sr = self.m.media_seek_r;
                if sr.w > 1.0 {
                    if let Some(tr) = crate::qextra::active_media(&self.m) {
                        let frac = ((x - sr.x) / sr.w).clamp(0.0, 1.0) as f64;
                        let pos = frac * tr.duration_s;
                        let app = tr.app.clone();
                        let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                        on_worker(self.status_slot.clone(), move || {
                            let _ = media::seek(Some(&app), pos, mode);
                        });
                    }
                }
                return;
            }
            Hit::QBgMode(k) => {
                let want_slide = k == 1;
                self.m.bg_view = Some(want_slide);
                let bg = self.m.status.background.clone();
                if want_slide {
                    if !bg.slideshow {
                        if let Some(f) = self.m.cfg.recent_slideshow_folders(&bg.folder).into_iter().next() {
                            self.m.status.background.slideshow = true;
                            self.m.status.background.folder = f.clone();
                            if self.m.cfg.remember_slideshow_folder(&f) {
                                self.m.cfg.save();
                            }
                            on_worker(self.status_slot.clone(), move || {
                                let _ = settings::set_slideshow(&f, Mode::Apply);
                            });
                        }
                    }
                } else if bg.slideshow {
                    self.m.status.background.slideshow = false;
                    let pic = if bg.current.is_empty() { bg.history.first().cloned().unwrap_or_default() } else { bg.current.clone() };
                    if !pic.is_empty() {
                        on_worker(self.status_slot.clone(), move || {
                            let _ = settings::set_wallpaper(&pic, Mode::Apply);
                        });
                    }
                }
                start_anim();
                self.paint_panel();
                return;
            }
            Hit::QBgFolder(i) => {
                let folders = self.m.bg_display_folders();
                if let Some(f) = folders.get(i).cloned() {
                    if self.m.bg_folders.is_empty() {
                        self.m.bg_folders = folders;
                    }
                    self.m.bg_view = Some(true);
                    self.m.status.background.slideshow = true;
                    self.m.status.background.folder = f.clone();
                    if self.m.cfg.remember_slideshow_folder(&f) {
                        self.m.cfg.save();
                    }
                    on_worker(self.status_slot.clone(), move || {
                        let _ = settings::set_slideshow(&f, Mode::Apply);
                    });
                    start_anim();
                    self.paint_panel();
                }
                return;
            }
            Hit::QBgInterval(ms) => {
                self.m.status.background.slideshow_tick_ms = ms;
                on_worker(self.status_slot.clone(), move || {
                    let _ = settings::set_slideshow_interval(ms, Mode::Apply);
                });
                start_anim();
                self.paint_panel();
                return;
            }
            Hit::QBgThumb(i) => {
                let pics = self.m.cfg.recent_wallpapers(&self.m.status.background);
                if let Some(p) = pics.get(i).cloned() {
                    self.m.bg_view = Some(false);
                    self.m.status.background.slideshow = false;
                    self.m.status.background.current = p.clone();
                    if self.m.cfg.remember_wallpaper(&p) {
                        self.m.cfg.save();
                    }
                    on_worker(self.status_slot.clone(), move || {
                        let _ = settings::set_wallpaper(&p, Mode::Apply);
                    });
                }
            }
            Hit::QBgNext => {
                on_worker(self.status_slot.clone(), || {
                    let _ = settings::next_wallpaper(Mode::Apply);
                    // the new picture shows a moment later
                    std::thread::sleep(std::time::Duration::from_millis(600));
                });
            }
            Hit::QBgPick => {
                // Windows' own picker takes the focus (the panel closes); the choice applies when it is made
                let folder = self.m.bg_showing_slideshow();
                self.close_panel();
                on_worker(self.status_slot.clone(), move || {
                    if let Some(p) = settings::pick_path(folder) {
                        let _ = if folder { settings::set_slideshow(&p, Mode::Apply) } else { settings::set_wallpaper(&p, Mode::Apply) };
                    }
                });
                return;
            }
            Hit::QAiField => self.focus_edit(EditField::AiPrompt),
            Hit::QAiOpen => {
                // the AI page: its prompt box has the keys at once
                if matches!(self.m.ai, AiState::Failed(_)) {
                    self.m.ai = AiState::Idle;
                }
                self.open_qpage(QPage::AiWall);
                self.focus_edit(EditField::AiPrompt);
                self.paint_panel();
                return;
            }
            Hit::QAiCreate | Hit::QAiAgain => self.ai_create(),
            Hit::QAiSet => {
                if let AiState::Done(p) = self.m.ai.clone() {
                    self.m.ai = AiState::Idle;
                    on_worker(self.status_slot.clone(), move || {
                        let _ = settings::set_wallpaper(&p, Mode::Apply);
                    });
                }
            }
            Hit::QAiError => {
                // the fix is in Settings > AI (switch, key)
                if !(self.m.ai_on && (self.m.ai_key || !self.m.ai_gemini)) {
                    self.settings_menu(bar, Some(crate::startmenu::AI_PART));
                    return;
                }
            }
            Hit::QMore(i) => {
                if let Some(p) = quick_tiles(&self.m).get(i).and_then(|t| t.page) {
                    self.open_qpage(p);
                }
                return;
            }
            Hit::QDot(k) => {
                self.m.qtpage = k;
                start_anim();
                self.paint_panel();
                return;
            }
            Hit::QSoundMore => {
                self.open_qpage(QPage::Sound);
                return;
            }
            Hit::QBgOpen => {
                self.m.bg_view = None;
                let cur_folder = self.m.status.background.folder.clone();
                let mut dirty = false;
                if !cur_folder.is_empty() && std::path::Path::new(&cur_folder).is_dir() && self.m.cfg.remember_slideshow_folder(&cur_folder) {
                    dirty = true;
                }
                for p in self.m.status.background.history.clone().into_iter().rev() {
                    if self.m.cfg.remember_wallpaper(&p) {
                        dirty = true;
                    }
                }
                if !self.m.status.background.slideshow && self.m.cfg.remember_wallpaper(&self.m.status.background.current.clone()) {
                    dirty = true;
                }
                if dirty {
                    self.m.cfg.save();
                }
                self.m.bg_folders = self.m.cfg.recent_slideshow_folders(&cur_folder);
                self.load_thumbs();
                self.open_qpage(QPage::Background);
                return;
            }
            Hit::QBgFitTo(p) => {
                let p = p as u32;
                self.m.status.background.position = p;
                on_worker(self.status_slot.clone(), move || {
                    let _ = settings::set_wallpaper_position(p, Mode::Apply);
                });
            }
            Hit::QBack => {
                // the AI page goes back to the Background page it came from
                if self.m.qpage == QPage::AiWall {
                    self.open_qpage(QPage::Background);
                    return;
                }
                // the page slides out as it was (its data stays until the next page opens)
                self.m.qpage_prev = self.m.qpage;
                self.m.qpage = QPage::None;
                self.m.qopen = None;
                if matches!(self.m.edit, Some((EditField::WifiPass | EditField::WifiSsid | EditField::BtPin, _))) {
                    self.m.edit = None;
                }
                self.m.qpage_t0 = Some(std::time::Instant::now());
                start_anim();
            }
            Hit::QPageToggle => {
                let (kind, now) = match self.m.qpage {
                    QPage::Wifi => ("wifi", self.m.status.wifi_radio == Some(true)),
                    QPage::Bt => ("bluetooth", self.m.status.bt_radio == Some(true)),
                    _ => return,
                };
                if kind == "wifi" {
                    self.m.status.wifi_radio = Some(!now);
                } else {
                    self.m.status.bt_radio = Some(!now);
                }
                self.q_act("", move || settings::set_radio(kind, !now, Mode::Apply).map(|_| String::new()));
                return;
            }
            Hit::QCheck => self.m.qauto = !self.m.qauto,
            Hit::QField(k) => self.focus_edit(match k {
                0 => EditField::WifiPass,
                1 => EditField::WifiSsid,
                _ => EditField::BtPin,
            }),
            Hit::QLink => {
                shell_open(crate::qpages::page_link(self.m.qpage).1);
                self.close_panel();
                return;
            }
            Hit::QLocation => {
                shell_open("ms-settings:privacy-location");
                self.close_panel();
                return;
            }
            Hit::QMixMute(k) => {
                if let Some(ss) = self.m.qdata.sessions.get_mut(k) {
                    ss.muted = !ss.muted;
                    mix(ss.pid, ss.volume, ss.muted);
                }
            }
            Hit::QRow(i) => {
                self.m.qmsg = None;
                match self.m.qpage {
                    QPage::Wifi => {
                        let rows = crate::qpages::wifi_rows(&self.m);
                        let key = rows.get(i).map(|n| n.ssid.clone()).unwrap_or_else(|| crate::qpages::HIDDEN.to_string());
                        if self.m.qopen.as_deref() == Some(key.as_str()) {
                            self.m.qopen = None;
                        } else {
                            self.m.qopen = Some(key);
                            self.m.qpass.clear();
                            self.m.edit = None;
                        }
                    }
                    QPage::Bt => {
                        let rows = crate::qpages::bt_rows(&self.m);
                        match rows.get(i) {
                            Some(d) => self.m.qopen = if self.m.qopen.as_deref() == Some(d.id.as_str()) { None } else { Some(d.id.clone()) },
                            None => {
                                // Add device: look for nearby devices
                                self.m.qdata.bt_scanning = true;
                                let _ = self.q_tx.send(QJob::Load(QPage::Bt, true));
                            }
                        }
                    }
                    QPage::Sound => {
                        let (list, input) = if i >= 1000 { (self.m.qdata.inputs.clone(), true) } else { (self.m.qdata.outputs.clone(), false) };
                        if let Some(d) = list.get(i % 1000).filter(|d| !d.default) {
                            let id = d.id.clone();
                            self.q_act("", move || if input { audio::set_default_input(&id, Mode::Apply) } else { audio::set_default_output(&id, Mode::Apply) }.map(|_| String::new()));
                            return;
                        }
                    }
                    QPage::Project => match crate::qpages::PROJECT.get(i) {
                        Some((_, key)) => {
                            let key = *key;
                            self.m.qdata.project = Some(key.to_string());
                            self.q_act("", move || rtbcore::quick::set_project(key, Mode::Apply).map(|_| String::new()));
                            return;
                        }
                        None => {
                            shell_open("ms-settings-connectabledevices:devicediscovery");
                            self.close_panel();
                            return;
                        }
                    },
                    QPage::A11y => {
                        if let Some((_, key, _)) = crate::qpages::A11Y.get(i) {
                            let key = *key;
                            let on = crate::qpages::a11y_on(&self.m.qdata.a11y, key);
                            self.q_act(key, move || rtbcore::quick::set_a11y(key, !on, Mode::Apply).map(|_| String::new()));
                            return;
                        }
                    }
                    QPage::Vpn | QPage::Background | QPage::AiWall | QPage::None => {}
                }
            }
            Hit::QBtn(i, k) => {
                self.commit_edit();
                match self.m.qpage {
                    QPage::Wifi => {
                        let rows = crate::qpages::wifi_rows(&self.m);
                        let ssid = rows.get(i).map(|n| n.ssid.clone()).unwrap_or_default();
                        match k {
                            0 => self.q_act(&ssid.clone(), move || rtbcore::wlan::disconnect(Mode::Apply).map(|_| String::new())),
                            1 => {
                                shell_open("ms-settings:network-wifi");
                                self.close_panel();
                            }
                            2 => self.wifi_connect_open(),
                            3 => {
                                let s2 = ssid.clone();
                                self.q_act(&ssid, move || rtbcore::wlan::forget(&s2, Mode::Apply).map(|_| String::new()));
                            }
                            _ => {}
                        }
                        return;
                    }
                    QPage::Bt => {
                        let rows = crate::qpages::bt_rows(&self.m);
                        if let Some(d) = rows.get(i) {
                            let id = d.id.clone();
                            let id2 = id.clone();
                            match k {
                                0 => self.q_act(&id, move || rtbcore::bt::disconnect(&id2, Mode::Apply).map(|_| String::new())),
                                2 => self.q_act(&id, move || rtbcore::bt::connect(&id2, Mode::Apply).map(|_| String::new())),
                                3 => {
                                    let key = format!("btremove:{id}");
                                    if self.m.armed.as_deref() != Some(key.as_str()) {
                                        self.m.armed = Some(key);
                                        self.paint_panel();
                                        return;
                                    }
                                    self.m.armed = None;
                                    self.q_act(&id, move || rtbcore::bt::unpair(&id2, Mode::Apply).map(|_| String::new()));
                                }
                                4 => self.q_act(&id, move || rtbcore::bt::pair(&id2, Mode::Apply).map(|_| String::new())),
                                5 => {
                                    let pin = self.m.qbt_pin.clone();
                                    self.m.qbt_pin_for = None;
                                    self.q_act(&id, move || rtbcore::bt::pair_with_pin(&id2, Some(&pin), Mode::Apply).map(|_| String::new()));
                                }
                                _ => {}
                            }
                        }
                        return;
                    }
                    QPage::Vpn => {
                        if let Some(p) = self.m.status.ras_vpns.get(i).cloned() {
                            let want = k == 1;
                            let name = p.name.clone();
                            let name2 = name.clone();
                            let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                            self.m.qbusy = Some(name.clone());
                            on_worker(self.status_slot.clone(), move || {
                                if let Err(e) = rtbcore::rasvpn::set_profile(&name2, want, mode) {
                                    taskbar::log(&format!("windows vpn {name2}: {e}"));
                                }
                            });
                            self.paint_panel();
                        }
                        return;
                    }
                    _ => {}
                }
            }
            Hit::QSettings => {
                self.settings_menu(bar, None);
                return;
            }
            Hit::Menu(k) => {
                self.menu_act(k);
                return;
            }
            Hit::SetOpt(o, v) => {
                self.set_option(o, v);
                return;
            }
            Hit::Thumb(k) => {
                if let Some(PanelKind::Preview(i)) = kind {
                    let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
                    if let Some(hw) = self.bars.get(bar).and_then(|b| b.dock.get(i)).and_then(|d| d.windows.get(k).copied()) {
                        let h = HWND(hw as *mut _);
                        unsafe {
                            if IsIconic(h).as_bool() {
                                let _ = ShowWindowAsync(h, SW_RESTORE);
                            }
                            if !IsHungAppWindow(h).as_bool() {
                                SwitchToThisWindow(h, true);
                            }
                        }
                    }
                }
                self.close_panel();
                return;
            }
            Hit::ThumbClose(k) => {
                if let Some(PanelKind::Preview(i)) = kind {
                    let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
                    if let Some(hw) = self.bars.get(bar).and_then(|b| b.dock.get(i)).and_then(|d| d.windows.get(k).copied()) {
                        unsafe {
                            let _ = PostMessageW(Some(HWND(hw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    }
                }
                self.close_panel();
                return;
            }
            Hit::Dock(i) if kind == Some(PanelKind::DockOverflow) => {
                let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                self.close_panel();
                if shift && ctrl {
                    self.run_dock_admin(bar, i);
                } else if shift {
                    if let Some(id) = self.bars.get(bar).and_then(|b| b.dock.get(i)).and_then(|x| x.app_id.clone()) {
                        launch_bg(&id);
                    }
                } else {
                    self.activate_item(bar, i, true);
                }
                return;
            }
            Hit::Dock(i) if kind == Some(PanelKind::Tray) => {
                if let Some(ic) = self.m.tray.get(i).cloned() {
                    let (cx, cy) = self.tray_click_point(ic.owner, ic.uid, ic.guid);
                    // the popup stays as long as a double click may take (it closes at once when the app's own window
                    // comes to the front)
                    self.overflow_tip.hide();
                    let _ = tray::click(ic.owner, ic.uid, tray::Click::Left, cx, cy);
                    let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                    unsafe {
                        SetTimer(Some(main), T_TRAY_CLOSE, windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() + 30, None);
                    }
                    self.paint_panel();
                } else {
                    self.close_panel();
                }
                return;
            }
            _ => {}
        }
        self.paint_panel();
    }

    /// What a dock menu's on/off rows show, read from Windows now: the app starts at sign-in (only a program
    /// file of its own: not a Store app), its windows stay on top.
    fn dock_menu_info(&self, bar: usize, i: usize) -> crate::model::DockMenuInfo {
        let Some(d) = self.bars.get(bar).and_then(|b| b.dock.get(i)) else { return Default::default() };
        let app = self.m.apps.iter().find(|a| Some(&a.id) == d.app_id.as_ref());
        let startup = app.filter(|a| !a.packaged && a.path.to_lowercase().ends_with(".exe")).map(|a| settings::starts_at_signin(&a.path));
        let on_top = d.windows.iter().any(|h| unsafe { GetWindowLongPtrW(HWND(*h as *mut _), GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0);
        crate::model::DockMenuInfo { startup, on_top }
    }

    /// A row of a right-click menu.
    fn menu_act(&mut self, k: usize) {
        let Some(p) = self.panel.as_ref() else { return };
        let (kind, bar) = (p.kind, p.bar);
        let rows = match kind {
            PanelKind::Menu(i) => self.bars.get(bar).and_then(|b| b.dock.get(i)).map(|d| dock_menu(d, &self.m)).unwrap_or_default(),
            PanelKind::ThumbMenu(hw) => crate::preview::thumb_menu(hw),
            PanelKind::WsMenu(_) => ws_menu(&self.m),
            PanelKind::BarMenu(k) => bar_menu(k, &self.m),
            _ => vec![],
        };
        let Some((_, _, act)) = rows.get(k).cloned() else { return };
        // a title or a line: nothing to do
        if matches!(act, MenuAct::Head | MenuAct::Sep) {
            return;
        }
        let item = match kind {
            PanelKind::Menu(i) => self.bars.get(bar).and_then(|b| b.dock.get(i)).cloned(),
            _ => None,
        };
        self.close_panel();
        match act {
            MenuAct::NewWindow => {
                if let Some(id) = item.as_ref().and_then(|d| d.app_id.clone()) {
                    launch_bg(&id);
                }
            }
            MenuAct::Pin => {
                if let Some(id) = item.as_ref().and_then(|d| d.app_id.clone()) {
                    if !self.m.cfg.pins.contains(&id) {
                        self.m.cfg.pins.push(id);
                        self.m.cfg.pins_set = true;
                        self.m.cfg.save();
                    }
                }
            }
            MenuAct::Unpin => {
                if let Some(id) = item.as_ref().and_then(|d| d.app_id.clone()) {
                    self.m.cfg.pins.retain(|p| *p != id);
                    self.m.cfg.pins_set = true;
                    self.m.cfg.save();
                }
            }
            MenuAct::PinProgram => {
                // Windows' picker on a worker (it blocks); the pick comes back as WM_PINPICK
                std::thread::spawn(|| {
                    let _c = util::Com::init();
                    if let Some(p) = settings::pick_file("Programs", "*.exe;*.lnk;*.bat;*.cmd") {
                        if let Ok(mut g) = PIN_PICK.lock() {
                            *g = Some(p);
                        }
                        let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                        unsafe {
                            let _ = PostMessageW(Some(h), WM_PINPICK, WPARAM(0), LPARAM(0));
                        }
                    }
                });
            }
            MenuAct::RunAdmin => {
                if let Some(d) = &item {
                    let target = d.app_id.as_deref().and_then(|id| crate::model::admin_target(id, &self.m.apps));
                    if let Some(tg) = target {
                        let w = util::wide(&tg);
                        shell_bg("runas", w);
                    }
                }
            }
            MenuAct::CloseAll => end_task(&item.map(|d| d.windows).unwrap_or_default(), &self.m.windows),
            MenuAct::Head | MenuAct::Sep => {}
            MenuAct::Locate => {
                let app = item.as_ref().and_then(|d| self.m.apps.iter().find(|a| Some(&a.id) == d.app_id.as_ref()));
                if let Some(p) = app.map(|a| a.path.clone()).filter(|p| !p.is_empty()) {
                    reveal(&p);
                }
            }
            MenuAct::AppSettings => {
                if let Some(id) = item.as_ref().and_then(|d| d.app_id.clone()) {
                    let pfn = id.split('!').next().unwrap_or("").to_string();
                    shell_open(&format!("ms-settings:appsfeatures-app?{pfn}"));
                }
            }
            MenuAct::Startup(on) => {
                let app = item.as_ref().and_then(|d| self.m.apps.iter().find(|a| Some(&a.id) == d.app_id.as_ref())).cloned();
                if let Some(a) = app {
                    let r = settings::set_start_at_signin(&a.path, &a.name, !on, Mode::Apply);
                    taskbar::log(&format!("open at sign-in {} -> {}: {r:?}", a.name, !on));
                }
            }
            MenuAct::OnTop(on) => {
                // every window of the app stays above the others (or stops); none takes the focus
                for hw in item.map(|d| d.windows).unwrap_or_default() {
                    unsafe {
                        let _ = SetWindowPos(HWND(hw as *mut _), Some(if on { HWND_NOTOPMOST } else { HWND_TOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
                    }
                }
            }
            MenuAct::MinAll => {
                for hw in item.map(|d| d.windows).unwrap_or_default() {
                    unsafe {
                        let _ = ShowWindowAsync(HWND(hw as *mut _), SW_MINIMIZE);
                    }
                }
            }
            MenuAct::ShowAll => {
                let wins = item.map(|d| d.windows).unwrap_or_default();
                // the last one restored comes to the front: the first of the list (the one used last)
                for hw in wins.iter().rev() {
                    unsafe {
                        let _ = ShowWindowAsync(HWND(*hw as *mut _), SW_RESTORE);
                    }
                }
                if let Some(hw) = wins.first() {
                    unsafe {
                        SwitchToThisWindow(HWND(*hw as *mut _), true);
                    }
                }
            }
            MenuAct::CloseWins => {
                for hw in item.map(|d| d.windows).unwrap_or_default() {
                    unsafe {
                        let _ = PostMessageW(Some(HWND(hw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
            }
            MenuAct::NewWorkspace => {
                let i = self.m.ws.add();
                self.m.cfg.workspaces = self.m.ws.names();
                self.m.cfg.save();
                self.switch_ws(i);
            }
            MenuAct::Lang(hkl) => {
                // back to the app it was opened for, then switch that app (Windows keeps a layout per app)
                let target = self.lang_target;
                if target != 0 {
                    unsafe {
                        let _ = SetForegroundWindow(HWND(target as *mut _));
                    }
                    let _ = settings::set_keyboard_layout(target, hkl, Mode::Apply);
                }
                self.m.status.kb_mark = settings::lang_mark((hkl as usize & 0xFFFF) as u16);
                self.m.kb_hkl = hkl;
            }
            MenuAct::Uri("ms-actioncenter:") => self.open_notifs(),
            MenuAct::Uri(u) => shell_open(u),
            MenuAct::Eject(i) => {
                if let Some(d) = self.m.usb.get(i).cloned() {
                    let mode = if std::env::var_os("RTB_SELFTEST").is_some() { Mode::DryRun } else { Mode::Apply };
                    std::thread::spawn(move || {
                        let r = rtbcore::hwstatus::eject(&d.id, mode);
                        let say = r.map(|_| format!("{} can be taken out now", d.name)).unwrap_or_else(|e| e);
                        let now = rtbcore::hwstatus::usb_devices();
                        tell_signs(|x| {
                            x.usb = Some(now);
                            x.say = Some(say);
                        });
                    });
                }
            }
            MenuAct::Run(cmd, admin) => {
                if admin {
                    let w = util::wide(cmd);
                    shell_bg("runas", w);
                } else {
                    shell_open(cmd);
                }
            }
            MenuAct::OpenRecent(i) => {
                if let Some((_, path)) = self.m.jump.get(i).cloned() {
                    let ext = std::path::Path::new(&path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                    if !["exe", "com", "bat", "cmd", "msi", "ps1", "vbs", "js", "scr", "pif", "jar", "hta", "wsf"].contains(&ext.as_str()) {
                        shell_open(&path);
                    }
                }
            }
            MenuAct::OpenJump(si, ii) => {
                if let Some(it) = self.m.jump_sections.get(si).and_then(|s| s.items.get(ii)).cloned() {
                    std::thread::spawn(move || {
                        if it.is_task {
                            let _ = rtbcore::jumplist::open(&it, Mode::Apply);
                        } else {
                            let ext = std::path::Path::new(&it.target).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                            // (a link of the app's own with arguments, "a recent folder", is the app itself)
                            if !it.args.is_empty() || !["exe", "com", "bat", "cmd", "msi", "ps1", "vbs", "js", "scr", "pif", "jar", "hta", "wsf"].contains(&ext.as_str()) {
                                let _ = rtbcore::jumplist::open(&it, Mode::Apply);
                            }
                        }
                    });
                }
            }
            MenuAct::PowerMenu => {
                self.open_panel(PanelKind::BarMenu(BarMenu::Power), bar);
                return;
            }
            MenuAct::Power(w) => {
                if let Err(e) = settings::power_action(w, Mode::Apply) {
                    taskbar::log(&format!("power {w}: {e}"));
                }
            }
            MenuAct::TaskManager => shell_open("taskmgr.exe"),
            MenuAct::ShowDesktop => self.show_desk.toggle(&self.m.windows),
            MenuAct::BarSettings => {
                self.settings_menu(bar, None);
                return;
            }
            MenuAct::NewDesk => {
                std::thread::spawn(|| {
                    let _ = rtbcore::vdesk::create(Mode::Apply);
                });
            }
            MenuAct::CloseDesk => {
                // close the desktop that was right-clicked: go there first, then close it
                let d = if let PanelKind::WsMenu(i) = kind { i } else { self.m.vdesk_cur };
                std::thread::spawn(move || {
                    let _ = rtbcore::vdesk::switch_to(d, Mode::Apply);
                    std::thread::sleep(std::time::Duration::from_millis(350));
                    if rtbcore::vdesk::list().1 == d {
                        let _ = rtbcore::vdesk::close_current(Mode::Apply);
                    }
                });
            }
            MenuAct::TaskView => {
                std::thread::spawn(|| {
                    let _ = rtbcore::vdesk::task_view(Mode::Apply);
                });
            }
            MenuAct::WinRestore | MenuAct::WinMin | MenuAct::WinMax | MenuAct::WinOnTop(_) | MenuAct::WinClose => {
                if let PanelKind::ThumbMenu(hw) = kind {
                    crate::preview::exec_thumb_act(hw, act);
                }
            }
            MenuAct::DeleteWorkspace => {
                if let PanelKind::WsMenu(i) = kind {
                    let show = self.m.ws.remove(i);
                    for hw in show {
                        unsafe {
                            let _ = ShowWindowAsync(HWND(hw as *mut _), SW_SHOWNA);
                        }
                    }
                    taskbar::save_hidden_windows(&self.m.ws.hidden());
                    self.m.cfg.workspaces = self.m.ws.names();
                    self.m.cfg.save();
                }
            }
        }
        self.paint_all();
    }

    /// Switch workspace: hide the old one's windows, show the new one's (crash-safe list on disk).
    fn switch_ws(&mut self, to: usize) {
        // only what is on screen now is hidden (a window closed to the tray stays closed), only that comes back
        let (hide, show) = self.m.ws.switch(to, |h| unsafe { IsWindowVisible(HWND(h as *mut _)).as_bool() });
        // the list is written first, so a crash between the two steps still shows everything again
        taskbar::save_hidden_windows(&self.m.ws.hidden());
        unsafe {
            for hw in hide {
                let _ = ShowWindowAsync(HWND(hw as *mut _), SW_HIDE);
            }
            for hw in &show {
                let _ = ShowWindowAsync(HWND(*hw as *mut _), SW_SHOWNA);
            }
            if let Some(first) = show.first() {
                SwitchToThisWindow(HWND(*first as *mut _), true);
            }
        }
        self.paint_all();
    }

    /// Open a Quick Settings page in the panel's place and read its data.
    fn open_qpage(&mut self, p: QPage) {
        let from = self.m.qpage;
        m_reset_qpage(&mut self.m);
        self.m.qpage_prev = from;
        self.m.qpage = p;
        self.m.qpage_t0 = Some(std::time::Instant::now());
        start_anim();
        self.q_age = 0;
        let _ = self.q_tx.send(QJob::Load(p, false));
        self.paint_panel();
    }

    /// Run a change for row `key` of the open page on the quick worker (the row shows "Working…").
    fn q_act(&mut self, key: &str, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        self.m.qbusy = Some(key.to_string());
        self.m.qmsg = None;
        let _ = self.q_tx.send(QJob::Act(self.m.qpage, key.to_string(), Box::new(f)));
        self.paint_panel();
    }

    /// Connect to the open Wi-Fi row (Connect button or Enter in its key field).
    fn wifi_connect_open(&mut self) {
        let rows = crate::qpages::wifi_rows(&self.m);
        let Some(key) = self.m.qopen.clone() else { return };
        let auto = self.m.qauto;
        let pass = self.m.qpass.clone();
        let (ssid, pw, hidden) = if key == crate::qpages::HIDDEN {
            if self.m.qssid.trim().is_empty() {
                self.m.qmsg = Some((key, "Type the network name".into(), true));
                self.paint_panel();
                return;
            }
            (self.m.qssid.trim().to_string(), (!pass.is_empty()).then_some(pass), true)
        } else {
            let Some(n) = rows.iter().find(|n| n.ssid == key) else { return };
            let need = crate::qpages::wifi_needs_key(&self.m, n);
            if need && pass.is_empty() {
                self.m.qmsg = Some((key, "Enter the network security key".into(), true));
                self.m.edit = Some((EditField::WifiPass, Field::default()));
                self.paint_panel();
                return;
            }
            (n.ssid.clone(), if need || !pass.is_empty() { Some(pass) } else { None }, false)
        };
        self.q_act(&key, move || rtbcore::wlan::connect(&ssid, pw.as_deref(), auto, hidden, Mode::Apply).map(|_| String::new()));
    }

    /// A tray icon is carried: over the status island it stands on the bar at the pointer's place, anywhere else it
    /// belongs into the popup. Both show at once where it would land.
    fn carry_tray(&mut self, d: &crate::trayui::TrayDrag) {
        let mut at = POINT::default();
        let _ = unsafe { GetCursorPos(&mut at) };
        let Some(b) = self.bars.get(d.bar) else { return };
        let s = b.mon.scale();
        let (x, y) = ((at.x - b.origin.0) as f32, (at.y - b.origin.1) as f32);
        let isl = b.lay.rest[STATUS];
        let vert = b.lay.edge[STATUS].vertical();
        let (across, from, to, along) = if vert { ((x - isl.cx()).abs(), isl.y, isl.b(), y) } else { ((y - isl.cy()).abs(), isl.x, isl.r(), x) };
        let over = across <= 36.0 * s && along > from - 40.0 * s && along < to + 24.0 * s;
        let mut new = self.m.tray_carry.as_ref() != Some(&d.key);
        self.m.tray_carry = Some(d.key.clone());
        if over {
            let seen: Vec<(String, f32)> = (b.lay.hits.iter())
                .filter_map(|(r, h)| if let Hit::TrayPinned(i) = h { self.m.tray.get(*i).map(|ic| (ic.stable_key(), if vert { r.cy() } else { r.cx() })) } else { None })
                .filter(|(k, _)| *k != d.key)
                .collect();
            let n = seen.iter().filter(|(_, mid)| *mid < along).count();
            let keys: Vec<String> = seen.into_iter().map(|x| x.0).collect();
            new |= crate::trayui::place_tray_pin(&mut self.m.cfg.tray_pins, &d.key, &keys, n);
        } else if self.m.cfg.tray_pins.contains(&d.key) {
            self.m.cfg.tray_pins.retain(|k| *k != d.key);
            new = true;
        }
        if let Some(ic) = self.m.tray.iter().find(|ic| ic.stable_key() == d.key) {
            self.tray_ghost.show(self.dev, &bar_theme(&self.m), &self.m, ic, at, s);
        }
        if new {
            self.paint_all();
            self.paint_panel();
        }
    }

    /// The carried tray icon is let go: it stays where it is shown. False: nothing was carried.
    fn drop_tray(&mut self) -> bool {
        let moved = self.drag_tray.take().is_some_and(|d| d.moved);
        if moved {
            self.tray_ghost.hide();
            self.m.tray_carry = None;
            self.m.pressed = None;
            self.m.cfg.save();
            self.paint_all();
            self.paint_panel();
        }
        moved
    }

    /// The app window in front (not ours): what the language list and the mark follow.
    fn app_front(&self) -> isize {
        let fg = unsafe { GetForegroundWindow() };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
        if pid == std::process::id() { self.m.fg } else { fg.0 as isize }
    }

    /// The language mark of the app in front, at once (Alt+Shift, Win+Space, a click in the list, a new app in
    /// front). Only a changed mark repaints.
    fn refresh_lang(&mut self) {
        // one of our pages has the keyboard (Start, search): a switch changes this thread's language, so that is
        // the one to show (Sajjad 2026-11-28: the mark stayed old while a page was open)
        let fg = unsafe { GetForegroundWindow() };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
        // (the Start menu is no panel; its window is on this thread too: the mark stayed old while it was open,
        // Sajjad 2026-12-25)
        let ours = pid == std::process::id() && (self.panel.is_some() || crate::startmenu::is_open());
        let front = self.app_front();
        if front == 0 && !ours {
            return;
        }
        let tid = if ours { 0 } else { unsafe { GetWindowThreadProcessId(HWND(front as *mut _), None) } };
        let hkl = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(tid) };
        self.m.kb_hkl = hkl.0 as isize;
        let mark = settings::lang_mark((hkl.0 as usize & 0xFFFF) as u16);
        if mark != self.m.status.kb_mark {
            self.set_mark(mark, hkl.0 as isize);
        }
    }

    /// Show a new language mark with its slide (180 ms).
    fn set_mark(&mut self, mark: String, hkl: isize) {
        self.m.kb_hkl = hkl;
        if mark == self.m.status.kb_mark {
            return;
        }
        let old = std::mem::replace(&mut self.m.status.kb_mark, mark);
        self.m.kb_anim = Some((old, std::time::Instant::now()));
        // the status island is folded away: the new language shows in a small island for a moment
        if self.bars.iter().any(|b| b.fold[STATUS].1 < 1.0) {
            self.m.lang_pop = Some(std::time::Instant::now());
            for b in &mut self.bars {
                b.moving = true;
            }
        }
        start_anim();
        for i in 0..self.bars.len() {
            self.paint_bar(i);
        }
    }

    /// Show every window hidden by workspaces (quit).
    fn show_all_workspaces(&mut self) {
        for hw in self.m.ws.hidden() {
            unsafe {
                let _ = ShowWindowAsync(HWND(hw as *mut _), SW_SHOWNA);
            }
        }
        taskbar::save_hidden_windows(&[]);
    }

    /// The settings page: option `o` set to `v`.
    fn set_option(&mut self, o: u8, v: u8) {
        let c = &mut self.m.cfg;
        let mut rebuild = false;
        // leaving workspaces: every window they hid comes back first
        let mut leave_ws = false;
        // an island goes away or comes out (no new windows: the islands slide)
        let mut refold = false;
        // the strip kept free (and the strip window) follows
        let mut restrip = false;
        let mut left_changed = false;
        match o {
            0 => c.theme = [ThemeMode::Auto, ThemeMode::Dark, ThemeMode::Light][v.min(2) as usize].clone(),
            1 => c.accent = if v == 0 { None } else { ACCENTS.get(v as usize - 1).copied() },
            2 => c.meter = !c.meter,
            3 => c.meter_gpu = !c.meter_gpu,
            20 => c.meter_cpu = !c.meter_cpu,
            21 => c.meter_ram = !c.meter_ram,
            // the left island's content (it comes on with it), or off (30, 2); it slides in or away, and with
            // Desktops the dock shows only this desktop's windows
            12 | 30 => {
                let to = match (o, v) {
                    (12, v) => v.min(1),
                    (_, 2..) => 2,
                    // shown or auto-hide: on, with what it held
                    _ if c.left >= 2 => c.left_was.min(1),
                    _ => c.left,
                };
                if c.left == 0 && to != 0 {
                    leave_ws = true;
                }
                if c.left < 2 && to == 2 {
                    c.left_was = c.left;
                }
                if to < 2 {
                    c.left_was = to;
                }
                left_changed = c.left != to;
                c.left = to;
                refold = true;
            }
            // maximized apps: Full screen (0, the bar makes way) or Reserve space (1, they end above the bar). No new
            // windows: the strip and the islands follow at once
            39 => {
                c.max_mode = if v == 1 { MAX_RESERVE } else { MAX_FULL };
                refold = true;
                restrip = true;
            }
            14 => {
                c.magnify = !c.magnify;
            }
            40 => {
                c.show_desktop = !c.show_desktop;
            }
            41 => {
                c.auto_hide = !c.auto_hide;
                refold = true;
                restrip = true;
            }
            42 => {
                c.full_top = v == 1;
                rebuild = true;
                restrip = true;
            }
            43 => {
                c.never_combine = v == 1;
            }
            // Liquid Glass on or off: every window takes the new look (the Start menu too, see follow_look)
            81 => {
                c.liquid = !c.liquid;
                c.blur = blur_now(c.clear());
                // (the compositor keeps pictures of the islands' glass: they are made again)
                rebuild = true;
            }
            44 => {
                c.icon_size = v.min(2);
                rebuild = true;
                restrip = true;
            }
            45..=48 | 70..=80 => {
                c.more.set(o, v);
                pops::follow(&c.more);
                crate::signs::COUNT.store(c.more.sign_notifs, Ordering::SeqCst);
                crate::signs::MEDIA.store(c.more.sign_media, Ordering::SeqCst);
                if o == 70 && c.more.sign_notifs {
                    // turned on: Windows may have to be asked for the right to count (it decides)
                    std::thread::spawn(|| {
                        let _c = util::Com::init();
                        rtbcore::notifs::ask();
                        let n = rtbcore::notifs::unread();
                        tell_signs(|x| x.unread = Some(n));
                    });
                }
            }
            35 => {
                // one bar along the bottom (islands dragged elsewhere come down into it; their places are kept for
                // when the islands come back)
                c.full = v == 1;
                rebuild = true;
            }
            36 => {
                c.apps_left = v == 1;
            }
            // island places: back to the usual ones
            37 => {
                if v == 1 {
                    c.isl_pos = [None; 3];
                    rebuild = true;
                    refold = true;
                }
            }
            // older option numbers (per-island auto-hide 31 / 32, the full-width bar's auto-hide 38, "Islands: Hide /
            // Keep shown" 33, the left island's own auto-hide 30 0 / 1): gone, they change nothing any more
            4 | 30..=38 | 50..=69 => return,
            7 => {
                let on = !rtbcore::aiwall::enabled();
                if let Err(e) = rtbcore::aiwall::set_enabled(on) {
                    taskbar::log(&format!("settings: AI wallpapers switch: {e}"));
                }
                self.m.ai_on = on;
            }
            8 => {
                // the on/off switch: the bar quits (off) or starts (on, from the Settings-only window)
                switch_bar(self.m.standalone);
                return;
            }
            // the Gemini key: the one in the clipboard is taken, or the saved one is deleted
            90 => {
                let t = clipboard_text();
                let key = t.trim();
                // (a whole sentence or a link is no key)
                let ok = (20..=300).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
                if ok && rtbcore::aiwall::set_key(key).is_ok() {
                    self.m.ai_key = true;
                } else {
                    crate::startmenu::say_at_setting("b:key", "Copy the key first, then paste it here");
                }
            }
            91 => {
                rtbcore::aiwall::clear_key();
                self.m.ai_key = false;
            }
            9 => {
                if let Err(e) = rtbcore::aiwall::set_gemini(v == 1) {
                    taskbar::log(&format!("settings: picture maker: {e}"));
                }
                self.m.ai_gemini = v == 1;
            }
            _ => {}
        }
        c.save();
        menuhost::follow_conf(&self.m);
        let c = &mut self.m.cfg;
        METER_ACTIVE.store(c.meter || c.meter_cpu || c.meter_ram || c.meter_gpu, Ordering::SeqCst);
        METER_GPU.store(c.meter_gpu, Ordering::SeqCst);
        if leave_ws {
            self.show_all_workspaces();
            self.m.ws.merge_all();
        }
        if left_changed {
            // the dock shows only this desktop's windows with Desktops: read the windows again
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = PostMessageW(Some(main), WM_WINS, WPARAM(0), LPARAM(0));
            }
        }
        if refold {
            self.fold_check();
        }
        if restrip || left_changed {
            self.reserve_strip();
            self.fill_sync();
        }
        // icons are drawn per theme only once: a new theme or glass keeps them; a rebuild makes new windows (the
        // Settings window keeps its size whatever rows its page shows); quick flips make one rebuild
        if rebuild {
            self.request_rebuild();
        } else {
            self.paint_all();
            // a new island window goes on top of the others: the page stays above the bar
            if left_changed {
                self.raise_panel();
            }
        }
    }

    /// The open page above the bar's windows again (new island windows go to the top).
    fn raise_panel(&self) {
        if let Some(p) = self.panel.as_ref() {
            unsafe {
                let _ = SetWindowPos(p.surf.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// Motion frame: hover plates gliding, panels opening.
    fn anim_frame(&mut self) -> bool {
        let mut moving = false;
        // each bar is drawn at most once per frame (it used to be drawn up to four times: once per reason)
        let mut dirty = vec![false; self.bars.len()];
        if let Some((_, t0)) = &self.m.kb_anim {
            let running = t0.elapsed().as_secs_f32() < 0.2 * ANIM;
            if !running {
                self.m.kb_anim = None;
            }
            dirty.iter_mut().for_each(|d| *d = true);
            moving |= running;
        }
        if self.look_dirty {
            self.look_dirty = false;
            self.paint_all();
            dirty.iter_mut().for_each(|d| *d = false);
        }
        if self.m.fxb.running() {
            dirty.iter_mut().for_each(|d| *d = true);
            moving = true;
        }
        // the magnifier follows the pointer where it is now, not where the last mouse message said
        let cursor = unsafe {
            let mut p = POINT::default();
            GetCursorPos(&mut p).is_ok().then_some((p.x, p.y))
        };
        let (a, bb, c) = LANG_POP_S;
        let pop = self.m.lang_pop.is_some_and(|t| t.elapsed().as_secs_f32() < a + bb + c);
        for i in 0..self.bars.len() {
            let b = &mut self.bars[i];
            if b.glide.is_some() {
                dirty[i] = true;
            }
            if b.moving {
                if let (Some((cx, cy)), true) = (cursor, b.mag.1 >= 1.0) {
                    let (x, y) = ((cx - b.origin.0) as f32, (cy - b.origin.1) as f32);
                    if b.lay.apps_isl.has(x, y) {
                        b.mag_x = b.lay.along(APPS, x, y);
                    }
                }
                dirty[i] = true;
            }
        }
        for i in 0..self.bars.len() {
            if !dirty[i] {
                continue;
            }
            self.paint_bar(i);
            let b = &self.bars[i];
            moving |= b.glide.is_some();
            if b.moving {
                // (moved by the compositor: only the language pop goes frame by frame)
                let running = (b.stage.is_none() && ease_val(&b.mag, MAG_S).1) || (b.stage.is_none() && b.fold.iter().any(|f| ease_val(f, FOLD_S).1)) || pop;
                self.bars[i].moving = running;
                moving |= running;
            }
        }
        // a closing page: one more frame, or gone
        if let Some(c) = self.closing.take() {
            if c.out.is_some_and(|t| t.elapsed().as_secs_f32() >= CLOSE_S) {
                destroy_panel(c);
            } else {
                // painted through the same path as the open page (swapped in for one frame)
                let cur = self.panel.replace(c);
                self.paint_panel();
                let c = std::mem::replace(&mut self.panel, cur);
                self.closing = c;
                moving = true;
            }
        }
        // a page: opening (rise and fade), a page of Quick Settings sliding in
        let Some(p) = self.panel.as_ref() else { return moving };
        let opening = p.born.elapsed().as_secs_f32() < open_s(self.m.cfg.liquid) + 0.02 || (p.kind == PanelKind::Quick && self.m.qpage_t0.is_some_and(|t| t.elapsed().as_secs_f32() < crate::ui::QPAGE_S + 0.02));
        let fx = self.m.fx.running()
            || self.m.fxh.borrow().running();
        // a carried Quick Settings tile held at the grid's edge turns the page, with no pointer move
        let qcarry = self.m.qdrag.as_ref().is_some_and(|d| d.moved);
        if qcarry {
            self.qdrag_tick();
        }
        let qcarry = qcarry || self.m.qland.is_some();
        if opening || fx || qcarry {
            self.paint_panel();
            moving = true;
        }
        moving
    }

    /// A page that closes in the middle of a drag changes nothing.
    fn drop_drag_state(&mut self) {
        self.m.qdrag = None;
    }

    /// A press on a Quick Settings tile may become a drag (it starts once the pointer moves a few pixels; a plain
    /// click still switches it, and its corner button still opens its page).
    fn start_qdrag(&mut self, hit: Hit, x: f32, y: f32) {
        if self.kind() != Some(PanelKind::Quick) || self.m.qpage != QPage::None {
            return;
        }
        let (Hit::QTile(i) | Hit::QMore(i)) = hit else { return };
        let Some(r) = self.panel.as_ref().and_then(|p| p.hits.iter().find(|(_, h)| *h == Hit::QTile(i)).map(|(r, _)| *r)) else { return };
        let Some(name) = quick_tiles(&self.m).get(i).map(|t| t.name.to_string()) else { return };
        self.m.qland = None;
        self.m.qdrag = Some(QDrag { name, to: i, x0: x, y0: y, x, y, grab: (x - r.x, y - r.y), moved: false, turn: None });
    }

    /// The carried Quick Settings tile: the place it would take, and the page turning while it is held at the grid's
    /// bottom or top edge or over a page dot.
    fn qdrag_tick(&mut self) {
        let Some(mut d) = self.m.qdrag.clone() else { return };
        let s = self.panel.as_ref().and_then(|p| self.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
        let g = self.m.qgrid.clone();
        let page = self.m.qtpage;
        let want = match g.dots.iter().position(|r| r.inset(-2.0 * s, -4.0 * s).has(d.x, d.y)) {
            Some(k) => Some(k),
            None if d.y >= g.r.b() - 3.0 * s && page + 1 < g.pages => Some(page + 1),
            None if d.y <= g.r.y + 3.0 * s && page > 0 => Some(page - 1),
            None => None,
        }
        .filter(|k| *k != page);
        match (want, d.turn) {
            (Some(k), Some((w, t0))) if w == k => {
                if t0.elapsed().as_secs_f32() >= 0.45 {
                    self.m.qtpage = k;
                    d.turn = None;
                }
            }
            (Some(k), _) => d.turn = Some((k, std::time::Instant::now())),
            (None, _) => d.turn = None,
        }
        d.to = g.slot_at(d.x, d.y, self.m.qtpage);
        self.m.qdrag = Some(d);
    }

    /// The carried tile's new place goes into the saved order.
    fn qdrag_commit(&mut self, d: &QDrag) {
        let tiles = quick_tiles(&self.m);
        let shown: Vec<&str> = tiles.iter().map(|t| t.name).collect();
        let Some(from) = shown.iter().position(|n| *n == d.name) else { return };
        if from != d.to {
            self.m.cfg.quick_order = quick_move(&self.m.cfg.quick_order, &shown, from, d.to);
            self.m.cfg.save();
        }
    }

    /// The carried tile let go: it takes its place and settles there (it glides down from the pointer).
    fn drop_qdrag(&mut self, d: QDrag) {
        self.qdrag_commit(&d);
        self.m.qland = Some((d.name, std::time::Instant::now()));
        self.m.pressed = None;
        self.m.hover = None;
        if let Some(p) = self.panel.as_mut() {
            p.hover = None;
        }
        start_anim();
        self.paint_panel();
    }

    /// The wheel over the tiles turns their page (one turn per notch or touchpad swipe; it never stops between).
    fn quick_wheel(&mut self, delta: f32, x: f32, y: f32) {
        let s = self.panel.as_ref().and_then(|p| self.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
        let g = &self.m.qgrid;
        let area = g.dots.iter().fold(g.r, |a, d| R::new(a.x, a.y, a.w, a.h.max(d.b() - a.y))).inset(-4.0 * s, -4.0 * s);
        if g.pages < 2 || !area.has(x, y) || self.m.qdrag.as_ref().is_some_and(|d| d.moved) {
            return;
        }
        let pages = g.pages;
        let (acc, last, mut turned) = self.m.qwheel;
        let now = std::time::Instant::now();
        let mut acc = if last.is_some_and(|t| t.elapsed().as_millis() < 300) { acc + delta } else { delta };
        if acc.abs() >= 60.0 {
            // a touchpad swipe sends many small turns: one page per swipe
            if !turned.is_some_and(|t| t.elapsed().as_secs_f32() < 0.35) {
                let p = (self.m.qtpage as i32 - acc.signum() as i32).clamp(0, pages as i32 - 1) as usize;
                if p != self.m.qtpage {
                    self.m.qtpage = p;
                    turned = Some(now);
                    start_anim();
                    self.paint_panel();
                }
            }
            acc = 0.0;
        }
        self.m.qwheel = (acc, Some(now), turned);
    }

    fn slider_to(&mut self, i: usize, x: f32) {
        let Some(p) = self.panel.as_ref() else { return };
        if self.m.qpage == QPage::Sound {
            let Some(tr) = p.sliders.get(i).copied() else { return };
            let v = (((x - tr.x) / tr.w).clamp(0.0, 1.0) * 100.0).round() as u32;
            if i == 0 {
                self.m.status.muted &= v <= self.m.status.volume;
                self.m.status.volume = v;
                set_level(None, Some(v));
            } else if let Some(ss) = self.m.qdata.sessions.get_mut(i - 1) {
                ss.muted &= v <= ss.volume;
                ss.volume = v;
                mix(ss.pid, v, ss.muted);
            }
            self.paint_panel();
            return;
        }
        let idx = if self.m.status.brightness.is_some() { i } else { 0 };
        let Some(tr) = p.sliders.get(idx) else { return };
        let v = (((x - tr.x) / tr.w).clamp(0.0, 1.0) * 100.0).round() as u32;
        if i == 0 && self.m.status.brightness.is_some() {
            self.m.status.brightness = Some(v);
            set_level(Some(v), None);
        } else {
            self.m.status.muted &= v <= self.m.status.volume;
            self.m.status.volume = v;
            set_level(None, Some(v));
        }
        self.paint_panel();
    }
    /// Screen rect `(left, top, right, bottom)` for a tray icon (used by Shell_NotifyIconGetRect and v4 click anchoring).
    fn tray_icon_screen_rect(&self, owner: isize, uid: u32, guid: Option<windows::core::GUID>) -> Option<(i32, i32, i32, i32)> {
        let idx = self.m.tray.iter().position(|t| match (guid, t.guid) {
            (Some(a), Some(b)) => a == b,
            _ => t.owner == owner && t.uid == uid,
        });
        // 1. If the tray overflow popup is currently open and shows this icon, return its exact popup cell rect.
        if let (Some(idx), Some(p)) = (idx, self.panel.as_ref().filter(|p| p.kind == PanelKind::Tray)) {
            if let Some((r, _)) = p.hits.iter().find(|(_, h)| *h == Hit::Dock(idx)) {
                if let Some(b) = self.bars.get(p.bar) {
                    let (mx, my) = (b.mon.rect.left, b.mon.rect.top);
                    return Some((mx + r.x.round() as i32, my + r.y.round() as i32, mx + r.r().round() as i32, my + r.b().round() as i32));
                }
            }
        }
        // 2. If pinned onto a bar, return the pinned cell rect on the primary (or first) bar that has it.
        if let Some(idx) = idx {
            for b in &self.bars {
                if let Some((r, _)) = b.lay.hits.iter().find(|(_, h)| *h == Hit::TrayPinned(idx)) {
                    return Some((b.origin.0 + r.x.round() as i32, b.origin.1 + r.y.round() as i32, b.origin.0 + r.r().round() as i32, b.origin.1 + r.b().round() as i32));
                }
            }
        }
        // 3. Fallback: the tray chevron button on the primary/first bar.
        let b = self.bars.iter().find(|b| b.mon.primary).or_else(|| self.bars.first())?;
        let r = b.lay.hits.iter().find(|(_, h)| *h == Hit::Tray).map(|(r, _)| *r).unwrap_or(b.lay.rest[STATUS]);
        Some((b.origin.0 + r.x.round() as i32, b.origin.1 + r.y.round() as i32, b.origin.0 + r.r().round() as i32, b.origin.1 + r.b().round() as i32))
    }

    fn tray_click_point(&self, owner: isize, uid: u32, guid: Option<windows::core::GUID>) -> (i32, i32) {
        if let Some((l, t, r, b)) = self.tray_icon_screen_rect(owner, uid, guid) {
            return ((l + r) / 2, (t + b) / 2);
        }
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        (pt.x, pt.y)
    }
}

/// Where an icon of the tray is on the screen, asked from the tray host's thread: the question and the answer lie in
/// a slot (never a pointer: a slow bar gives up after 200 ms, and its late answer must not write anywhere).
type TrayRectAsk = (isize, u32, Option<windows::core::GUID>);
static TRAY_RECT: Mutex<(Option<TrayRectAsk>, Option<(i32, i32, i32, i32)>)> = Mutex::new((None, None));

fn ask_tray_rect(owner: isize, uid: u32, guid: Option<windows::core::GUID>) -> Option<(i32, i32, i32, i32)> {
    *TRAY_RECT.lock().ok()? = (Some((owner, uid, guid)), None);
    let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
    let mut r = 0usize;
    unsafe { SendMessageTimeoutW(h, WM_TRAY_RECT, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut r)) };
    TRAY_RECT.lock().ok()?.1.take()
}

/// Ctrl and Shift held now. The self-test can hold them too (posted keys never change the key state).
fn key_mods() -> (bool, bool) {
    let t = TEST_MODS.load(Ordering::SeqCst);
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) < 0 || t & 1 != 0, GetKeyState(VK_SHIFT.0 as i32) < 0 || t & 2 != 0) }
}
static TEST_MODS: AtomicU8 = AtomicU8::new(0);

/// A typed character in a text box: Backspace (Ctrl+Backspace comes as DEL), or a letter as far as `max` UTF-16
/// units allow. Returns whether the text changed.
fn field_char(f: &mut Field, c: char, max: usize) -> bool {
    let before = f.text.clone();
    match c {
        '\u{8}' => {
            f.key(0x08, false, false);
        }
        '\u{7f}' => {
            f.key(0x08, true, false);
        }
        c if !c.is_control() => {
            f.type_in(&c.to_string(), max);
        }
        _ => return false,
    }
    f.text != before
}

/// An editing key in a text box (field.rs holds the EDIT control's rules): the caret keys with Shift and Ctrl,
/// Delete, Ctrl+Delete, Ctrl+A, Ctrl+Z and the clipboard (Ctrl+C / X / V, Ctrl+Insert, Shift+Insert, Shift+Delete).
/// A secret box never gives its text out. A paste takes the first line, as a one-line EDIT does. None when it is
/// not an editing key; else whether the text changed.
fn field_key(f: &mut Field, k: VIRTUAL_KEY, ctrl: bool, shift: bool, max: usize, secret: bool) -> Option<bool> {
    let before = f.text.clone();
    let copy = ctrl && !shift && (k == VK_C || k == VK_INSERT);
    let cut = (ctrl && !shift && k == VK_X) || (shift && !ctrl && k == VK_DELETE && f.has_sel());
    let paste = (ctrl && !shift && k == VK_V) || (shift && !ctrl && k == VK_INSERT);
    if copy || cut {
        if secret || !f.has_sel() {
            return Some(false);
        }
        set_clipboard_text(&f.selected());
        if cut {
            f.delete_sel();
        }
    } else if paste {
        let t = clipboard_text();
        let line = t.split(['\r', '\n']).next().unwrap_or_default();
        f.type_in(line, max);
    } else if !f.key(k.0, ctrl, shift) {
        return None;
    }
    Some(f.text != before)
}

/// Put text on the clipboard (Ctrl+C / Ctrl+X in a text box).
fn set_clipboard_text(s: &str) {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let w: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(g);
                // CF_UNICODETEXT = 13; the clipboard owns the memory from here
                if SetClipboardData(13, Some(HANDLE(g.0))).is_err() {
                    let _ = GlobalFree(Some(g));
                }
            }
        }
        let _ = CloseClipboard();
    }
}

/// The clipboard's text (empty when there is none).
fn clipboard_text() -> String {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        if OpenClipboard(None).is_err() {
            return String::new();
        }
        let mut out = String::new();
        // CF_UNICODETEXT = 13
        if let Ok(h) = GetClipboardData(13) {
            let g = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 && n < 4096 {
                    n += 1;
                }
                out = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// Show a file or program in File Explorer, selected.
fn reveal(path: &str) {
    if path.is_empty() {
        return;
    }
    let args = util::wide(&format!("/select,\"{path}\""));
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, windows::core::w!("open"), windows::core::w!("explorer.exe"), PCWSTR(args.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Back to the Quick Settings tiles.
fn m_reset_qpage(m: &mut Model) {
    m.qpage = QPage::None;
    m.qscroll = 0.0;
    let project = m.qdata.project.take();
    m.qdata = QData { project, ..Default::default() };
    m.qopen = None;
    m.qbusy = None;
    m.qmsg = None;
    m.qpass.clear();
    m.qssid.clear();
    match m.edit.as_ref().map(|e| e.0) {
        Some(EditField::WifiPass | EditField::WifiSsid) => m.edit = None,
        // leaving the AI page keeps what was typed
        Some(EditField::AiPrompt) => {
            if let Some((_, f)) = m.edit.take() {
                m.ai_prompt = f.text;
            }
        }
        _ => {}
    }
}

fn shell_open(target: &str) {
    if target.is_empty() {
        return;
    }
    shell_bg("open", util::wide(target));
}

/// End task, like Windows: end each process that owns these windows. A Store app's window is found by its own
/// process (its frame belongs to ApplicationFrameHost, which every Store app shares). A plain close instead for:
/// Windows' own shell processes, this bar, a process that also has windows of another app (a browser behind a
/// web app), and a process we may not end (an admin app).
fn end_task(wins: &[isize], all: &[rtbcore::winlist::WinInfo]) {
    use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    const SHELL: [&str; 11] = ["explorer.exe", "applicationframehost.exe", "dwm.exe", "svchost.exe", "sihost.exe", "csrss.exe", "winlogon.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe", "searchhost.exe", "textinputhost.exe"];
    let mut done: Vec<u32> = vec![];
    for &hw in wins {
        let hwnd = HWND(hw as *mut _);
        let pid = match all.iter().find(|w| w.hwnd == hw).map(|w| w.pid).filter(|p| *p != 0) {
            Some(p) => p,
            None => {
                let mut pid = 0u32;
                unsafe {
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                }
                pid
            }
        };
        if pid != 0 && done.contains(&pid) {
            continue;
        }
        let exe = util::process_path(pid).to_lowercase();
        let name = exe.rsplit('\\').next().unwrap_or("").to_string();
        let shared = all.iter().any(|w| w.pid == pid && !wins.contains(&w.hwnd));
        let ended = pid != 0
            && pid != unsafe { GetCurrentProcessId() }
            && !SHELL.contains(&name.as_str())
            && !shared
            && unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }.is_ok_and(|h| unsafe {
                let ok = TerminateProcess(h, 1).is_ok();
                let _ = CloseHandle(h);
                ok
            });
        if ended {
            done.push(pid);
        } else {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// ShellExecute on a worker thread: a UAC prompt ("runas") or a slow handler waits there, not in the bar.
fn shell_bg(verb: &'static str, target: Vec<u16>) {
    std::thread::spawn(move || {
        let _c = util::Com::init();
        let v = util::wide(verb);
        // a program by its path (a portable app pinned by its exe) starts in its own folder, like from Explorer
        let t = String::from_utf16_lossy(&target[..target.iter().position(|&c| c == 0).unwrap_or(target.len())]);
        let dir = if t.to_lowercase().ends_with(".exe") { std::path::Path::new(&t).parent().map(|d| util::wide(&d.to_string_lossy())) } else { None };
        unsafe {
            windows::Win32::UI::Shell::ShellExecuteW(None, PCWSTR(v.as_ptr()), PCWSTR(target.as_ptr()), PCWSTR::null(), dir.as_ref().map(|d| PCWSTR(d.as_ptr())).unwrap_or(PCWSTR::null()), SW_SHOWNORMAL);
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------
// window procedures

fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Win11: ask DWM for rounded corners on a popup (the acrylic is clipped by the window's own shape).
fn round_corners(h: HWND) {
    use windows::Win32::Graphics::Dwm::*;
    let pref = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as *const _, 4);
    }
}

/// Mouse point in a panel window -> monitor coordinates (the panel draws in monitor coordinates).
/// Is the thing under the pointer a text box (the I-beam shows there)? A group's or folder's name is one only while
/// it is being typed.
fn is_text_hit(hit: Option<Hit>) -> bool {
    matches!(hit, Some(Hit::QAiField | Hit::QField(_)))
}

fn panel_xy(a: &App, lp: LPARAM) -> (f32, f32) {
    let (x, y) = lparam_xy(lp);
    let (ox, oy) = a.panel.as_ref().map(|p| (p.rect.x, p.rect.y)).unwrap_or((0.0, 0.0));
    (x + ox, y + oy)
}

fn lparam_xy(lp: LPARAM) -> (f32, f32) {
    ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32)
}

/// The magnifier window never takes the pointer: it goes to the island under it.
unsafe extern "system" fn mag_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_NCHITTEST {
        return LRESULT(-1); // HTTRANSPARENT
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

unsafe extern "system" fn bar_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // the tools' own messages of the main window (clipboard, their timers, the login codes)
    if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) {
        if let Some(r) = pops::main_msg(m, wp) {
            return r;
        }
        if m == WM_WINKEY && pops::key(wp.0, lp.0 as usize) {
            return LRESULT(0);
        }
    }
    // the pointer meets things where the compositor has them by now
    if (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&m) {
        with_app(|a| a.stage_catch_up());
    }
    let handled = match m {
        WM_KILLFOCUS => with_app(|a| {
            if a.m.bar_focus.is_some() {
                a.unfocus_bar();
            }
        })
        .is_some(),
        WM_KEYDOWN | WM_SYSKEYDOWN if with_app(|a| a.m.bar_focus.is_some()).unwrap_or(false) => with_app(|a| {
            let Some((bi, cur)) = a.m.bar_focus else { return };
            let k = VIRTUAL_KEY(wp.0 as u16);
            let (_, shift) = key_mods();
            match k {
                VK_ESCAPE => {
                    a.unfocus_bar();
                    a.give_focus_back();
                }
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                    let delta = if matches!(k, VK_LEFT | VK_UP) { -1 } else { 1 };
                    if let Some(b) = a.bars.get(bi) {
                        if let Some(next) = crate::kbnav::step_bar(&b.lay, Some(cur), delta, None) {
                            a.m.bar_focus = Some((bi, next));
                            if let Some(isl) = hit_island(&next) {
                                a.reveal(bi, isl);
                            }
                            a.fold_check();
                            start_anim();
                            a.paint_bar(bi);
                        }
                    }
                }
                VK_TAB => {
                    let delta = if shift { -1 } else { 1 };
                    if let Some(b) = a.bars.get(bi) {
                        if let Some(next) = crate::kbnav::step_bar(&b.lay, Some(cur), delta, None) {
                            a.m.bar_focus = Some((bi, next));
                            if let Some(isl) = hit_island(&next) {
                                a.reveal(bi, isl);
                            }
                            a.fold_check();
                            start_anim();
                            a.paint_bar(bi);
                        }
                    }
                }
                VK_RETURN | VK_SPACE => a.activate_bar_hit(bi, cur),
                VK_APPS | VK_F10 if k == VK_APPS || shift => a.context_bar_hit(bi, cur),
                _ => {}
            }
        })
        .is_some(),
        // a pinned app can be dragged to a new place (like Windows)
        WM_LBUTTONDOWN => with_app(|a| {
            a.tray_dbl = false;
            let (x, y) = lparam_xy(lp);
            let Some((i, ox, oy)) = a.bar_of(h) else { return };
            if let Some(Hit::Dock(d)) = a.bars[i].lay.hit(x + ox, y + oy) {
                if let Some(item) = a.bars[i].dock.get(d).cloned() {
                    let along = a.bars[i].lay.along(APPS, x + ox, y + oy);
                    if item.pinned {
                        if let Some(id) = item.app_id {
                            dnd::reset();
                            a.drag_pin = Some((i, id, along, false));
                            unsafe {
                                SetCapture(h);
                            }
                            return;
                        }
                    } else {
                        a.drag_run = Some((i, item.key, along, false));
                        unsafe {
                            SetCapture(h);
                        }
                        return;
                    }
                }
            }
            if let Some(Hit::TrayPinned(idx)) = a.bars[i].lay.hit(x + ox, y + oy) {
                if let Some(ic) = a.m.tray.get(idx) {
                    a.drag_tray = Some(crate::trayui::TrayDrag { bar: i, key: ic.stable_key(), start: (x + ox, y + oy), moved: false, in_popup: false });
                    unsafe {
                        SetCapture(h);
                    }
                    return;
                }
            }
            // an island can be carried anywhere on the screen (Sajjad 2026-11-29); it starts after a few pixels,
            // a plain click stays a click
            if !a.m.cfg.full {
                let (px, py) = (x + ox, y + oy);
                if let Some(k) = [LEFT, APPS, STATUS].into_iter().find(|&k| !a.bars[i].lay.handle[k] && a.bars[i].lay.rest[k].has(px, py)) {
                    let r = a.bars[i].lay.rest[k];
                    a.drag_isl = Some((i, k, (px, py), (px - r.x, py - r.y), false));
                    unsafe {
                        SetCapture(h);
                    }
                }
            }
        })
        .is_some(),
        WM_CAPTURECHANGED => with_app(|a| {
            if let Some((_, _, _, _, moved)) = a.drag_isl.take() {
                if moved {
                    a.m.cfg.save();
                    a.reserve_strip();
                    a.fill_sync();
                    a.fold_check();
                    a.paint_all();
                }
            }
            if let Some((_, _, _, moved)) = a.drag_pin.take() {
                a.m.ddrag = None;
                if moved {
                    a.m.cfg.save();
                    a.paint_all();
                }
            }
            if let Some((_, _, _, moved)) = a.drag_run.take() {
                a.m.ddrag = None;
                if moved {
                    a.paint_all();
                }
            }
            a.drop_tray();
        })
        .is_some(),
        WM_MOUSEMOVE if with_app(|a| a.drag_tray.as_ref().is_some_and(|d| !d.in_popup)).unwrap_or(false) => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            let Some((i, ox, oy)) = a.bar_of(h) else { return };
            let (px, py) = (x + ox, y + oy);
            let Some(mut d) = a.drag_tray.clone() else { return };
            if d.bar != i {
                return;
            }
            let s = a.bars[i].mon.scale();
            if !d.moved && (px - d.start.0).abs().max((py - d.start.1).abs()) < 6.0 * s {
                return;
            }
            if !d.moved {
                a.close_panel();
                d.moved = true;
            }
            a.carry_tray(&d);
            a.drag_tray = Some(d);
        })
        .is_some(),
        WM_MOUSEMOVE if with_app(|a| a.drag_isl.is_some()).unwrap_or(false) => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            let Some((i, k, p0, grab, moved)) = a.drag_isl else { return };
            let Some((bi, ox, oy)) = a.bar_of(h) else { return };
            if bi != i {
                return;
            }
            let (px, py) = (x + ox, y + oy);
            let s = a.bars[i].mon.scale();
            if !moved && (px - p0.0).abs().max((py - p0.1).abs()) < 10.0 * s {
                return;
            }
            if !moved {
                a.close_panel();
                a.bars[i].preview_wait = None;
            }
            a.drag_isl = Some((i, k, p0, grab, true));
            let (w, hh) = (a.bars[i].size.0 as f32, a.bars[i].size.1 as f32);
            // it goes to the screen edge nearest the pointer and touches it: upright at the left and right edges,
            // a row at the top and bottom (Sajjad 2026-11-30). The islands' strip is the whole screen (build_bars)
            let (edge, mut at) = crate::model::snap_to_edge(px, py, w, hh);
            // along an edge of the same kind as where it started, the point that holds it stays under the pointer
            let was = a.bars[i].lay.edge[k];
            if was.vertical() == edge.vertical() {
                let r = a.bars[i].lay.rest[k];
                let g = if grab.0.is_finite() { grab } else { (r.w / 2.0, r.h / 2.0) };
                let (c, len) = if edge.vertical() { (py - g.1 + r.h / 2.0, hh) } else { (px - g.0 + r.w / 2.0, w) };
                at = (c / len).clamp(0.0, 1.0);
                if ((at - 0.5) * len).abs() < 12.0 * s {
                    at = 0.5;
                }
            }
            a.m.cfg.isl_pos[k] = Some((edge, at));
            if edge != was {
                // a new shape: the pointer holds it at its middle from now on
                a.drag_isl = Some((i, k, p0, (f32::NAN, f32::NAN), true));
            }
            a.paint_bar(i);
        })
        .is_some(),
        WM_MOUSEMOVE if with_app(|a| a.drag_run.is_some()).unwrap_or(false) => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            let Some((i, ox, oy)) = a.bar_of(h) else { return };
            let (x, y) = (x + ox, y + oy);
            let Some((bi, key, x0, moved)) = a.drag_run.clone() else { return };
            if bi != i {
                return;
            }
            let av = a.bars[i].lay.edge[APPS].vertical();
            let along = if av { y } else { x };
            if !moved && (along - x0).abs() < 8.0 {
                return;
            }
            a.drag_run = Some((bi, key.clone(), x0, true));
            if !moved {
                a.close_panel();
            }
            a.bars[i].preview_wait = None;
            a.m.ddrag = Some((key.clone(), along, false));
            {
                let b = &mut a.bars[i];
                if b.mag.1 > 0.0 {
                    b.mag = (ease_val(&b.mag, MAG_S).0, 0.0, std::time::Instant::now());
                    b.moving = true;
                }
            }
            start_anim();
            let lay_hits = a.bars[i].lay.hits.clone();
            let over = lay_hits
                .iter()
                .find(|(r, hh)| matches!(hh, Hit::Dock(_)) && if av { y >= r.y && y < r.b() && x >= r.x - 20.0 && x < r.r() + 20.0 } else { x >= r.x && x < r.r() && y >= r.y - 20.0 && y < r.b() + 20.0 })
                .and_then(|(_, hh)| if let Hit::Dock(k) = hh { Some(*k) } else { None });
            if let Some(target_key) = over.and_then(|k| a.bars[i].dock.get(k)).filter(|d| !d.pinned).map(|d| d.key.clone()) {
                let dock_snap = a.bars[i].dock.clone();
                dnd::move_run_item(&dock_snap, &mut a.m.run_order, &key, &target_key);
            }
            a.paint_bar(i);
        })
        .is_some(),
        WM_MOUSEMOVE if with_app(|a| a.drag_pin.is_some()).unwrap_or(false) => {
            let r = with_app(|a| {
            let (x, y) = lparam_xy(lp);
            let Some((i, ox, oy)) = a.bar_of(h) else { return };
            let (x, y) = (x + ox, y + oy);
            let Some((bi, id, x0, moved)) = a.drag_pin.clone() else { return };
            if bi != i {
                return;
            }
            // along the island, and across it from its middle
            let isl_r = a.bars[i].lay.apps_isl;
            let av = a.bars[i].lay.edge[APPS].vertical();
            let (along, across) = if av { (y, (x - isl_r.cx()).abs()) } else { (x, (y - isl_r.cy()).abs()) };
            if !moved && (along - x0).abs() < 8.0 && across < 16.0 * a.bars[i].mon.scale() {
                return;
            }
            a.drag_pin = Some((bi, id.clone(), x0, true));
            if !moved {
                a.close_panel();
            }
            a.bars[i].preview_wait = None;
            // off the island: a real drag carries it on (to the desktop, a folder, or back), see dnd.rs
            if a.dnd_left(i, &id, x, y) {
                return;
            }
            // carried along the bar; well above it, dropping unpins (Sajjad 2026-11-28: drag in, out, around)
            let s = a.bars[i].mon.scale();
            let off = a.bars[i].lay.off_apps(x, y, crate::model::PULL_AWAY * s);
            a.m.ddrag = Some((id.clone(), along, off));
            // the magnifier steps aside while an icon is carried
            {
                let b = &mut a.bars[i];
                if b.mag.1 > 0.0 {
                    b.mag = (ease_val(&b.mag, MAG_S).0, 0.0, std::time::Instant::now());
                    b.moving = true;
                }
            }
            start_anim();
            if off {
                a.paint_bar(i);
                return;
            }
            // the pinned tile under the pointer gives the new place
            let lay_hits = a.bars[i].lay.hits.clone();
            let over = lay_hits.iter().find(|(r, h)| matches!(h, Hit::Dock(_)) && if av { y >= r.y && y < r.b() && x >= r.x - 20.0 && x < r.r() + 20.0 } else { x >= r.x && x < r.r() && y >= r.y - 20.0 && y < r.b() + 20.0 }).and_then(|(_, h)| if let Hit::Dock(k) = h { Some(*k) } else { None });
            if let Some(target) = over.and_then(|k| a.bars[i].dock.get(k)).filter(|x| x.pinned).and_then(|x| x.app_id.clone()) {
                let pins = &mut a.m.cfg.pins;
                if let (Some(from), Some(to)) = (pins.iter().position(|p| *p == id), pins.iter().position(|p| *p == target)) {
                    if from != to {
                        let v = pins.remove(from);
                        pins.insert(to, v);
                    }
                }
            }
            a.paint_bar(i);
            })
            .is_some();
            // the real drag runs its own message loop until the drop: only with the app free again
            dnd::drag_out(h);
            r
        }
        WM_MOUSEMOVE => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            if let Some((i, ox, oy)) = a.bar_of(h) {
                let (x, y) = (x + ox, y + oy);
                a.stage_gleam(i, Some((x, y)));
                let hit = a.bars[i].lay.hit(x, y);
                let mut repaint = false;
                let now = std::time::Instant::now();
                if a.m.cfg.magnify {
                    let b = &mut a.bars[i];
                    let over = b.lay.apps_isl.has(x, y);
                    if over {
                        b.mag_x = b.lay.along(APPS, x, y);
                        if b.mag.1 < 1.0 {
                            b.mag = (ease_val(&b.mag, MAG_S).0, 1.0, now);
                            b.moving = true;
                            start_anim();
                        }
                        repaint = true;
                    } else if b.mag.1 > 0.0 {
                        b.mag = (ease_val(&b.mag, MAG_S).0, 0.0, now);
                        b.moving = true;
                        start_anim();
                    }
                }
                // an island away (or on its way): the pointer at its handle brings it back
                for k in 0..3 {
                    if a.bars[i].fold[k].1 < 1.0 && a.bars[i].lay.isl(k).has(x, y) {
                        a.reveal(i, k);
                    }
                }
                if repaint && !a.stage_follow(i) && hit == a.bars[i].hover {
                    a.bars[i].moving = true;
                    start_anim();
                }
                if hit != a.bars[i].hover {
                    let old = a.bars[i].hover;
                    let rect_of = |b: &Bar, h: Option<Hit>| h.and_then(|h| b.lay.hits.iter().find(|(_, x)| *x == h).map(|(r, _)| *r));
                    // the plate glides from one app tile to the next (the magnifier moves the tiles itself)
                    if let (Some(Hit::Dock(_)), Some(Hit::Dock(_)), false) = (old, hit, a.m.cfg.magnify) {
                        let from = a.m.hover_glide.or_else(|| rect_of(&a.bars[i], old));
                        if let (Some(f), Some(t)) = (from, rect_of(&a.bars[i], hit)) {
                            a.bars[i].glide = Some((f, t, std::time::Instant::now()));
                            start_anim();
                        }
                    }
                    a.bars[i].hover = hit;
                    // drawn on the next screen frame, once (not here and again on the frame)
                    a.bars[i].moving = true;
                    start_anim();
                    // tooltips: after 600 ms of rest; at once while one is showing (like Windows)
                    let tip_open = matches!(a.kind(), Some(PanelKind::Tip(_)));
                    let tippable = hit.is_some_and(|hh| tip_text(&a.m, hh, &a.bars[i].dock).is_some());
                    a.tip_wait = None;
                    let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                    unsafe {
                        let _ = KillTimer(Some(main), T_TIP);
                    }
                    if tip_open {
                        if let (true, Some(hh)) = (tippable, hit) {
                            // the open tooltip moves to the new tile and takes its text: no new window per tile
                            // (making one cost a frame while the pointer ran along the magnified icons)
                            match a.panel.as_mut().filter(|p| matches!(p.kind, PanelKind::Tip(_)) && p.bar == i) {
                                Some(p) => {
                                    p.kind = PanelKind::Tip(hh);
                                    a.paint_panel();
                                }
                                None => a.open_panel(PanelKind::Tip(hh), i),
                            }
                        } else {
                            a.close_panel();
                        }
                    } else if tippable && a.panel.is_none() {
                        a.tip_wait = hit.map(|hh| (i, hh));
                        unsafe {
                            SetTimer(Some(main), T_TIP, 600, None);
                        }
                    }
                    // window previews: after 350 ms on an app with windows; at once while a preview is open
                    match hit {
                        Some(Hit::Dock(d)) if a.bars[i].dock.get(d).is_some_and(|x| !x.windows.is_empty()) => {
                            let showing = a.panel.as_ref().is_some_and(|p| matches!(p.kind, PanelKind::Preview(_)));
                            if showing {
                                a.open_panel(PanelKind::Preview(d), i);
                            } else if a.panel.is_none() {
                                a.bars[i].preview_wait = Some(d);
                                let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                                unsafe {
                                    SetTimer(Some(main), T_PREVIEW, 350, None);
                                }
                            }
                        }
                        _ => a.bars[i].preview_wait = None,
                    }
                }
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                // (a test's pointer is not really there: Windows would say at once that it left)
                if motion::tracing().is_none() {
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                }
            }
        })
        .is_some(),
        WM_MOUSELEAVE => with_app(|a| {
            a.tip_wait = None;
            if matches!(a.kind(), Some(PanelKind::Tip(_))) {
                a.close_panel();
            }
            if let Some((i, _, _)) = a.bar_of(h) {
                // the magnifier shrinks back when the pointer leaves the island
                let b = &mut a.bars[i];
                if b.mag.1 > 0.0 {
                    b.mag = (ease_val(&b.mag, MAG_S).0, 0.0, std::time::Instant::now());
                    b.moving = true;
                    start_anim();
                }
                a.stage_gleam(i, None);
                // the hover plate never stays behind on a tile
                a.bars[i].hover = None;
                a.bars[i].glide = None;
                a.m.hover_glide = None;
                a.paint_bar(i);
            }
        })
        .is_some(),
        WM_LBUTTONUP | WM_MBUTTONUP => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            a.tip_wait = None;
            if matches!(a.kind(), Some(PanelKind::Tip(_))) {
                a.close_panel();
            }
            if m == WM_LBUTTONUP {
                if let Some((_, _, _, _, moved)) = a.drag_isl.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if moved {
                        // let go: it stays there from now on (saved), no click
                        a.m.cfg.save();
                        a.reserve_strip();
                        a.fill_sync();
                        a.fold_check();
                        a.paint_all();
                        return;
                    }
                }
                if let Some((_, _, _, moved)) = a.drag_run.take() {
                    a.m.ddrag = None;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if moved {
                        a.paint_all();
                        return;
                    }
                }
                if let Some((_, _, _, moved)) = a.drag_pin.take() {
                    let carried = a.m.ddrag.take();
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if moved {
                        // dropped: the new order is kept (above the bar: unpinned); no click
                        if let Some((id, _, true)) = carried {
                            a.m.cfg.pins.retain(|p| *p != id);
                        }
                        a.m.cfg.pins_set = true;
                        a.m.cfg.save();
                        a.paint_all();
                        return;
                    }
                }
                if a.drag_tray.is_some() {
                    let moved = a.drop_tray();
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if moved {
                        return;
                    }
                }
            }
            let tray_dbl = m == WM_LBUTTONUP && std::mem::take(&mut a.tray_dbl);
            let Some((i, ox, oy)) = a.bar_of(h) else { return };
            let Some(hit) = a.bars[i].lay.hit(x + ox, y + oy) else { return };
            let open = a.panel.as_ref().map(|p| (p.kind, p.bar));
            // a click on anything else of the bar is a click outside the Start menu
            if !matches!(hit, Hit::Start | Hit::Search) && crate::startmenu::is_open() {
                crate::startmenu::close();
            }
            match hit {
                Hit::Start => a.toggle_menu(i, false),
                Hit::Search => a.search_menu(i, false),
                Hit::Dock(d) => {
                    let page_open = a.panel.as_ref().is_some_and(|p| !matches!(p.kind, PanelKind::Preview(_)));
                    a.close_panel();
                    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                    if m == WM_LBUTTONUP && shift && ctrl {
                        // Ctrl+Shift+click: run as administrator (as Windows does)
                        a.run_dock_admin(i, d);
                    } else if m == WM_MBUTTONUP || shift {
                        // middle click or Shift+click: a new window
                        if let Some(id) = a.bars[i].dock.get(d).and_then(|x| x.app_id.clone()) {
                            launch_bg(&id);
                        }
                    } else {
                        a.activate_item(i, d, page_open);
                    }
                }
                Hit::DockOverflow => {
                    if open == Some((PanelKind::DockOverflow, i)) {
                        a.close_panel();
                    } else {
                        a.open_panel(PanelKind::DockOverflow, i);
                    }
                }
                Hit::Quick => {
                    if open == Some((PanelKind::Quick, i)) {
                        a.close_panel();
                    } else {
                        a.open_panel(PanelKind::Quick, i);
                    }
                }
                Hit::Tray => {
                    if open == Some((PanelKind::Tray, i)) {
                        a.close_panel();
                    } else {
                        a.open_panel(PanelKind::Tray, i);
                    }
                }
                Hit::TrayPinned(_) if tray_dbl => {}
                Hit::TrayPinned(idx) => {
                    a.close_panel();
                    if let Some(ic) = a.m.tray.get(idx).cloned() {
                        let (cx, cy) = a.tray_click_point(ic.owner, ic.uid, ic.guid);
                        let how = if m == WM_MBUTTONUP { tray::Click::Middle } else { tray::Click::Left };
                        let _ = tray::click(ic.owner, ic.uid, how, cx, cy);
                    }
                }
                Hit::QSettings => {
                    // a toggle, like the other buttons on the bar
                    a.settings_menu(i, None);
                }
                Hit::Lang => {
                    // Sajjad: no list; a click switches the app in front to the next language at once
                    let front = a.app_front();
                    let list = settings::keyboard_layouts();
                    if front != 0 && list.len() > 1 {
                        let cur = list.iter().position(|(h, _, _)| *h == a.m.kb_hkl).or_else(|| list.iter().position(|(_, l, _)| settings::lang_mark(*l) == a.m.status.kb_mark)).unwrap_or(0);
                        let (hkl, lang, _) = list[(cur + 1) % list.len()].clone();
                        let _ = settings::set_keyboard_layout(front, hkl, Mode::Apply);
                        a.set_mark(settings::lang_mark(lang), hkl);
                    }
                }
                Hit::Clock => {
                    if open == Some((PanelKind::Calendar, i)) {
                        a.close_panel();
                    } else {
                        a.open_calendar(i);
                    }
                }
                Hit::Sign(k) => a.sign_click(k, i),
                Hit::Notifs => a.open_notifs(),
                Hit::ShowDesktop => {
                    a.close_panel();
                    a.show_desk.toggle(&a.m.windows);
                }
                Hit::Meter => {
                    // a toggle: the task manager opens, and a second click closes it
                    if let Some(app) = a.m.apps.iter().find(|x| x.name == "Rust Task Manager").cloned() {
                        let fg = unsafe { GetForegroundWindow() }.0 as isize;
                        let open: Vec<isize> = crate::model::dock(std::slice::from_ref(&app.id), &a.m.apps, &a.m.windows, fg, None)
                            .into_iter()
                            .filter(|d| d.app_id.as_deref() == Some(app.id.as_str()))
                            .flat_map(|d| d.windows)
                            .collect();
                        if open.is_empty() {
                            launch_bg(&app.id);
                        } else {
                            for h in open {
                                unsafe {
                                    let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                                }
                            }
                        }
                    } else {
                        // no Rust Task Manager: Windows' own (the tooltip promises a task manager)
                        shell_open("taskmgr.exe");
                    }
                }
                Hit::Workspace(w) => {
                    a.close_panel();
                    a.switch_ws(w);
                }
                Hit::Desk(d) => {
                    // the plate moves at once; Windows follows (Ctrl+Win+arrows on a worker)
                    a.close_panel();
                    if d != a.m.vdesk_cur {
                        a.m.vdesk_cur = d;
                        a.paint_all();
                        std::thread::spawn(move || {
                            let _ = rtbcore::vdesk::switch_to(d, Mode::Apply);
                        });
                    }
                }
                Hit::DeskAdd => {
                    a.close_panel();
                    std::thread::spawn(|| {
                        let _ = rtbcore::vdesk::create(Mode::Apply);
                    });
                }
                Hit::WsAdd => {
                    let w = a.m.ws.add();
                    a.m.cfg.workspaces = a.m.ws.names();
                    a.m.cfg.save();
                    a.switch_ws(w);
                }
                Hit::Activity(k) => {
                    let name = a.m.activities.get(k).map(|x| x.name.clone());
                    if let (Some(n), Ok(mut acts)) = (name, a.acts.lock()) {
                        acts.handle(&serde_json::json!({"cmd": "dismiss", "name": n}));
                    }
                }
                _ => {}
            }
        })
        .is_some(),
        WM_MOUSEWHEEL => with_app(|a| {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut pt = POINT { x: lparam_xy(lp).0 as i32, y: lparam_xy(lp).1 as i32 };
            unsafe {
                let _ = ScreenToClient(h, &mut pt);
            }
            if let Some((i, ox, oy)) = a.bar_of(h) {
                match a.bars[i].lay.hit(pt.x as f32 + ox, pt.y as f32 + oy) {
                    Some(Hit::Quick) => {
                        let v = (a.m.status.volume as i32 + delta.signum() * 2).clamp(0, 100) as u32;
                        a.m.status.muted &= v <= a.m.status.volume;
                        a.m.status.volume = v;
                        set_level(None, Some(v));
                        a.paint_bar(i);
                    }
                    Some(Hit::Dock(d)) => {
                        // Scroll wheel over a multi-window dock icon cycles through that app's windows
                        if let Some(wins) = a.bars[i].dock.get(d).filter(|x| x.windows.len() > 1).map(|x| x.windows.clone()) {
                            let fg = winlist::front_of(unsafe { GetForegroundWindow().0 as isize }, &a.m.windows);
                            let cur = wins.iter().position(|&w| w == fg).unwrap_or_else(|| newest_used(&wins, &a.m.windows));
                            let next = if delta < 0 { (cur + 1) % wins.len() } else { (cur + wins.len() - 1) % wins.len() };
                            let target = HWND(wins[next] as *mut _);
                            unsafe {
                                if IsIconic(target).as_bool() {
                                    let _ = ShowWindowAsync(target, SW_RESTORE);
                                }
                                force_foreground(target);
                            }
                        }
                    }
                    _ => {}
                }
            }
        })
        .is_some(),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // `rtb quit` / the Quit button: leave the message loop; run() restores the taskbar
        WM_RTB_QUIT => {
            unsafe { PostQuitMessage(0) };
            true
        }
        WM_QDATA => with_app(|a| {
            let Some((p, d, msg)) = a.q_slot.lock().ok().and_then(|mut s| s.take()) else { return };
            if p == a.m.qpage || p == QPage::Project {
                if p == a.m.qpage {
                    a.m.qdata = d;
                } else {
                    a.m.qdata.project = d.project;
                }
                if let Some((k, text, err)) = msg {
                    a.m.qbusy = None;
                    if err && a.m.qpage == QPage::Bt && text == rtbcore::bt::ERR_PIN_REQUIRED {
                        a.m.qbt_pin_for = Some(k.clone());
                        a.m.qbt_pin.clear();
                        a.m.qmsg = Some((k, "Enter pairing PIN".into(), false));
                        a.focus_edit(EditField::BtPin);
                    } else {
                        a.m.qmsg = if text.is_empty() { None } else { Some((k, text, err)) };
                        if !err && a.m.qpage == QPage::Wifi {
                            a.m.qpass.clear();
                        }
                        if !err && a.m.qpage == QPage::Bt {
                            a.m.qbt_pin.clear();
                            a.m.qbt_pin_for = None;
                        }
                    }
                }
                if a.kind() == Some(PanelKind::Quick) {
                    a.paint_panel();
                }
            }
        })
        .is_some(),
        WM_RTB_SETTINGS => with_app(|a| {
            let fg = unsafe { GetForegroundWindow() };
            let mon = monitors::of_window(fg).map(|m| m.handle);
            let bar = a.bars.iter().position(|b| Some(b.mon.handle) == mon).unwrap_or(0);
            a.settings_menu(bar, None);
        })
        .is_some(),
        // the hidden main window lies on the first screen: another screen's new scaling comes only to the islands on
        // it. A window that is just being made hears of its screen's scaling too: only a real change counts
        WM_DPICHANGED if h.0 as isize != MAIN_HWND.load(Ordering::SeqCst) => with_app(|a| {
            let now = monitors::list();
            let same = now.len() == a.bars.len() && a.bars.iter().all(|b| now.iter().any(|m| m.handle == b.mon.handle && m.dpi == b.mon.dpi && util::rect_eq(&m.rect, &b.mon.rect)));
            if !same {
                crate::startmenu::close();
                a.close_panel();
                a.request_rebuild();
            }
        })
        .is_some(),
        WM_DEVICECHANGE => {
            // DBT_DEVNODES_CHANGED, DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE: a burst of them for one stick
            if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) && matches!(wp.0, 0x7 | 0x8000 | 0x8004) {
                unsafe {
                    SetTimer(Some(h), T_USB, 900, None);
                }
            }
            return LRESULT(1);
        }
        WM_TIMER if wp.0 == T_USB => {
            unsafe {
                let _ = KillTimer(Some(h), T_USB);
            }
            read_usb();
            true
        }
        WM_TIMER if wp.0 == T_TRAY_CLOSE => with_app(|a| {
            unsafe {
                let _ = KillTimer(Some(h), T_TRAY_CLOSE);
            }
            if a.kind() == Some(PanelKind::Tray) && a.drag_tray.is_none() {
                a.close_panel();
            }
        })
        .is_some(),
        WM_TIMER if wp.0 == T_SAY => with_app(|a| {
            unsafe {
                let _ = KillTimer(Some(h), T_SAY);
            }
            if a.m.sign_say.take().is_some() && matches!(a.kind(), Some(PanelKind::Tip(Hit::Tray))) {
                a.close_panel();
            }
        })
        .is_some(),
        WM_SIGNS => with_app(|a| {
            let Some(n) = crate::signs::NEWS.lock().ok().map(|mut g| std::mem::take(&mut *g)) else { return };
            if let Some(v) = n.usb {
                // the open list of drives is of the drives that were there
                if v != a.m.usb && a.kind() == Some(PanelKind::BarMenu(BarMenu::Usb)) {
                    a.close_panel();
                }
                a.m.usb = v;
            }
            if let Some(v) = n.prints {
                a.m.prints = v;
            }
            if let Some(v) = n.unread {
                a.m.status.unread = v;
            }
            if let Some((mic, cam)) = n.inuse {
                a.m.mic = mic;
                a.m.cam = cam;
            }
            for i in 0..a.bars.len() {
                a.paint_bar(i);
            }
            if a.kind() == Some(PanelKind::Calendar) {
                a.paint_panel();
            }
            if let Some(t) = n.say {
                a.m.sign_say = Some(t);
                // never over a page that is open
                if a.panel.as_ref().is_none_or(|p| matches!(p.kind, PanelKind::Tip(_))) {
                    let bar = a.bars.iter().position(|b| b.mon.primary).unwrap_or(0);
                    a.reveal(bar, STATUS);
                    a.open_panel(PanelKind::Tip(Hit::Tray), bar);
                }
                let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                unsafe {
                    SetTimer(Some(main), T_SAY, 4500, None);
                }
            }
        })
        .is_some(),
        // the PC goes to sleep: no page stays open into it, and what was changed is on disk
        WM_POWERBROADCAST_MSG if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) && wp.0 == PBT_APMSUSPEND_CODE => with_app(|a| {
            a.close_panel();
            if let Some(c) = a.closing.take() {
                destroy_panel(c);
            }
            crate::model::flush_config();
        })
        .is_some(),
        WM_DISPLAYCHANGE | WM_DPICHANGED if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) => with_app(|a| {
            rtbcore::ddc::invalidate_cache();
            // (the Start menu would stand at the old place in the old size)
            crate::startmenu::close();
            a.close_panel();
            a.request_rebuild();
        })
        .is_some(),
        WM_POWERBROADCAST_MSG if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) && (wp.0 == PBT_APMRESUMESUSPEND_CODE || wp.0 == PBT_APMRESUMEAUTOMATIC_CODE) => with_app(|a| {
            if a.tray_on {
                tray::keep_on_top();
                a.m.tray = tray::icons();
                a.m.read_badges();
            }
            // another set of screens than before the sleep (docked or taken off the dock), or a stick pulled out
            let now = monitors::list();
            if now.len() != a.bars.len() || a.bars.iter().any(|b| !now.iter().any(|m| m.handle == b.mon.handle && m.dpi == b.mon.dpi && util::rect_eq(&m.rect, &b.mon.rect))) {
                a.request_rebuild();
            }
            rtbcore::ddc::invalidate_cache();
            a.check_maximized();
            a.fill_sync();
            a.paint_all();
            unsafe {
                SetTimer(Some(h), T_USB, 1500, None);
                SetTimer(Some(h), T_SETTING, 500, None);
            }
        })
        .is_some(),
        WM_WTSSESSION_CHANGE_MSG if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) && wp.0 == WTS_SESSION_UNLOCK_CODE => with_app(|a| {
            if a.tray_on {
                tray::keep_on_top();
                a.m.tray = tray::icons();
                a.m.read_badges();
            }
            a.check_maximized();
            a.fill_sync();
            a.paint_all();
            unsafe {
                SetTimer(Some(h), T_SETTING, 400, None);
            }
        })
        .is_some(),
        WM_QUERYENDSESSION if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) => return LRESULT(1),
        WM_ENDSESSION if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) => {
            if wp.0 != 0 {
                if !taskbar::closes_only_us(lp.0, taskbar::session_ending()) {
                    taskbar::mark_session_ending();
                }
                crate::model::flush_config();
                unsafe { PostQuitMessage(0) };
            }
            true
        }
        // every top-level window gets the broadcast: only the hidden main window acts, and the status (~115 ms)
        // is read on a worker; SPI_SETWORKAREA never changes theme/wifi/volume/brightness, so skip it
        WM_SETTINGCHANGE if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) => {
            if wp.0 != SPI_SETWORKAREA.0 as usize {
                // a theme change sends a burst: read the status once, 300 ms after the last one
                unsafe {
                    SetTimer(Some(h), T_SETTING, 300, None);
                }
            }
            true
        }
        WM_TIMER if wp.0 == T_SETTING => with_app(|a| {
            unsafe {
                let _ = KillTimer(Some(h), T_SETTING);
            }
            let _ = &a.setting_due;
            let slot = a.status_slot.clone();
            std::thread::spawn(move || {
                let _c = util::Com::init();
                let st = read_status();
                if let Ok(mut s) = slot.lock() {
                    *s = Some(st);
                }
                let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                unsafe {
                    let _ = PostMessageW(Some(h), WM_STATUS, WPARAM(0), LPARAM(0));
                }
            });
        })
        .is_some(),
        WM_TIMER if wp.0 == T_TICK => with_app(|a| a.tick()).is_some(),
        WM_TIMER if wp.0 == T_LANG => with_app(|a| a.refresh_lang()).is_some(),
        WM_TIMER if wp.0 == T_FOLD => with_app(|a| a.fold_check()).is_some(),
        WM_TIMER if wp.0 == T_FILL => with_app(|a| a.fill_sync()).is_some(),
        WM_TIMER if wp.0 == T_BEHIND => with_app(|a| a.behind_ask()).is_some(),
        WM_TIMER if wp.0 == T_TONE => with_app(|a| a.tone_step()).is_some(),
        WM_BEHIND => with_app(|a| a.behind_ready()).is_some(),
        // at sign-in Explorer may still be coming: a second window of its taskbar's class must not be there before
        // its own, it could take us for a running shell. A minute without Explorer: there is none
        WM_TIMER if wp.0 == T_ANNOUNCE && !tray::running() => {
            static SINCE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            if taskbar::explorer_here() || SINCE.get_or_init(std::time::Instant::now).elapsed().as_secs() >= 60 {
                start_tray(true);
                // no host could be made: do not ask again
                if !tray::running() {
                    unsafe {
                        let _ = KillTimer(Some(h), T_ANNOUNCE);
                    }
                }
            }
            true
        }
        WM_TIMER if wp.0 == T_ANNOUNCE => {
            unsafe {
                let _ = KillTimer(Some(h), T_ANNOUNCE);
            }
            with_app(|a| a.announce());
            true
        }
        WM_TIMER if wp.0 == T_DND_HOVER => with_app(|a| {
            unsafe {
                let _ = KillTimer(Some(h), T_DND_HOVER);
            }
            if let Some(hw) = a.m.dnd_hover_preview.take() {
                a.close_panel();
                let target = HWND(hw as *mut _);
                unsafe {
                    if IsIconic(target).as_bool() {
                        let _ = ShowWindowAsync(target, SW_RESTORE);
                    }
                    if !IsHungAppWindow(target).as_bool() {
                        force_foreground(target);
                    }
                }
                return;
            }
            if let Some((bar, d)) = a.m.dnd_hover_dock {
                if let Some(wins) = a.bars.get(bar).and_then(|b| b.dock.get(d)).map(|x| x.windows.clone()) {
                    if wins.len() == 1 {
                        let hw = HWND(wins[0] as *mut _);
                        unsafe {
                            if IsIconic(hw).as_bool() {
                                let _ = ShowWindowAsync(hw, SW_RESTORE);
                            }
                            force_foreground(hw);
                        }
                    } else if wins.len() > 1 {
                        a.open_panel(PanelKind::Preview(d), bar);
                    }
                }
            }
        })
        .is_some(),
        WM_TIMER if wp.0 == T_REBUILD => with_app(|a| {
            unsafe {
                let _ = KillTimer(Some(h), T_REBUILD);
            }
            if a.rebuild_due {
                a.rebuild_now();
            }
        })
        .is_some(),
        WM_TIMER if wp.0 == T_TIP => with_app(|a| {
            unsafe {
                let _ = KillTimer(Some(h), T_TIP);
            }
            if let Some((i, hh)) = a.tip_wait.take() {
                if a.panel.is_none() && a.bars.get(i).is_some_and(|b| b.hover == Some(hh)) {
                    if hh == Hit::Lang {
                        a.m.layouts = settings::keyboard_layouts();
                    }
                    a.open_panel(PanelKind::Tip(hh), i);
                }
            }
        })
        .is_some(),
        WM_FRAME => {
            let r = with_app(|a| {
                if !a.anim_frame() {
                    // nothing moves: the clock stops until the next motion starts
                    ANIM_ON.store(false, Ordering::SeqCst);
                }
            })
            .is_some();
            // only now: a frame that took longer than a screen frame skips a tick (a waiting frame message would
            // come before every mouse and key message and starve them)
            FRAME_PENDING.store(false, Ordering::SeqCst);
            r
        }
        WM_TIMER if wp.0 == motion::T_MOTION => with_app(|a| a.stage_settle()).is_some(),
        WM_TIMER if wp.0 == T_PREVIEW => with_app(|a| {
            unsafe {
                let _ = KillTimer(Some(h), T_PREVIEW);
            }
            for i in 0..a.bars.len() {
                if let Some(d) = a.bars[i].preview_wait.take() {
                    if a.bars[i].hover == Some(Hit::Dock(d)) && a.panel.is_none() {
                        a.open_panel(PanelKind::Preview(d), i);
                    }
                }
            }
        })
        .is_some(),
        WM_TIMER if wp.0 == T_PREVIEW_CLOSE => with_app(|a| {
            // a preview stays while the pointer is on it or on an app tile
            let Some(p) = a.panel.as_ref() else {
                unsafe {
                    let _ = KillTimer(Some(h), T_PREVIEW_CLOSE);
                }
                return;
            };
            if !matches!(p.kind, PanelKind::Preview(_)) {
                unsafe {
                    let _ = KillTimer(Some(h), T_PREVIEW_CLOSE);
                }
                return;
            }
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
            }
            let mut wr = RECT::default();
            unsafe {
                let _ = GetWindowRect(p.surf.hwnd, &mut wr);
            }
            let on_panel = pt.x >= wr.left && pt.x < wr.right && pt.y >= wr.top && pt.y < wr.bottom;
            let on_tile = a.bars.iter().any(|b| matches!(b.hover, Some(Hit::Dock(d)) if b.dock.get(d).is_some_and(|x| !x.windows.is_empty())));
            let dnd_active = a.m.dnd_hover_dock.is_some() || a.m.dnd_hover_preview.is_some();
            // one miss can be the pointer on its way across the gap between the tile and the preview
            if on_panel || on_tile || dnd_active {
                a.preview_miss = false;
            } else if std::mem::replace(&mut a.preview_miss, true) {
                a.preview_miss = false;
                a.close_panel();
                unsafe {
                    let _ = KillTimer(Some(h), T_PREVIEW_CLOSE);
                }
            }
        })
        .is_some(),
        // the second press of a quick double click: only a pinned tray icon knows double clicks, everything else on
        // the bar takes it as one more press
        WM_LBUTTONDBLCLK
            if !with_app(|a| {
                let (x, y) = lparam_xy(lp);
                a.bar_of(h).is_some_and(|(i, ox, oy)| matches!(a.bars[i].lay.hit(x + ox, y + oy), Some(Hit::TrayPinned(_))))
            })
            .unwrap_or(false) =>
        {
            return unsafe { bar_proc(h, WM_LBUTTONDOWN, wp, lp) };
        }
        WM_LBUTTONDBLCLK => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            let Some((i, ox, oy)) = a.bar_of(h) else { return };
            if let Some(Hit::TrayPinned(idx)) = a.bars[i].lay.hit(x + ox, y + oy) {
                // the release that follows is part of this double click
                a.tray_dbl = true;
                a.close_panel();
                if let Some(ic) = a.m.tray.get(idx).cloned() {
                    let (cx, cy) = a.tray_click_point(ic.owner, ic.uid, ic.guid);
                    let _ = tray::click(ic.owner, ic.uid, tray::Click::Double, cx, cy);
                }
            }
        })
        .is_some(),
        WM_RBUTTONUP => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            let Some((i, ox, oy)) = a.bar_of(h) else { return };
            match a.bars[i].lay.hit(x + ox, y + oy) {
                Some(Hit::Dock(d)) => {
                    a.open_dock_menu(d, i);
                }
                Some(Hit::Sign(k)) => a.sign_click(k, i),
                Some(Hit::Notifs) => a.open_panel(PanelKind::BarMenu(BarMenu::Clock), i),
                Some(Hit::Workspace(w) | Hit::Desk(w)) => a.open_panel(PanelKind::WsMenu(w), i),
                Some(Hit::Clock) => a.open_panel(PanelKind::BarMenu(BarMenu::Clock), i),
                Some(Hit::Start) => a.open_panel(PanelKind::BarMenu(BarMenu::Start), i),
                Some(Hit::Quick) => a.open_panel(PanelKind::BarMenu(BarMenu::Status), i),
                Some(Hit::TrayPinned(idx)) => {
                    a.close_panel();
                    if let Some(ic) = a.m.tray.get(idx).cloned() {
                        let (cx, cy) = a.tray_click_point(ic.owner, ic.uid, ic.guid);
                        let _ = tray::click(ic.owner, ic.uid, tray::Click::Right, cx, cy);
                    }
                }
                Some(Hit::Lang) => {
                    a.lang_target = a.app_front();
                    a.m.layouts = settings::keyboard_layouts();
                    a.open_panel(PanelKind::BarMenu(BarMenu::Lang), i);
                }
                // tray icons forward their own right-click; anything else: the bar's menu
                Some(Hit::Tray) => {}
                _ => {
                    a.menu_at = R::new(x + ox - 1.0, y + oy, 2.0, 2.0);
                    a.open_panel(PanelKind::BarMenu(BarMenu::Bar), i);
                }
            }
        })
        .is_some(),
        WM_TIMER if wp.0 == T_CARET => with_app(|a| {
            if a.m.edit.is_some() && a.panel.is_some() {
                a.m.caret = !a.m.caret;
                a.paint_panel();
            } else {
                unsafe {
                    let _ = KillTimer(Some(h), T_CARET);
                }
            }
        })
        .is_some(),
        WM_JUMPLIST => with_app(|a| {
            let Some((seq, secs)) = a.jump_slot.lock().ok().and_then(|mut s| s.take()) else { return };
            if seq == a.jump_seq && matches!(a.kind(), Some(PanelKind::Menu(_))) {
                a.m.jump_sections = secs;
                a.paint_panel();
                // opened with the keyboard: the ring goes to the first row again (new rows came above it)
                if a.m.panel_focus.is_some() {
                    a.focus_first_row();
                }
            }
        })
        .is_some(),
        WM_AIWALL => with_app(|a| {
            let Some(r) = a.ai_slot.lock().ok().and_then(|mut s| s.take()) else { return };
            a.m.ai = match r {
                Ok(p) => {
                    a.m.ai_last = Some(p.clone());
                    AiState::Done(p)
                }
                Err(e) => AiState::Failed(e),
            };
            if a.kind() == Some(PanelKind::Quick) {
                a.paint_panel();
            }
        })
        .is_some(),
        WM_TIMER if wp.0 == T_SELFTEST => {
            let r = with_app(|a| {
                let i = a.selftest_i;
                // the steps need the app list (read on a worker at start): up to 10 s
                if i == 0 && a.m.apps.is_empty() && a.selftest_wait < 40 {
                    a.selftest_wait += 1;
                    return;
                }
                a.selftest_i += 1;
                if !a.selftest_step(i) {
                    unsafe {
                        let _ = KillTimer(Some(h), T_SELFTEST);
                        PostQuitMessage(0);
                    }
                }
            });
            if r.is_none() {
                selftest_log("busy: the app is in use (a nested message loop?)");
            }
            true
        }
        WM_TIMER if wp.0 == T_QUIT => {
            unsafe { PostQuitMessage(0) };
            true
        }
        WM_TIMER if wp.0 == T_DNDTEST => {
            unsafe {
                let _ = KillTimer(Some(h), T_DNDTEST);
            }
            dnd::selftest();
            true
        }
        WM_STATUS => with_app(|a| {
            if let Some(mut st) = a.status_slot.lock().ok().and_then(|mut s| s.take()) {
                if LEVEL_AT.lock().ok().and_then(|g| *g).is_some_and(|t| t.elapsed().as_millis() < 1500) {
                    st.volume = a.m.status.volume;
                    st.brightness = a.m.status.brightness;
                }
                if st.light {
                    // a quick read: everything it did not read stays as the bar has it (an action's own full read
                    // may be newer than the reader's last full one)
                    let cur = &a.m.status;
                    st.quick = cur.quick.clone();
                    st.wifi_radio = cur.wifi_radio;
                    st.bt_radio = cur.bt_radio;
                    st.brightness = cur.brightness;
                    st.media = cur.media.clone();
                    st.media_all = cur.media_all.clone();
                    st.media_art = cur.media_art.clone();
                    st.mic_muted = cur.mic_muted;
                    st.vpns = cur.vpns.clone();
                    st.ras_vpns = cur.ras_vpns.clone();
                    st.restart_due = cur.restart_due;
                    st.unread = cur.unread;
                    st.background = cur.background.clone();
                    st.light = false;
                }
                // with its mark off only the calendar page asks for the number
                if !crate::signs::COUNT.load(Ordering::SeqCst) {
                    st.unread = a.m.status.unread;
                }
                let new_picture = st.background.current != a.m.status.background.current;
                let mut bg_dirty = false;
                if st.background.slideshow && !st.background.folder.is_empty() && std::path::Path::new(&st.background.folder).is_dir() {
                    if a.m.cfg.remember_slideshow_folder(&st.background.folder) {
                        bg_dirty = true;
                    }
                    if !a.m.bg_folders.is_empty() && !a.m.bg_folders.iter().any(|f| f.eq_ignore_ascii_case(&st.background.folder)) {
                        a.m.bg_folders = a.m.cfg.recent_slideshow_folders(&st.background.folder);
                    }
                }
                if !st.background.slideshow && a.m.cfg.remember_wallpaper(&st.background.current) {
                    bg_dirty = true;
                }
                if bg_dirty {
                    a.m.cfg.save();
                }
                // the language mark is fresher than a status read on a worker
                let mark = std::mem::take(&mut a.m.status.kb_mark);
                a.m.status = st;
                if !mark.is_empty() {
                    a.m.status.kb_mark = mark;
                }
                if new_picture && a.kind() == Some(PanelKind::Quick) {
                    a.load_thumbs();
                }
                a.paint_all();
            }
        })
        .is_some(),
        WM_APPS => with_app(|a| {
            if let Some(v) = a.apps_slot.lock().ok().and_then(|mut s| s.take()) {
                // no answer yet (before Explorer): the pins and folders of the settings wait for the real list
                if v.is_empty() {
                    a.apps_again = true;
                    return;
                }
                // the default pins come once (an empty list at logon is no answer yet); later lists never replace
                // what the user pinned meanwhile
                if !a.m.cfg.pins_set && !v.is_empty() {
                    a.m.cfg.pins = default_pins(&v);
                    a.m.cfg.pins_set = true;
                    a.m.cfg.save();
                }
                a.m.apps = v;
                a.paint_all();
            }
        })
        .is_some(),
        WM_ICONS => with_app(|a| {
            let got: Vec<(String, Option<rtbcore::icons::Image>)> = a.icon_slot.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
            if got.is_empty() {
                return;
            }
            let mut any_new = false;
            let mut any_bar = false;
            let thumbs = got.iter().any(|(k, _)| k.contains("|thumb:"));
            for (k, img) in got {
                let is_bar = k.contains("|app:") || k.contains("|exe:") || k.contains("|hwnd:") || k.contains("|liveicon:") || k.contains("|overlay:");
                let e = a.m.icons.entry(k).or_insert(None);
                if e.is_none() && img.is_some() {
                    *e = img;
                    any_new = true;
                    any_bar |= is_bar;
                }
            }
            if any_bar {
                for i in 0..a.bars.len() {
                    a.paint_bar(i);
                }
            }
            if (thumbs && a.kind() == Some(PanelKind::Quick)) || (any_new && a.panel.is_some()) {
                a.paint_panel();
            }
        })
        .is_some(),
        WM_ACTS => with_app(|a| {
            if let Ok(x) = a.acts.lock() {
                a.m.activities = x.sorted().into_iter().cloned().collect();
            }
            for i in 0..a.bars.len() {
                a.paint_bar(i);
            }
        })
        .is_some(),
        // Win+1..9, Win+0 (+ Shift/Ctrl/Alt/Ctrl+Shift), Win+S/A/T/B/N/X
        menuhost::WM_MENU => {
            menuhost::said();
            true
        }
        WM_WINKEY if wp.0 > 0 => with_app(|a| {
            let fg = unsafe { GetForegroundWindow() };
            let mon = monitors::of_window(fg).map(|m| m.handle);
            let bar = a.bars.iter().position(|b| Some(b.mon.handle) == mon).unwrap_or(0);
            use rtbcore::winkey::*;
            match wp.0 {
                ACT_SEARCH => a.toggle_menu(bar, true),
                // Windows opened its own Start after all: ours takes the foreground, and Windows' closes by itself
                ACT_WIN_START => {
                    taskbar::log("Windows' own Start came up: ours takes its place");
                    crate::startmenu::close();
                    a.menu_on = None;
                    a.toggle_menu(bar, true);
                }
                ACT_QUICK => {
                    if a.kind() == Some(PanelKind::Quick) {
                        a.close_panel();
                    } else {
                        a.open_panel(PanelKind::Quick, bar);
                    }
                }
                ACT_BAR_FOCUS => a.focus_bar(bar, APPS),
                ACT_TRAY_FOCUS => a.focus_bar(bar, STATUS),
                ACT_CALENDAR => {
                    if a.kind() == Some(PanelKind::Calendar) {
                        a.close_panel();
                    } else {
                        a.open_calendar(bar);
                    }
                }
                ACT_WINX => {
                    if a.kind() == Some(PanelKind::BarMenu(BarMenu::Start)) {
                        a.close_panel();
                    } else {
                        a.open_panel(PanelKind::BarMenu(BarMenu::Start), bar);
                        a.m.panel_focus = Some(Hit::Menu(0));
                        a.paint_panel();
                    }
                }
                1..=10 => a.dock_win_shortcut(bar, wp.0 - 1, lp.0 as usize),
                _ => {}
            }
        })
        .is_some(),
        WM_WINKEY => with_app(|a| {
            // the menu opens on the monitor of the active window
            let fg = unsafe { GetForegroundWindow() };
            let mon = monitors::of_window(fg).map(|m| m.handle);
            let bar = a.bars.iter().position(|b| Some(b.mon.handle) == mon).unwrap_or(0);
            a.toggle_menu(bar, true);
        })
        .is_some(),
        WM_PINPICK => with_app(|a| {
            let Some(p) = PIN_PICK.lock().ok().and_then(|mut g| g.take()) else { return };
            // a program that is a listed app pins that app (its shortcut, its icon); anything else by its path
            let id = dnd::pin_for(&p, &a.m.apps);
            if !a.m.cfg.pins.contains(&id) {
                a.m.cfg.pins.push(id);
                a.m.cfg.pins_set = true;
                a.m.cfg.save();
            }
            a.paint_all();
        })
        .is_some(),
        WM_CALDATA => with_app(|a| {
            match wp.0 {
                0 => a.cal_fail = Some(std::time::Instant::now()),
                1 => {
                    a.cal_fail = None;
                    a.load_cal_month(false);
                    return;
                }
                _ => {
                    for (k, list) in CAL_MONTHS.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default() {
                        match list {
                            Some(l) => a.m.cal_events.insert(k, l),
                            None => a.m.cal_events.remove(&k),
                        };
                    }
                }
            }
            if a.kind() == Some(PanelKind::Calendar) {
                a.paint_panel();
            }
        })
        .is_some(),
        WM_VDESK => with_app(|a| {
            a.m.refresh_vdesks();
            a.m.windows = winlist::windows();
            if a.m.cfg.left == 1 {
                a.m.windows.retain(|w| rtbcore::vdesk::on_current(w.hwnd));
            }
            a.paint_all();
        })
        .is_some(),
        WM_TRAY_RECT => {
            let q = TRAY_RECT.lock().ok().and_then(|g| g.0);
            if let Some((owner, uid, guid)) = q {
                let r = with_app(|a| a.tray_icon_screen_rect(owner, uid, guid)).flatten();
                if let Ok(mut g) = TRAY_RECT.lock() {
                    g.1 = r;
                }
            }
            true
        }
        WM_TRAY => {
            TRAY_PENDING.store(false, Ordering::SeqCst);
            with_app(|a| {
                if a.tray_on {
                    a.m.tray = tray::icons();
                    a.m.read_badges();
                    for i in 0..a.bars.len() {
                        a.paint_bar(i);
                    }
                    if a.kind() == Some(PanelKind::Tray) {
                        a.paint_panel();
                    }
                }
            })
            .is_some()
        }
        WM_LIVE_ICONS => with_app(|a| {
            if let Some(map) = LIVE_ICON_SLOT.lock().ok().and_then(|mut s| s.take()) {
                if map != a.m.live_icons {
                    a.m.live_icons = map;
                    for i in 0..a.bars.len() {
                        a.paint_bar(i);
                    }
                }
            }
        })
        .is_some(),
        WM_FILL_READY => {
            let ready: Vec<FillDone> = FILL_SLOT.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
            for (hw, band, pic, size) in ready {
                let fh = HWND(hw as *mut _);
                if unsafe { IsWindow(Some(fh)).as_bool() } {
                    crate::fill::set_rendered(fh, band, pic, size);
                }
            }
            true
        }
        WM_METER => with_app(|a| {
            if let Some(smp) = a.meter_slot.lock().ok().and_then(|mut s| s.take()) {
                a.m.push_meter(smp);
            }
        })
        .is_some(),
        WM_WINS => {
            WINS_PENDING.store(false, Ordering::SeqCst);
            with_app(|a| {
                a.m.windows = winlist::windows();
                if a.m.cfg.left == 1 {
                    a.m.windows.retain(|w| rtbcore::vdesk::on_current(w.hwnd));
                }
                let visible: Vec<isize> = a.m.windows.iter().map(|w| w.hwnd).collect();
                if a.m.ws.sync(&visible, |h| unsafe { IsWindow(Some(HWND(h as *mut _))).as_bool() }) {
                    taskbar::save_hidden_windows(&a.m.ws.hidden());
                }
                a.m.fg = unsafe { GetForegroundWindow().0 as isize };
                // the apps that ask for attention, and since when (a new call pulses and brings a hidden bar back)
                let calling: Vec<isize> = a.m.windows.iter().filter(|w| w.attention).map(|w| w.hwnd).collect();
                a.m.calls.retain(|k, _| calling.contains(k));
                let mut called = false;
                for k in calling {
                    a.m.calls.entry(k).or_insert_with(|| {
                        called = true;
                        std::time::Instant::now()
                    });
                }
                if called {
                    CALM.store(!settings::animations_on(), Ordering::SeqCst);
                    a.fold_check();
                    start_anim();
                }
                a.forget_old_icons();
                // a new app in front, or the shell's language event: the mark follows at once
                a.refresh_lang();
                a.check_fullscreen();
                a.check_maximized();
                let hs: Vec<isize> = a.m.windows.iter().map(|w| w.hwnd).collect();
                let _ = a.live_icon_tx.send(hs);
                for i in 0..a.bars.len() {
                    a.paint_bar(i);
                }
            })
            .is_some()
        }
        _ => false,
    };
    if handled && !matches!(m, WM_DISPLAYCHANGE | WM_SETTINGCHANGE) {
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

/// A worker learned something the bars show: lay them out again.
pub fn ask_repaint() {
    let main = MAIN_HWND.load(Ordering::SeqCst);
    if main != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(main as *mut _)), WM_WINS, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn panel_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = match m {
        // a page's shadow lies over the bar: there the pointer means the bar
        WM_NCHITTEST => {
            let through = with_app(|a| {
                let Some(p) = a.panel.as_ref().filter(|p| p.surf.hwnd == h && p.glass_rect.w > 0.0) else { return false };
                let (x, y) = lparam_xy(lp);
                let at = (x - p.origin.0 as f32, y - p.origin.1 as f32);
                !p.glass_rect.has(at.0, at.1) && a.bars.iter().any(|b| b.isl.iter().any(|i| i.rect.has(x - b.origin.0 as f32, y - b.origin.1 as f32)))
            });
            if through == Some(true) {
                return LRESULT(-1); // HTTRANSPARENT
            }
            false
        }
        WM_MOUSEACTIVATE => {
            let preview = with_app(|a| a.panel.as_ref().is_some_and(|p| matches!(p.kind, PanelKind::Preview(_)))).unwrap_or(false);
            if preview {
                return LRESULT(MA_NOACTIVATE as isize);
            }
            false
        }
        WM_ACTIVATE if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            // Only the active open panel reacts: a closing or replaced panel disabled by close_panel()
            // receives WA_INACTIVE with lp=0 and must NOT log or re-post WM_CLOSE.
            let state = with_app(|a| a.panel.as_ref().filter(|p| p.surf.hwnd == h).map(|p| p.born.elapsed().as_millis()));
            if matches!(state, Some(None)) {
                return LRESULT(0);
            }
            let other = HWND(lp.0 as *mut _);
            let mut pid = 0u32;
            if !other.0.is_null() {
                unsafe { GetWindowThreadProcessId(other, Some(&mut pid)) };
            }
            // Panel-to-panel handoff inside our own process, or transient null handoff within 80 ms of opening
            if pid == std::process::id() && util::class_name(other) == PANEL_CLASS {
                return LRESULT(0);
            }
            if other.0.is_null() && matches!(state, Some(Some(ms)) if ms < 80) {
                return LRESULT(0);
            }
            if std::env::var("RTB_SELFTEST").is_ok() {
                let who = format!("page lost the focus to {} ({})", util::class_name(other), util::process_path(pid));
                taskbar::log(&who);
                selftest_log(&who);
            }
            // closing later (destroying inside WM_ACTIVATE is unsafe); no app borrow here, so a deactivate that
            // arrives while the UI thread is inside a call is never lost
            unsafe {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            true
        }
        WM_CLOSE => {
            match with_app(|a| {
                if a.panel.as_ref().is_some_and(|p| p.surf.hwnd == h) {
                    a.close_panel();
                }
            }) {
                Some(()) => true,
                // busy right now: ask again (DefWindowProc would destroy the window behind the app's back)
                None => {
                    unsafe {
                        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    true
                }
            }
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
            // the I-beam over a text box (and while a selection is dragged), the arrow everywhere else
            let beam = with_app(|a| {
                let mut pt = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut pt);
                    let _ = ScreenToClient(h, &mut pt);
                }
                let (ox, oy) = a.panel.as_ref().map(|p| (p.rect.x, p.rect.y)).unwrap_or((0.0, 0.0));
                let (x, y) = (pt.x as f32 + ox, pt.y as f32 + oy);
                let hit = a.panel.as_ref().and_then(|p| p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h));
                if a.m.fdrag || is_text_hit(hit) { IDC_IBEAM } else { IDC_ARROW }
            });
            match beam {
                Some(b) => {
                    unsafe {
                        let _ = SetCursor(LoadCursorW(None, b).ok());
                    }
                    return LRESULT(1);
                }
                None => false,
            }
        }
        WM_MOUSEMOVE => with_app(|a| {
            let (x, y) = panel_xy(a, lp);
            if wp.0 & 1 == 1 && a.kind().is_some_and(|k| matches!(k, PanelKind::Preview(_))) && pops::carry_check() {
                a.m.pressed = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                a.close_panel();
                return;
            }
            let drag = a.panel.as_ref().and_then(|p| p.drag);
            if let Some(i) = drag {
                a.slider_to(i, x);
                return;
            }
            // the button is down in a text box: the selection follows the pointer
            if a.m.fdrag {
                a.m.fptr = Some((x, false, 1));
                a.paint_panel();
                return;
            }
            if a.m.qdrag.is_some() {
                let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
                let Some(d) = a.m.qdrag.as_mut() else { return };
                d.x = x;
                d.y = y;
                if !d.moved && ((x - d.x0).powi(2) + (y - d.y0).powi(2)).sqrt() > 6.0 * s {
                    d.moved = true;
                    a.m.pressed = None;
                }
                if a.m.qdrag.as_ref().is_some_and(|d| d.moved) {
                    a.qdrag_tick();
                    start_anim();
                    a.paint_panel();
                    return;
                }
            }
            if a.drag_tray.as_ref().is_some_and(|d| d.in_popup) {
                let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
                let Some(mut d) = a.drag_tray.clone() else { return };
                if !d.moved && (x - d.start.0).abs().max((y - d.start.1).abs()) > 5.0 * s {
                    d.moved = true;
                    a.m.pressed = None;
                    a.overflow_tip.hide();
                }
                if d.moved {
                    a.carry_tray(&d);
                    a.drag_tray = Some(d);
                    return;
                }
                a.drag_tray = Some(d);
            }
            let Some(p) = a.panel.as_mut() else { return };
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            let hit = p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h);
            if hit == p.hover {
                return;
            }
            p.hover = hit;
            let kind = p.kind;
            let p_bar = p.bar;
            let hit_rect_opt = hit.and_then(|hh| p.hits.iter().find(|(_, x)| *x == hh).map(|(r, _)| *r));
            a.m.hover = hit;
            // Overflow tooltips inside the tray popup (uses the same glass draw_tip style)
            if kind == PanelKind::Tray {
                if let (Some(Hit::Dock(i)), Some(anchor)) = (hit, hit_rect_opt) {
                    if let (Some(ic), Some(b)) = (a.m.tray.get(i).cloned(), a.bars.get(p_bar)) {
                        let tip = if ic.tip.trim().is_empty() { "Tray icon" } else { ic.tip.trim() };
                        let th = bar_theme(&a.m);
                        a.overflow_tip.show(a.dev, &th, &a.m, i, tip, anchor, b.mon.rect, b.mon.scale());
                    }
                } else {
                    a.overflow_tip.hide();
                }
            }
            a.paint_panel();
        })
        .is_some(),
        WM_MOUSELEAVE => with_app(|a| {
            a.overflow_tip.hide();
            if let Some(p) = a.panel.as_mut() {
                if p.drag.is_none() {
                    p.hover = None;
                    a.m.hover = None;
                    a.paint_panel();
                }
            }
        })
        .is_some(),
        WM_CAPTURECHANGED => with_app(|a| {
            if std::mem::take(&mut a.m.fdrag) {
                if let Some(f) = a.focused_field() {
                    f.end_drag();
                }
            }
            a.panel.as_mut().and_then(|p| p.drag.take());
            // a carried Quick Settings tile whose capture was taken away: it lands where it would have
            if let Some(d) = a.m.qdrag.take().filter(|d| d.moved) {
                a.drop_qdrag(d);
            }
            a.drop_tray();
        })
        .is_some(),
        WM_LBUTTONDOWN => with_app(|a| {
            let (x, y) = panel_xy(a, lp);
            let Some(p) = a.panel.as_ref() else { return };
            if p.glass_rect.w > 0.0 && !p.glass_rect.has(x, y) {
                a.close_panel();
                return;
            }
            let hit = p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h);
            // a preview pressed: carried a little further, its window goes with the pointer
            if let (PanelKind::Preview(i), Some(Hit::Thumb(k))) = (p.kind, hit)
                && let Some(hw) = a.bars.get(p.bar).and_then(|b| b.dock.get(i)).and_then(|d| d.windows.get(k).copied())
            {
                pops::carry_arm(hw);
            }
            // a press in a text box: it takes the keys and the caret goes under the pointer; a drag selects, a
            // second press soon after selects a word (a drag then grows by words), Shift extends the selection
            if let Some(which) = a.field_hit(hit) {
                match which {
                    Some(f) => a.focus_edit(f),
                    None => a.leave_edit(),
                }
                let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
                let (_, shift) = key_mods();
                let dbl_ms = unsafe { GetDoubleClickTime() } as u128;
                let dbl = !shift && a.m.flast.is_some_and(|(t, x0)| t.elapsed().as_millis() <= dbl_ms && (x - x0).abs() < 4.0 * s);
                a.m.flast = if dbl { None } else { Some((std::time::Instant::now(), x)) };
                a.m.fptr = Some((x, shift, if dbl { 2 } else { 0 }));
                a.m.fdrag = true;
                a.m.caret = true;
                unsafe {
                    SetCapture(h);
                }
                a.paint_panel();
                return;
            }
            if let Some((f, _)) = a.m.edit.as_ref() {
                let own = matches!((f, hit), (EditField::AiPrompt, Some(Hit::QAiField | Hit::QAiCreate | Hit::QAiSet | Hit::QAiAgain)));
                if !own {
                    a.leave_edit();
                }
            }
            match hit {
                Some(Hit::QSlider(i)) => {
                    unsafe {
                        SetCapture(h);
                    }
                    a.panel_click(Hit::QSlider(i), x);
                }
                Some(hit) => {
                    if let (Some(PanelKind::Tray), Hit::Dock(i)) = (a.kind(), hit) {
                        if let Some(key) = a.m.tray.get(i).map(|ic| ic.stable_key()) {
                            let bar = a.panel.as_ref().map(|p| p.bar).unwrap_or(0);
                            a.drag_tray = Some(crate::trayui::TrayDrag { bar, key, start: (x, y), moved: false, in_popup: true });
                        }
                    }
                    a.start_qdrag(hit, x, y);
                    a.m.pressed = Some(hit);
                    unsafe {
                        SetCapture(h);
                    }
                    a.paint_panel();
                }
                // the empty glass of the page: nothing
                None => {}
            }
        })
        .is_some(),
        WM_LBUTTONUP => with_app(|a| {
            let (x, y) = panel_xy(a, lp);
            pops::carry_disarm();
            if a.m.fdrag {
                a.m.fdrag = false;
                if let Some(f) = a.focused_field() {
                    f.end_drag();
                }
                unsafe {
                    let _ = ReleaseCapture();
                }
                return;
            }
            if let Some(d) = a.m.qdrag.take() {
                if d.moved {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    a.drop_qdrag(d);
                    return;
                }
            }
            if a.drop_tray() {
                unsafe {
                    let _ = ReleaseCapture();
                }
                return;
            }
            a.panel.as_mut().and_then(|p| p.drag.take());
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(pr) = a.m.pressed.take() {
                let hit = a.panel.as_ref().and_then(|p| p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h));
                if hit == Some(pr) {
                    a.panel_click(pr, x);
                } else {
                    a.paint_panel();
                }
            }
        })
        .is_some(),
        WM_MBUTTONUP => with_app(|a| {
            let (x, y) = panel_xy(a, lp);
            let Some(p) = a.panel.as_ref() else { return };
            let hit = p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h);
            // Middle-click on an overflowed dock tile opens a new window
            if let (PanelKind::DockOverflow, Some(Hit::Dock(d))) = (p.kind, hit) {
                let bar = p.bar;
                if let Some(id) = a.bars.get(bar).and_then(|b| b.dock.get(d)).and_then(|x| x.app_id.clone()) {
                    launch_bg(&id);
                }
                a.close_panel();
                return;
            }
            // Middle-click on a tray icon in overflow sends Click::Middle
            if let (PanelKind::Tray, Some(Hit::Dock(i))) = (p.kind, hit) {
                if let Some(ic) = a.m.tray.get(i).cloned() {
                    let (cx, cy) = a.tray_click_point(ic.owner, ic.uid, ic.guid);
                    a.close_panel();
                    let _ = tray::click(ic.owner, ic.uid, tray::Click::Middle, cx, cy);
                }
                return;
            }
            // Middle-click on a preview thumbnail closes that window cleanly
            if let (PanelKind::Preview(i), Some(Hit::Thumb(k))) = (p.kind, hit) {
                if let Some(hw) = a.bars.get(p.bar).and_then(|b| b.dock.get(i)).and_then(|d| d.windows.get(k).copied()) {
                    unsafe {
                        let _ = PostMessageW(Some(HWND(hw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                a.close_panel();
            }
        })
        .is_some(),
        // the second press of a quick double click: only a tray icon knows double clicks, everything else takes it
        // as one more click
        WM_LBUTTONDBLCLK
            if !with_app(|a| {
                if a.kind() != Some(PanelKind::Tray) {
                    return false;
                }
                let (x, y) = panel_xy(a, lp);
                a.panel.as_ref().and_then(|p| p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h)).is_some_and(|hh| matches!(hh, Hit::Dock(_)))
            })
            .unwrap_or(false) =>
        {
            return unsafe { panel_proc(h, WM_LBUTTONDOWN, wp, lp) };
        }
        WM_LBUTTONDBLCLK => with_app(|a| {
            let (x, y) = panel_xy(a, lp);
            let Some(p) = a.panel.as_ref() else { return };
            let hit = p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h);
            if let (PanelKind::Tray, Some(Hit::Dock(i))) = (p.kind, hit) {
                if let Some(ic) = a.m.tray.get(i).cloned() {
                    let (cx, cy) = a.tray_click_point(ic.owner, ic.uid, ic.guid);
                    a.close_panel();
                    let _ = tray::click(ic.owner, ic.uid, tray::Click::Double, cx, cy);
                }
            }
        })
        .is_some(),
        WM_RBUTTONUP => with_app(|a| {
            let (x, y) = panel_xy(a, lp);
            let Some(p) = a.panel.as_ref() else { return };
            let hit = p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h);
            // right-click on a preview card opens its window context menu (Restore/Min/Max/Keep on top/Close)
            if let (PanelKind::Preview(i), Some(Hit::Thumb(k))) = (p.kind, hit) {
                let bar = p.bar;
                if let Some(hw) = a.bars.get(bar).and_then(|b| b.dock.get(i)).and_then(|d| d.windows.get(k).copied()) {
                    let (bx, by) = a.bars.get(bar).map(|b| b.origin).unwrap_or((0, 0));
                    let (px, py) = p.origin;
                    a.menu_at = R::new(x + (px - bx) as f32, y + (py - by) as f32, 1.0, 1.0);
                    a.open_panel(PanelKind::ThumbMenu(hw), bar);
                }
                return;
            }
            // right-click on an overflowed dock tile opens its dock context menu
            if let (PanelKind::DockOverflow, Some(Hit::Dock(d))) = (p.kind, hit) {
                let bar = p.bar;
                a.open_dock_menu(d, bar);
                return;
            }
            // a tray icon: its app's own right-click menu (many tray apps have only that)
            if let (PanelKind::Tray, Some(Hit::Dock(i))) = (p.kind, hit) {
                if let Some(ic) = a.m.tray.get(i).cloned() {
                    let (cx, cy) = a.tray_click_point(ic.owner, ic.uid, ic.guid);
                    a.close_panel();
                    let _ = tray::click(ic.owner, ic.uid, tray::Click::Right, cx, cy);
                }
                return;
            }
        })
        .is_some(),
        WM_MOUSEWHEEL if with_app(|a| matches!(a.kind(), Some(PanelKind::Preview(_)))).unwrap_or(false) => with_app(|a| {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            let Some((bar, i)) = a.panel.as_ref().and_then(|p| match p.kind {
                PanelKind::Preview(i) => Some((p.bar, i)),
                _ => None,
            }) else { return };
            if let Some(b) = a.bars.get(bar) {
                let n = b.dock.get(i).map(|d| d.windows.len()).unwrap_or(0);
                let s = b.mon.scale();
                let (w, h) = ((b.mon.rect.right - b.mon.rect.left) as f32, (b.mon.rect.bottom - b.mon.rect.top) as f32);
                crate::preview::scroll_step(&mut a.m, delta, n, w, h, s);
                a.paint_panel();
            }
        })
        .is_some(),
        WM_MOUSEWHEEL if with_app(|a| a.kind() == Some(PanelKind::DockOverflow)).unwrap_or(false) => with_app(|a| {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
            a.m.ovf_scroll -= delta / 120.0 * 48.0 * s;
            a.paint_panel();
        })
        .is_some(),
        WM_MOUSEWHEEL if with_app(|a| a.kind() == Some(PanelKind::Quick) && a.m.qpage == QPage::None).unwrap_or(false) => with_app(|a| {
            // the wheel's place comes in screen pixels
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            unsafe {
                let _ = ScreenToClient(h, &mut pt);
            }
            let (ox, oy) = a.panel.as_ref().map(|p| (p.rect.x, p.rect.y)).unwrap_or((0.0, 0.0));
            a.quick_wheel(delta, pt.x as f32 + ox, pt.y as f32 + oy);
        })
        .is_some(),
        WM_MOUSEWHEEL if with_app(|a| a.kind() == Some(PanelKind::Quick) && a.m.qpage != QPage::None).unwrap_or(false) => with_app(|a| {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
            a.m.qscroll -= delta / 120.0 * 60.0 * s;
            a.paint_panel();
        })
        .is_some(),
        WM_CHAR => with_app(|a| {
            let u = wp.0 as u32;
            if (0xD800..0xDC00).contains(&u) {
                a.high_surrogate = Some(u as u16);
                return;
            }
            let c = if (0xDC00..0xE000).contains(&u) {
                match a.high_surrogate.take() {
                    Some(hi) => char::decode_utf16([hi, u as u16]).next().and_then(|r| r.ok()).unwrap_or('\0'),
                    None => return,
                }
            } else {
                char::from_u32(u).unwrap_or('\0')
            };
            a.m.caret = true;
            // a page's text box takes the keys
            let Some(max) = a.m.edit.as_ref().map(|e| e.0.max()) else { return };
            let Some(f) = a.focused_field() else { return };
            if field_char(f, c, max) {
                a.paint_panel();
            }
        })
        .is_some(),
        // F10 comes as a system key: Shift+F10 is the menu key
        WM_SYSKEYDOWN if VIRTUAL_KEY(wp.0 as u16) == VK_F10 && key_mods().1 => return unsafe { panel_proc(h, WM_KEYDOWN, wp, lp) },
        WM_KEYDOWN => with_app(|a| {
            let k = VIRTUAL_KEY(wp.0 as u16);
            let (ctrl, shift) = key_mods();
            a.m.caret = true;
            // a page's text box: Enter keeps it (the AI prompt makes the picture), Esc drops it, the rest edits
            if let Some(which) = a.m.edit.as_ref().map(|e| e.0) {
                match k {
                    VK_RETURN if lp.0 & 0x4000_0000 == 0 => {
                        if which == EditField::AiPrompt {
                            a.ai_create();
                        } else {
                            a.commit_edit();
                            if which == EditField::WifiSsid {
                                a.focus_edit(EditField::WifiPass);
                            } else if which == EditField::WifiPass {
                                a.wifi_connect_open();
                            } else if which == EditField::BtPin {
                                if let Some(id) = a.m.qbt_pin_for.take() {
                                    let pin = a.m.qbt_pin.clone();
                                    let id2 = id.clone();
                                    a.q_act(&id, move || rtbcore::bt::pair_with_pin(&id2, Some(&pin), Mode::Apply).map(|_| String::new()));
                                }
                            }
                        }
                    }
                    VK_ESCAPE => a.m.edit = None,
                    // Backspace comes as a typed character
                    VK_BACK => return,
                    _ => {
                        let Some((f, fld)) = a.m.edit.as_mut() else { return };
                        if field_key(fld, k, ctrl, shift, f.max(), f.secret()).is_none() {
                            return;
                        }
                    }
                }
                a.paint_panel();
                return;
            }
            // Keyboard navigation for in-page menus, all bar/dock menus, and all panels (G6)
            if a.handle_panel_kb(k, shift) {
                return;
            }
            if k == VK_ESCAPE {
                a.close_panel();
            }
        })
        .is_some(),
        _ => false,
    };
    if handled {
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

// ---------------------------------------------------------------------------------------------------------------

/// The tray icons of other apps, on a thread of their own.
fn start_tray(real: bool) {
    let r = tray::start_thread(real, || {
        if !TRAY_PENDING.swap(true, Ordering::SeqCst) {
            let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = PostMessageW(Some(h), WM_TRAY, WPARAM(0), LPARAM(0));
            }
        }
    });
    if let Err(e) = r {
        taskbar::log(&format!("tray host: {e}"));
    }
    tray::recall(util::data_dir().join("overlays.bin"));
    tray::set_rect_provider(ask_tray_rect);
}

/// The list of apps, read on a worker.
fn load_apps(slot: Arc<Mutex<Option<Vec<apps::App>>>>) {
    std::thread::spawn(move || {
        let _c = util::Com::init();
        let v = apps::list().unwrap_or_default();
        if let Ok(mut s) = slot.lock() {
            *s = Some(v);
        }
        let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            let _ = PostMessageW(Some(h), WM_APPS, WPARAM(0), LPARAM(0));
        }
    });
}

pub fn run(target: Option<taskbar::Target>, quit_after: Option<u64>, win_key: bool, standalone: bool, launch: (Vec<String>, String)) -> Result<(), String> {
    taskbar::log(&format!("starting {} ({})", env!("CARGO_PKG_VERSION"), if standalone { "settings only" } else { "bar" }));
    let _com = util::Com::init();
    let _ole = dnd::init();
    let _ = LAUNCH.set(launch);
    // Settings only: no taskbar, no Win key, no tray, no pipe (the bar it starts takes those)
    let (target, win_key) = if standalone { (None, false) } else { (target, win_key) };
    // one bar per session (per pipe name, so test copies with RTB_PIPE never meet the real one)
    let mutex_name = util::wide(&format!("Local\\RustTaskbar-{}{}", if standalone { "settings-" } else { "" }, progress::pipe_name()));
    let _mutex = unsafe { windows::Win32::System::Threading::CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) };
    if unsafe { windows::Win32::Foundation::GetLastError() } == ERROR_ALREADY_EXISTS {
        // another copy holds the lock. A live bar has its window: then this one goes. A copy stuck while exiting
        // (2026-11-28: one thread left in a Windows wait, not even killable) has none: then this one runs anyway,
        // or an update would leave no bar at all
        let name = LAUNCH.get().map(|l| l.1.clone()).unwrap_or_else(|| rtbcore::onoff::DEFAULT_RUN_NAME.to_string());
        if standalone {
            return Ok(());
        }
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_secs() < 3 {
            if rtbcore::onoff::find_bar(&name).is_some() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        taskbar::log("another copy holds the lock but has no window (stuck while exiting): starting anyway");
    }
    // the Windows key is ours from the first moment on; a press before the menu is there opens it when it is
    let hook = if win_key { winkey::start_thread(HWND::default(), WM_WINKEY) } else { None };
    // the Windows taskbar: hidden (with its guard) on its own thread, before anything else is made, so at sign-in
    // it is gone as early as possible (Sajjad 2026-11-29: it showed for a few seconds before ours)
    // the guard starts the bar again after a crash, with this same command line (not for a test bar that quits)
    if let Some(t) = target.as_ref().filter(|_| quit_after.is_none()) {
        let cmd = unsafe { windows::Win32::System::Environment::GetCommandLineW().to_string() }.unwrap_or_default();
        taskbar::set_relaunch(t, &cmd);
    }
    let holder = target.clone().map(|t| {
        std::thread::spawn(move || {
            let _ = taskbar::hold(taskbar::HoldOpts { target: t, guard: true, poll_ms: 1500 });
        })
    });
    unsafe {
        let inst = GetModuleHandleW(None).map_err(|e| e.message())?;
        crate::fill::register_class();
        pops::register();
        for (name, proc_) in [(BAR_CLASS, bar_proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), (PANEL_CLASS, panel_proc), (MAIN_CLASS, bar_proc), (MAG_CLASS, mag_proc), (SHADE_CLASS, mag_proc)] {
            let cls = util::wide(name);
            let style = if name == BAR_CLASS || name == PANEL_CLASS { CS_DBLCLKS } else { WNDCLASS_STYLES(0) };
            let wc = WNDCLASSW { style, lpfnWndProc: Some(proc_), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
            RegisterClassW(&wc);
        }
    }
    let dev: &'static Dev = Box::leak(Box::new(Dev::new().map_err(|e| e.message())?));
    taskbar::log("graphics device ready");
    let (mut cfg, _) = Config::load();
    crate::model::enable_async_save();
    HOST_GLASS.store(!cfg.old_glass, Ordering::SeqCst);
    cfg.blur = blur_now(cfg.clear());
    let mut m = Model::new(cfg);
    m.standalone = standalone;
    // Fast theme/language seed on UI thread (< 2 ms); full COM/WMI/WinRT status runs immediately on the status worker
    m.status.dark = settings::dark_mode().0;
    m.status.accent = settings::windows_accent();
    m.status.kb_mark = settings::keyboard_language().1;
    METER_ACTIVE.store(m.cfg.meter || m.cfg.meter_cpu || m.cfg.meter_ram || m.cfg.meter_gpu, Ordering::SeqCst);
    METER_GPU.store(m.cfg.meter_gpu, Ordering::SeqCst);
    // a hidden top-level window owns the timers and gets broadcasts (display and setting changes)
    // created BEFORE build_bars() so MAIN_HWND is valid for every timer and worker from the very first frame
    let run_name = LAUNCH.get().map(|l| l.1.clone()).unwrap_or_else(|| rtbcore::onoff::DEFAULT_RUN_NAME.to_string());
    let main = unsafe {
        let inst = GetModuleHandleW(None).map_err(|e| e.message())?;
        let cls = util::wide(MAIN_CLASS);
        let title = util::wide(&rtbcore::onoff::main_title(&run_name));
        CreateWindowExW(WS_EX_TOOLWINDOW, PCWSTR(cls.as_ptr()), PCWSTR(title.as_ptr()), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None).map_err(|e| e.message())?
    };
    taskbar::wts_notify(main, true);
    MAIN_HWND.store(main.0 as isize, Ordering::SeqCst);
    if !standalone {
        pops::start(main, &m.cfg.more);
    }
    let post = |msg: u32| {
        let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0));
        }
    };
    let stop = Arc::new(AtomicBool::new(false));
    // background fill-strip worker: captures and blurs off the UI thread (latest request wins)
    let (fill_tx, fill_rx) = std::sync::mpsc::channel::<Vec<FillReq>>();
    {
        std::thread::spawn(move || {
            while let Ok(mut reqs) = fill_rx.recv() {
                while let Ok(newer) = fill_rx.try_recv() {
                    reqs = newer;
                }
                let mut done: Vec<FillDone> = vec![];
                for (hw, r, px) in reqs {
                    let size = (r.right - r.left, px);
                    if let Some(band) = crate::fill::capture(r, px) {
                        if !crate::fill::unchanged(HWND(hw as *mut _), &band, size) {
                            let pic = crate::fill::render(&band, size.0 as usize, size.1 as usize);
                            done.push((hw, band, pic, size));
                        }
                    }
                }
                if !done.is_empty() {
                    if let Ok(mut slot) = FILL_SLOT.lock() {
                        *slot = done;
                    }
                    let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                    unsafe {
                        let _ = PostMessageW(Some(h), WM_FILL_READY, WPARAM(0), LPARAM(0));
                    }
                }
            }
        });
    }
    // background live meter worker: keeps GetIfTable2 and PDH GPU counters off the UI thread
    let meter_slot: Arc<Mutex<Option<meter::Sample>>> = Arc::new(Mutex::new(None));
    {
        let slot = meter_slot.clone();
        let stop_m = stop.clone();
        std::thread::spawn(move || {
            let mut mt = meter::Meter::new();
            while !stop_m.load(Ordering::SeqCst) {
                if METER_ACTIVE.load(Ordering::SeqCst) {
                    let smp = mt.refresh(METER_GPU.load(Ordering::SeqCst)).clone();
                    if let Ok(mut s) = slot.lock() {
                        *s = Some(smp);
                    }
                    post(WM_METER);
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        });
    }
    // the file search worker: only the newest request is run
    let acts = Arc::new(Mutex::new(progress::Activities::default()));
    let status_slot = Arc::new(Mutex::new(None));
    let apps_slot = Arc::new(Mutex::new(None));
    let meas = Canvas::new(dev).map_err(|e| e.message())?;
    let q_slot: QSlot = Arc::new(Mutex::new(None));
    let (q_tx, q_rx) = std::sync::mpsc::channel::<QJob>();
    {
        let slot = q_slot.clone();
        std::thread::spawn(move || q_worker(q_rx, slot));
    }
    let icon_slot: Arc<Mutex<Vec<(String, Option<rtbcore::icons::Image>)>>> = Arc::new(Mutex::new(vec![]));
    // background cache-miss icon worker: keeps shell_icon / file_icon / window_icon off the UI thread
    let (icon_req_tx, icon_req_rx) = std::sync::mpsc::channel::<(String, String, u32, bool)>();
    {
        let slot = icon_slot.clone();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            while let Ok(first) = icon_req_rx.recv() {
                let mut batch = vec![first];
                while let Ok(more) = icon_req_rx.try_recv() {
                    batch.push(more);
                }
                let mut out = Vec::with_capacity(batch.len());
                for (k, raw, size, dark) in batch {
                    out.push((k, Model::load_icon_raw(&raw, size, dark)));
                }
                if let Ok(mut s) = slot.lock() {
                    s.extend(out);
                }
                let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                unsafe {
                    let _ = PostMessageW(Some(h), WM_ICONS, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
    m.icon_req_tx = Some(icon_req_tx);
    // background live window-icon worker: detects dynamic WM_SETICON changes (Windscribe checkmark, Telegram badge)
    let (live_icon_tx, live_icon_rx) = std::sync::mpsc::channel::<Vec<isize>>();
    {
        std::thread::spawn(move || {
            while let Ok(mut hs) = live_icon_rx.recv() {
                while let Ok(newer) = live_icon_rx.try_recv() {
                    hs = newer;
                }
                let mut map = HashMap::new();
                for hw in hs {
                    if let Some(id) = icons::live_icon(HWND(hw as *mut _)) {
                        map.insert(hw, id);
                    }
                }
                if let Ok(mut s) = LIVE_ICON_SLOT.lock() {
                    *s = Some(map);
                }
                let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                unsafe {
                    let _ = PostMessageW(Some(h), WM_LIVE_ICONS, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
    // background jump-list worker: sleeps until a dock right-click requests a jump list (zero idle cost)
    let (jump_tx, jump_rx) = std::sync::mpsc::channel::<(u64, String, String)>();
    let jump_slot: Arc<Mutex<Option<(u64, Vec<rtbcore::jumplist::JumpSection>)>>> = Arc::new(Mutex::new(None));
    {
        let slot = jump_slot.clone();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            while let Ok(mut req) = jump_rx.recv() {
                while let Ok(newer) = jump_rx.try_recv() {
                    req = newer;
                }
                let (seq, id, exe) = req;
                let secs = rtbcore::jumplist::load(&id, &exe);
                if let Ok(mut s) = slot.lock() {
                    *s = Some((seq, secs));
                }
                let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                unsafe {
                    let _ = PostMessageW(Some(h), WM_JUMPLIST, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
    let app = App { full_wins: vec![], preview_miss: false, focus_back: 0, dev, meas, m, bars: vec![], panel: None, acts: acts.clone(), status_slot: status_slot.clone(), apps_slot: apps_slot.clone(), ai_slot: Arc::new(Mutex::new(None)), device_lost: false, setting_due: false, high_surrogate: None, icon_slot, fill_tx, meter_slot, live_icon_tx, jump_tx, jump_slot, jump_seq: 0, live_icon_age: 0, selftest_i: 0, selftest_wait: 0, menu_at: R::default(), lang_target: 0, q_tx, q_slot, q_age: 0, closing: None, drag_pin: None, drag_run: None, drag_tray: None, tray_ghost: Default::default(), overflow_tip: crate::trayui::OverflowTip::default(), drag_isl: None, tip_wait: None, look_dirty: false, last_rebuild: None, rebuild_due: false, fill_timer: false, tones: HashMap::new(), behind_timer: false, cal_fail: None, test_win: 0, last_minute: String::new(), tray_on: target.is_some(), show_desk: crate::showdesk::ShowDesktop::default(), secs_on: false, tray_dbl: false, focus_hwnd: 0, shell_seen: taskbar::shell_came(), apps_again: false, menu_on: None };
    APP.with(|a| *a.borrow_mut() = Some(app));
    with_app(|a| {
        a.build_bars();
        let _ = &a.last_minute;
    });

    // tray icons of other apps: only while we replace Explorer's taskbar; announce runs on T_ANNOUNCE once the
    // message loop is pumping (avoids a 2 s SHAppBarMessage deadlock on startup)
    let mut need_announce = false;
    if let Some(t) = &target {
        let real = t.is_real();
        if !real || taskbar::explorer_here() {
            start_tray(real);
        }
        need_announce = real;
    }
    // an older version's (or the installer's) Run value becomes the quicker sign-in task
    if target.as_ref().is_some_and(|t| t.is_real()) {
        let name = run_name.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            rtbcore::onoff::upgrade_autostart(&name);
        });
    }
    // apps (about 250 ms) and status on workers
    {
        load_apps(apps_slot.clone());
        let slot = status_slot.clone();
        let stop2 = stop.clone();
        let real_bar = target.as_ref().is_some_and(|t| t.is_real());
        std::thread::spawn(move || {
            let _c = util::Com::init();
            // a previous crash or power loss may have left the user's battery threshold changed
            if real_bar {
                rtbcore::quick::restore_energy_saver();
            }
            // immediate initial full read, then a full read every 15 s (or every 3 s while Quick Settings is open)
            let mut last: Option<Status> = None;
            let mut n = 0u32;
            while !stop2.load(Ordering::SeqCst) {
                if real_bar && n % 5 == 0 {
                    rtbcore::quick::settle_energy_saver();
                }
                let st = match &last {
                    Some(prev) if n % 5 != 0 && !crate::model::STATUS_FULL.load(Ordering::SeqCst) => crate::model::read_status_light(prev),
                    _ => read_status(),
                };
                last = Some(st.clone());
                *slot.lock().unwrap() = Some(st);
                post(WM_STATUS);
                n += 1;
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        });
    }
    // the small signs: the drives there are now, and the print queues whenever they change
    crate::signs::COUNT.store(with_app(|a| a.m.cfg.more.sign_notifs).unwrap_or(false), Ordering::SeqCst);
    crate::signs::MEDIA.store(with_app(|a| a.m.cfg.more.sign_media).unwrap_or(true), Ordering::SeqCst);
    if !standalone {
        read_usb();
        rtbcore::hwstatus::watch_printers(|v| tell_signs(|x| x.prints = Some(v)));
        watch_mic_camera();
    }
    // live activities pipe (not for the Settings-only window: the bar it starts serves it)
    let pipe_stop = Arc::new(AtomicBool::new(false));
    let pipe_thread = (!standalone).then(|| {
        let (store, stop3) = (acts.clone(), pipe_stop.clone());
        std::thread::spawn(move || progress::serve(store, stop3, move || post(WM_ACTS)))
    });
    // windows: event hooks on this thread (coalesced so WinEvent bursts never flood the queue)
    let _ = winlist::start(move |_c| {
        if !WINS_PENDING.swap(true, Ordering::SeqCst) {
            post(WM_WINS);
        }
    });
    // Windows' virtual desktops: told at once when one is added, closed, renamed or switched
    rtbcore::vdesk::watch(move || post(WM_VDESK));
    with_app(|a| {
        a.m.refresh_vdesks();
        a.m.windows = winlist::windows();
        a.m.fg = unsafe { GetForegroundWindow().0 as isize };
        a.tick();
        a.fill_sync();
    });
    // the Start menu, made now and kept hidden: a press of the Windows key only has to show it. On a test bar nothing
    // it is asked for is really done
    if !standalone {
        with_app(|a| menuhost::start(a.dev, &a.m, !target.as_ref().is_some_and(|t| t.is_real())));
    }
    winkey::set_target(main);
    if standalone {
        with_app(|a| a.open_panel(PanelKind::Settings, 0));
    }
    unsafe {
        SetTimer(Some(main), T_TICK, 1000, None);
        SetTimer(Some(main), T_LANG, 100, None);
        // (a test bar speaks to windows only on a hidden desktop: there are none of the user's)
        if need_announce || tray::running() && !rtbcore::testdesk::current_desktop().eq_ignore_ascii_case("Default") {
            SetTimer(Some(main), T_ANNOUNCE, 250, None);
        }
        if let Some(sec) = quit_after {
            SetTimer(Some(main), T_QUIT, (sec * 1000) as u32, None);
        }
        // the self-test drives the pages with posted input: test copies only, never with the real taskbar
        if std::env::var("RTB_SELFTEST").is_ok() && !target.as_ref().is_some_and(|t| t.is_real()) {
            SetTimer(Some(main), T_SELFTEST, 250, None);
        }
        if std::env::var("RTB_DND_TEST").is_ok() && !target.as_ref().is_some_and(|t| t.is_real()) {
            SetTimer(Some(main), T_DNDTEST, 3000, None);
        }
        taskbar::log(&format!("bar running: {} monitor(s), taskbar target {:?}", with_app(|a| a.bars.len()).unwrap_or(0), target.as_ref().map(|t| t.id())));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // shut down: the Win key goes back to Windows first, then windows hidden by workspaces come back, then the
    // taskbar. A watchdog ends the process if any step hangs (a driver or COM call that never returns): the guard
    // then puts the taskbar back
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(8));
        taskbar::log("shutdown took over 8 s: ending the process");
        unsafe {
            let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), 3);
        }
    });
    if let Some((t, tid)) = hook {
        winkey::stop_thread(t, tid);
    }
    if target.as_ref().is_some_and(|t| t.is_real()) {
        rtbcore::quick::restore_energy_saver();
    }
    with_app(|a| a.show_all_workspaces());
    stop.store(true, Ordering::SeqCst);
    // our tray host (class Shell_TrayWnd, on THIS thread) goes first: the restore below asks "Shell_TrayWnd" to
    // put auto-hide back (SHAppBarMessage), and while this thread waits in join() it could never answer
    // (real run 2: `rtb quit` hung until the bar was killed and the guard restored)
    tray::stop();
    if let Some(h) = holder {
        taskbar::release();
        let _ = h.join();
    }
    pipe_stop.store(true, Ordering::SeqCst);
    if let Some(t) = pipe_thread {
        progress::stop_thread(t);
    }

    menuhost::stop();
    winlist::stop();
    tray::stop();
    with_app(|a| {
        a.close_panel();
        a.destroy_bars();
    });
    crate::model::flush_config();
    taskbar::wts_notify(main, false);
    unsafe {
        let _ = DestroyWindow(main);
    }
    taskbar::log("bar stopped");
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// self-test (RTB_SELFTEST=1, test copies on a hidden desktop only): drives the bar's own pages through their real window
// procedures with posted keys, wheel turns and clicks, one step every 250 ms, and logs each step to selftest.log in the
// data folder. Nothing that starts an app, opens a file or acts on the system is pressed.

#[derive(Clone, Copy, Debug)]
enum Step {
    Open(PanelKind),
    /// the Start menu: open (true) or closed
    Menu(bool),
    Key(VIRTUAL_KEY),
    /// a wheel turn over a thing (the wheel's place in screen pixels, like Windows sends it)
    WheelAt(fn(&Hit) -> bool, i32),
    Click(fn(&Hit) -> bool),
    /// an option of the bar gets this value, as from the settings page
    Opt(u8, u8),
    Check(&'static str),
    /// 20 settings flipped as fast as a hand can (Bar, Maximized apps, Magnify), ending as they were
    Flip,
    /// a drag: press on a thing, move to a thing (x offset in % of its width from its middle), let go
    Press(fn(&Hit) -> bool),
    DragTo(fn(&Hit) -> bool, i8),
    Release,
    /// the self-test's own window on its hidden desktop: maximized (true) or gone (false)
    MaxWin(bool),
    /// the test window minimizes (Windows asks the shell hook where its button is) and comes back
    MinWin,
}

fn selftest_steps() -> Vec<Step> {
    use Step::*;
    vec![
        // the Start menu opens and closes (what is in it has its own test: --startmenu-test)
        Menu(true),
        Check("menu open"),
        Menu(false),
        Check("menu closed"),
        Open(PanelKind::Quick),
        Check("quick panel"),
        // the Quick Settings pages: open and back only (nothing that changes the PC)
        Click(|h| matches!(h, Hit::QMore(0))),
        Check("wifi page"),
        Click(|h| matches!(h, Hit::QBack)),
        Click(|h| matches!(h, Hit::QMore(1))),
        Check("bluetooth page"),
        Click(|h| matches!(h, Hit::QBack)),
        Click(|h| matches!(h, Hit::QSoundMore)),
        Check("sound page"),
        Click(|h| matches!(h, Hit::QBack)),
        Check("quick tiles again"),
        // the tile pages (Sajjad 2026-11-28): the wheel and the dots turn them; a dragged tile takes a new place,
        // also on the other page (only presses and drags: no tile is switched)
        WheelAt(|h| matches!(h, Hit::QTile(0)), -120),
        Check("quick tiles page 2"),
        WheelAt(|h| matches!(h, Hit::QTile(_)), 120),
        Check("quick tiles page 1"),
        Click(|h| matches!(h, Hit::QDot(1))),
        Check("quick dot page 2"),
        Click(|h| matches!(h, Hit::QDot(0))),
        Press(|h| matches!(h, Hit::QTile(0))),
        DragTo(|h| matches!(h, Hit::QTile(2)), 0),
        DragTo(|h| matches!(h, Hit::QTile(2)), 5),
        Release,
        Check("quick tile dragged"),
        Press(|h| matches!(h, Hit::QTile(1))),
        DragTo(|h| matches!(h, Hit::QDot(1)), 0),
        DragTo(|h| matches!(h, Hit::QDot(1)), 5),
        DragTo(|h| matches!(h, Hit::QDot(1)), 0),
        Check("quick carried to page 2"),
        DragTo(|h| matches!(h, Hit::QDot(1)), 0),
        Release,
        Check("quick tile on page 2"),
        Key(VK_ESCAPE),
        Open(PanelKind::BarMenu(BarMenu::Lang)),
        Check("language list"),
        Key(VK_ESCAPE),
        Open(PanelKind::BarMenu(BarMenu::Bar)),
        Check("bar menu"),
        Key(VK_ESCAPE),
        // round 6: the new settings (test data only; never the on/off switch, never a desktop button)
        Opt(0, 2),
        Opt(0, 0),
        Check("settings layout"),
        Opt(12, 1),
        Check("left desktops"),
        Opt(30, 2),
        Check("left off"),
        Opt(12, 0),
        // maximized apps (Sajjad 2026-12-01): Reserve space keeps the islands with a strip under them, Full screen
        // sends them away; one choice for the islands and the full-width bar
        Opt(39, 1),
        MaxWin(true),
        Check("maximized, reserve space"),
        Opt(39, 0),
        Check("maximized, full screen"),
        MinWin,
        // a page of an island keeps it out over the maximized app
        Menu(true),
        Check("the menu keeps the apps island out"),
        Menu(false),
        Opt(35, 1),
        Check("full width, maximized, full screen"),
        Opt(39, 1),
        Check("full width, maximized, reserve space"),
        MaxWin(false),
        Check("full width, app gone"),
        Opt(39, 0),
        Opt(35, 0),
        Check("islands again"),
        // quick flips (shot 107: the bar lagged, lost its glass and its strip): every window still has its glass
        // and the strip asked for is the one the settings mean once they settle
        Flip,
        Check("right after quick flips"),
        Check("quick flips settled"),
        // calendar, tray panel, and previews
        Open(PanelKind::Calendar),
        Check("calendar open"),
        Key(VK_ESCAPE),
        Open(PanelKind::Tray),
        Check("tray open"),
        Key(VK_ESCAPE),
        Open(PanelKind::Preview(0)),
        Check("preview open"),
        Key(VK_ESCAPE),
        Check("preview closed"),
    ]
}

/// Bar frame times (ms), kept only in tests.
static PAINT_MS: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// per bar frame: the islands' part (ms), and of it EndDraw + Present (ms)
static PART_MS: Mutex<Vec<(f32, f32)>> = Mutex::new(Vec::new());

fn trace_frames() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("RTB_SELFTEST").is_ok() || std::env::var("RTB_TRACE_FRAMES").is_ok())
}

fn selftest_log(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(util::data_dir().join("selftest.log")) {
        let _ = writeln!(f, "{line}");
    }
}

impl App {
    /// The islands for the self-test log: settings, then per monitor whether a maximized app is there and each
    /// island's slide target (1 out, 0 away).
    fn islands_state(&self) -> String {
        let c = &self.m.cfg;
        let shaped = HOST_GLASS.load(Ordering::SeqCst);
        let bars: Vec<String> = self
            .bars
            .iter()
            .map(|b| {
                let glass = b.isl.iter().filter(|i| i.surf.glass.is_some()).count();
                format!("max {} out {:?} windows {} glass {} strip {:?} fill {}", b.maxed, b.fold.map(|f| f.1), b.isl.len(), if shaped { format!("{glass}/{}", b.isl.len()) } else { "dwm".into() }, self.strip_px(b), b.fill.is_some())
            })
            .collect();
        let asked: Vec<(u32, i32)> = rtbcore::taskbar::reserve_now().iter().map(|x| (x.1, x.2)).collect();
        let want: Vec<(u32, i32)> = self.bars.iter().flat_map(|b| self.keeps(b)).collect();
        format!(
            "full {} maximized {} left {} places {:?} rebuild due {} | {} | strip asked {:?} {}",
            c.full,
            if c.reserves() { "reserve" } else { "full screen" },
            c.left,
            c.isl_pos,
            self.rebuild_due,
            bars.join(" | "),
            asked,
            if asked == want { "ok" } else { "FAIL (not what the settings mean)" }
        )
    }

    /// The self-test's own window, on its hidden desktop: made and maximized, or gone.
    fn selftest_window(&mut self, on: bool) {
        unsafe {
            if on {
                if self.test_win == 0 {
                    let cls = util::wide("RustTaskbarSelfTestWin");
                    let hinst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
                    unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
                        unsafe { DefWindowProcW(h, m, wp, lp) }
                    }
                    let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hinst.into(), lpszClassName: PCWSTR(cls.as_ptr()), ..Default::default() };
                    RegisterClassW(&wc);
                    let title = util::wide("Rust Taskbar self-test window");
                    if let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), PCWSTR(cls.as_ptr()), PCWSTR(title.as_ptr()), WS_OVERLAPPEDWINDOW, 100, 100, 400, 300, None, None, Some(hinst.into()), None) {
                        self.test_win = h.0 as isize;
                    }
                }
                if self.test_win != 0 {
                    let _ = ShowWindow(HWND(self.test_win as *mut _), SW_SHOWMAXIMIZED);
                }
            } else if self.test_win != 0 {
                let _ = DestroyWindow(HWND(self.test_win as *mut _));
                self.test_win = 0;
            }
        }
    }

    /// One self-test step; false when the list is done.
    fn selftest_step(&mut self, i: usize) -> bool {
        let steps = selftest_steps();
        let Some(st) = steps.get(i).copied() else {
            if let Ok(mut v) = PAINT_MS.lock() {
                v.sort_by(|a, b| a.total_cmp(b));
                let q = |p: f32| v.get(((v.len() as f32 - 1.0) * p).round() as usize).copied().unwrap_or(0.0);
                selftest_log(&format!("bar frames: {} drawn, median {:.2} ms, 90% {:.2} ms, 99% {:.2} ms, max {:.2} ms", v.len(), q(0.5), q(0.9), q(0.99), q(1.0)));
            }
            if let Ok(v) = PART_MS.lock() {
                let mut a: Vec<f32> = v.iter().map(|x| x.0).collect();
                let mut b: Vec<f32> = v.iter().map(|x| x.1).collect();
                a.sort_by(|x, y| x.total_cmp(y));
                b.sort_by(|x, y| x.total_cmp(y));
                let med = |v: &Vec<f32>| v.get(v.len() / 2).copied().unwrap_or(0.0);
                selftest_log(&format!("bar frame parts: islands median {:.2} ms, of it EndDraw+Present median {:.2} ms", med(&a), med(&b)));
            }
            selftest_log("done");
            return false;
        };
        let panel = self.panel.as_ref().map(|p| (p.surf.hwnd, p.hits.clone(), p.rect));
        let post = |h: HWND, msg: u32, wp: usize, lp: isize| unsafe {
            let _ = PostMessageW(Some(h), msg, WPARAM(wp), LPARAM(lp));
        };
        let at = |hits: &[(R, Hit)], rect: R, f: fn(&Hit) -> bool| hits.iter().find(|(_, h)| f(h)).map(|(r, _)| ((r.cx() - rect.x) as i32, (r.cy() - rect.y) as i32));
        let lp = |x: i32, y: i32| ((y as isize & 0xFFFF) << 16) | (x as isize & 0xFFFF);
        let what = match st {
            Step::Open(k) => {
                self.open_panel(k, 0);
                format!("open {k:?}")
            }
            Step::Menu(on) => {
                if crate::startmenu::is_open() != on {
                    self.toggle_menu(0, true);
                }
                format!("menu {on}: open {}", crate::startmenu::is_open())
            }
            Step::Opt(o, v) => with_app(|a| {
                a.set_option(o, v);
                format!("option {o} = {v}")
            })
            .unwrap_or_default(),
            Step::Flip => {
                let t0 = std::time::Instant::now();
                let mut slow = 0.0f32;
                for k in 0..20 {
                    let (o, v) = match k % 5 {
                        0 => (35, 1),
                        1 => (39, 1),
                        2 => (35, 0),
                        3 => (39, 0),
                        _ => (14, 0),
                    };
                    let t = std::time::Instant::now();
                    self.set_option(o, v);
                    slow = slow.max(t.elapsed().as_secs_f32() * 1000.0);
                }
                // Magnify was flipped four times: as it was
                format!("20 flips in {:.0} ms (slowest {:.0} ms)", t0.elapsed().as_secs_f32() * 1000.0, slow)
            }
            Step::MinWin => {
                // our own window is not on the bar (our own events are skipped): give it a button for this test
                let r = self.bars.first().and_then(|b| b.lay.rest_hit(Hit::Start).map(|r| (b.origin, r)));
                if let (Some(((ox, oy), r)), true) = (r, self.test_win != 0) {
                    let (x, y) = (ox as f32 + r.x, oy as f32 + r.y);
                    winlist::set_min_rects(-1, vec![(self.test_win, [x as i16, y as i16, (x + r.w) as i16, (y + r.h) as i16])]);
                    unsafe {
                        let _ = ShowWindow(HWND(self.test_win as *mut _), SW_MINIMIZE);
                        let _ = ShowWindow(HWND(self.test_win as *mut _), SW_RESTORE);
                    }
                    winlist::set_min_rects(-1, vec![]);
                }
                format!("test window minimized and back; Windows asked for a button {} time(s), {} for ours, last {}", winlist::min_rect_asks().0, winlist::min_rect_asks().1, winlist::min_rect_last())
            }
            Step::MaxWin(on) => {
                self.selftest_window(on);
                self.check_maximized();
                format!("test window {}", if on { "maximized" } else { "gone" })
            }
            Step::Check(name) => {
                let p = self.panel.as_ref();
                format!(
                    "check {name}: page {:?}, menu {:?}, hits {}, rect {:?}, quick page {:?}, tile page {} of {}, tile carried {:?}, tiles {:?}, {}",
                    p.map(|p| p.kind),
                    self.menu_on,
                    p.map(|p| p.hits.len()).unwrap_or(0),
                    p.map(|p| p.rect),
                    self.m.qpage,
                    self.m.qtpage + 1,
                    self.m.qgrid.pages,
                    self.m.qdrag.as_ref().map(|d| (d.name.clone(), d.to)),
                    quick_tiles(&self.m).iter().map(|t| t.name).collect::<Vec<_>>(),
                    self.islands_state()
                )
            }
            _ => {
                let Some((h, hits, rect)) = panel else {
                    selftest_log(&format!("step {i} {st:?}: no page open"));
                    return true;
                };
                match st {
                    Step::Key(k) => {
                        post(h, WM_KEYDOWN, k.0 as usize, 0);
                        format!("key {}", k.0)
                    }
                    Step::WheelAt(f, d) => match at(&hits, rect, f) {
                        Some((x, y)) => {
                            let mut pt = POINT { x, y };
                            unsafe {
                                let _ = ClientToScreen(h, &mut pt);
                            }
                            post(h, WM_MOUSEWHEEL, (d as i16 as u16 as usize) << 16, lp(pt.x, pt.y));
                            format!("wheel {d} at {x},{y}")
                        }
                        None => "wheel: nothing to point at".into(),
                    },
                    Step::Press(f) => match at(&hits, rect, f) {
                        Some((x, y)) => {
                            post(h, WM_MOUSEMOVE, 0, lp(x, y));
                            post(h, WM_LBUTTONDOWN, 1, lp(x, y));
                            format!("press at {x},{y}")
                        }
                        None => "press: nothing to point at".into(),
                    },
                    Step::DragTo(f, dx) => match hits.iter().find(|(_, hh)| f(hh)) {
                        Some((r, _)) => {
                            let (x, y) = ((r.cx() + r.w * dx as f32 / 100.0 - rect.x) as i32, (r.cy() - rect.y) as i32);
                            post(h, WM_MOUSEMOVE, 1, lp(x - 3, y));
                            post(h, WM_MOUSEMOVE, 1, lp(x, y));
                            format!("drag to {x},{y}")
                        }
                        None => "drag: nothing to point at".into(),
                    },
                    Step::Release => {
                        post(h, WM_LBUTTONUP, 0, lp(0, 0));
                        "release".into()
                    }
                    Step::Click(f) => match at(&hits, rect, f) {
                        Some((x, y)) => {
                            post(h, WM_MOUSEMOVE, 0, lp(x, y));
                            post(h, WM_LBUTTONDOWN, 1, lp(x, y));
                            post(h, WM_LBUTTONUP, 0, lp(x, y));
                            format!("{st:?} at {x},{y}")
                        }
                        None => format!("{st:?}: nothing to point at"),
                    },
                    _ => String::new(),
                }
            }
        };
        selftest_log(&format!("step {i}: {what}"));
        true
    }
}

#[cfg(test)]
mod island_tests {
    use super::*;
    #[test]
    fn maximized_apps_per_monitor() {
        let p = |monitor: isize, maximized: bool| MaxProbe { monitor, maximized, minimized: false, visible: true, cloaked: false };
        // a snapped window over the right half reaches the island there; one that ends above it does not
        assert!(reaches((960, 0, 1920, 1080), (1500, 1012, 1910, 1070)));
        assert!(!reaches((0, 0, 960, 1080), (1500, 1012, 1910, 1070)));
        assert!(!reaches((960, 0, 1920, 1012), (1500, 1012, 1910, 1070)));
        assert_eq!(island_edges(false, &[None, None, Some((Edge::Top, 1.0))]), vec![taskbar::ABE_BOTTOM, taskbar::ABE_TOP]);
        assert_eq!(island_edges(true, &[Some((Edge::Top, 0.0)), Some((Edge::Left, 0.5)), Some((Edge::Right, 0.5))]), vec![taskbar::ABE_LEFT, taskbar::ABE_RIGHT]);
        assert!(maxed_monitors(&[]).is_empty());
        assert_eq!(maxed_monitors(&[p(1, false), p(2, true), p(2, true)]), vec![2]);
        // minimized, hidden (workspaces), on another virtual desktop (cloaked), or gone: not there
        assert!(maxed_monitors(&[MaxProbe { minimized: true, ..p(1, true) }]).is_empty());
        assert!(maxed_monitors(&[MaxProbe { visible: false, ..p(1, true) }]).is_empty());
        assert!(maxed_monitors(&[MaxProbe { cloaked: true, ..p(1, true) }]).is_empty());
        assert!(maxed_monitors(&[MaxProbe::default()]).is_empty());
        assert_eq!(maxed_monitors(&[p(3, true), p(1, true)]), vec![1, 3]);
    }
    #[test]
    fn pages_keep_their_island_out() {
        assert_eq!(page_island(PanelKind::Preview(2)), Some(APPS));
        assert_eq!(page_island(PanelKind::Quick), Some(STATUS));
        assert_eq!(page_island(PanelKind::BarMenu(BarMenu::Lang)), Some(STATUS));
        assert_eq!(page_island(PanelKind::WsMenu(0)), Some(LEFT));
        // the settings page shows a new choice on the bar at once: it keeps nothing out
        assert_eq!(page_island(PanelKind::Settings), None);
        assert_eq!(page_island(PanelKind::Tip(Hit::Clock)), None);
    }
}

/// The frame wait without the compositor's clock (Windows 10). No window, nothing on the screen.
#[cfg(test)]
mod frame_clock_tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{FILETIME, HANDLE};

    /// Processor time this thread has used.
    fn cpu() -> Duration {
        use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
        let (mut made, mut ended, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetThreadTimes(GetCurrentThread(), &mut made, &mut ended, &mut kernel, &mut user) }.unwrap();
        let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        Duration::from_nanos((t(kernel) + t(user)) * 100)
    }

    unsafe extern "system" fn at_once(_: u32, _: *const HANDLE, _: u32) -> u32 {
        0
    }

    unsafe extern "system" fn broken(_: u32, _: *const HANDLE, _: u32) -> u32 {
        u32::MAX
    }

    #[test]
    fn a_missing_compositor_clock_waits_and_never_spins() {
        let mut clock = None; // as on Windows 10
        let (t0, c0) = (Instant::now(), cpu());
        for _ in 0..60 {
            wait_frame(&mut clock);
        }
        let (took, used) = (t0.elapsed(), cpu() - c0);
        println!("60 waits without the compositor clock: {took:?}, processor time {used:?}");
        // at 360 Hz a frame lasts 2.8 ms: 60 of them take 167 ms
        assert!(took >= Duration::from_millis(120), "does not wait: {took:?}");
        assert!(took < Duration::from_secs(3), "waits too long: {took:?}");
        assert!(used < took / 2, "spins: {used:?} of {took:?}");
    }

    #[test]
    fn a_clock_that_answers_at_once_or_fails_does_not_spin() {
        let mut clock: Option<CompositorClock> = Some(at_once);
        let t0 = Instant::now();
        for _ in 0..10 {
            wait_frame(&mut clock);
        }
        assert!(t0.elapsed() >= Duration::from_millis(80) && clock.is_some());
        clock = Some(broken);
        wait_frame(&mut clock);
        assert!(clock.is_none(), "a failed clock is given up");
    }

    /// The lookup finds the function where Windows has it (this build PC: Windows 11).
    #[test]
    fn windows_11_has_the_compositor_clock() {
        let clock = compositor_clock().expect("DCompositionWaitForCompositorClock");
        assert_ne!(unsafe { clock(0, std::ptr::null(), 25) }, u32::MAX);
    }
}
