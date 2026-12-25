//! The running bar: one window per monitor (shaped to its islands), the launcher and quick panel windows, the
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
use crate::pages::*;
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

const WM_STATUS: u32 = WM_APP + 10;
const WM_APPS: u32 = WM_APP + 11;
const WM_ACTS: u32 = WM_APP + 12;
const WM_WINS: u32 = WM_APP + 13;
const WM_WINKEY: u32 = WM_APP + 14;
const WM_RECENT: u32 = WM_APP + 15;
const WM_ICONS: u32 = WM_APP + 16;
const WM_FILES: u32 = WM_APP + 17;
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
static FILL_SLOT: Mutex<Vec<FillDone>> = Mutex::new(Vec::new());
static PIN_PICK: Mutex<Option<String>> = Mutex::new(None);
/// Start's Recently added, read on the recent worker
static NEW_APPS: Mutex<Option<Vec<(String, u64)>>> = Mutex::new(None);
/// AI search answered (or a sign-in window closed: Settings repaints)
const WM_AISEARCH: u32 = WM_APP + 31;
/// the tray host asks where an icon is (`ask_tray_rect`)
const WM_TRAY_RECT: u32 = WM_APP + 34;
/// async jump list loaded for the open dock right-click menu
const WM_JUMPLIST: u32 = WM_APP + 32;
/// months of occasions a worker read: ((year, month), its events or never fetched)
#[allow(clippy::type_complexity)]
static CAL_MONTHS: Mutex<Vec<((i64, i64), Option<Vec<rtbcore::timeir::Event>>)>> = Mutex::new(Vec::new());
/// news for the small signs (signs::NEWS): USB drives, printers, unread notifications, words to say
const WM_SIGNS: u32 = WM_APP + 33;
/// the recent files of the app whose in-page menu is open: (app id, name and path of each)
static CTX_RECENT: Mutex<Option<(String, Vec<(String, String)>)>> = Mutex::new(None);
/// AI search's answer: (the text it was asked for, picks + note + who answered, or why not)
type AiReply = (String, Result<(Vec<search::Hit>, String, String), String>);
static AI_SEARCH: Mutex<Option<AiReply>> = Mutex::new(None);
/// an AI sign-in window (or a sign-out) is running: one at a time
static AI_SIGNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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
    let mut d = QData { loaded: true, displays: monitors::list().len(), ..Default::default() };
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
/// Segoe Fluent Icons "Sort"
const SORT_GLYPH: u32 = 0xE8CB;
const T_TICK: usize = 1;
const T_QUIT: usize = 2;
const T_PREVIEW: usize = 4;
const T_PREVIEW_CLOSE: usize = 5;
const T_SELFTEST: usize = 6;
const T_CARET: usize = 7;
/// the picture picked for an app's own icon: (app id, path)
static PICKED: Mutex<Option<(String, String)>> = Mutex::new(None);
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
        PanelKind::Start | PanelKind::Launcher | PanelKind::Menu(_) | PanelKind::Preview(_) | PanelKind::ThumbMenu(_) | PanelKind::DockOverflow | PanelKind::BarMenu(BarMenu::Start) => Some(APPS),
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
/// the islands' shadows: one window per bar under the islands, shaped to thin rings around them (its region), so
/// it never covers anything but the shadow itself; the pointer passes through it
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
    Start,
    Launcher,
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
    /// the islands' shadow window, and what its region was made for (its place, the islands at rest, whether
    /// the magnifier is on)
    shade: Option<Island>,
    shade_key: Option<(R, Vec<R>, bool)>,
    /// each island's slide (LEFT, APPS, STATUS): 1 out .. 0 away at its screen edge; from, to, start
    fold: [(f32, f32, std::time::Instant); 3],
    /// a maximized app is on this monitor (Full screen: its islands go away; Reserve space: the strip under them
    /// shows the app's colours)
    maxed: bool,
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
    /// the selection plate: where it was last drawn, for which selection, and its glide (from, to, start)
    sel_rect: Option<R>,
    sel_key: (usize, usize, usize),
    /// the dock item a tile menu or preview was opened for
    item_key: Option<String>,
    glide: Option<(R, R, std::time::Instant)>,
    /// closing: the page goes back into its button for CLOSE_S, then the window goes
    out: Option<std::time::Instant>,
    /// the bar button the page came out of (it grows out of it and goes back into it)
    from: Option<Hit>,
}

/// The button of bar `i` whose page is open: it shows the mark an app in front has.
fn page_on(panel: Option<&Panel>, view: StartView, i: usize) -> Option<Hit> {
    match panel.filter(|p| p.bar == i).map(|p| p.kind) {
        Some(PanelKind::Start) if view == StartView::Search => Some(Hit::Search),
        Some(PanelKind::Start) => Some(Hit::Start),
        Some(PanelKind::Launcher) => Some(Hit::Search),
        Some(PanelKind::DockOverflow) => Some(Hit::DockOverflow),
        _ => None,
    }
}

/// How long a page takes to come out of its button, and to go back into it (Sajjad 2026-11-28: everything that comes
/// out of an island comes out of it with a motion, and goes back the same way).
const OPEN_S: f32 = 0.24 * ANIM;
const CLOSE_S: f32 = 0.17 * ANIM;
/// how big a page starts when it comes out of its button
const FLY_FROM: f32 = 0.42;

/// The bar button a page belongs to.
fn panel_from(kind: PanelKind) -> Option<Hit> {
    Some(match kind {
        PanelKind::Start => Hit::Start,
        PanelKind::Launcher => Hit::Search,
        PanelKind::Quick => Hit::Quick,
        PanelKind::Tray => Hit::Tray,
        PanelKind::DockOverflow => Hit::DockOverflow,
        PanelKind::Calendar => Hit::Clock,
        PanelKind::Menu(i) => Hit::Dock(i),
        PanelKind::WsMenu(i) => Hit::Workspace(i),
        PanelKind::BarMenu(BarMenu::Lang) => Hit::Lang,
        PanelKind::BarMenu(BarMenu::Clock) => Hit::Clock,
        PanelKind::BarMenu(BarMenu::Start) => Hit::Start,
        PanelKind::BarMenu(BarMenu::Status) => Hit::Quick,
        PanelKind::BarMenu(BarMenu::Usb) => Hit::Sign(crate::signs::USB),
        // a window preview holds DWM's live pictures (they cannot grow): it only fades, like a tooltip
        // the Settings window opens from Start's footer or the bar's menu: it fades in the middle of the screen
        PanelKind::BarMenu(BarMenu::Bar) | PanelKind::Preview(_) | PanelKind::ThumbMenu(_) | PanelKind::Tip(_) | PanelKind::Settings => return None,
    })
}

struct App {
    dev: &'static Dev,
    /// text measuring for layout (no target)
    meas: Canvas<'static>,
    m: Model,
    bars: Vec<Bar>,
    panel: Option<Panel>,
    acts: Arc<Mutex<progress::Activities>>,
    status_slot: Arc<Mutex<Option<Status>>>,
    apps_slot: Arc<Mutex<Option<Vec<rtbcore::apps::App>>>>,
    recent_slot: Arc<Mutex<Option<Vec<Recent>>>>,
    /// file search requests (search generation, text, how many) and the answer of the newest one
    files_tx: std::sync::mpsc::Sender<(u64, String, usize)>,
    files_slot: Arc<Mutex<Option<(u64, Result<(u32, Vec<search::Hit>), String>)>>>,
    /// the AI wallpaper's answer (a saved picture, or one short line)
    ai_slot: Arc<Mutex<Option<Result<String, String>>>>,
    /// the graphics device is gone: everything is made again on the next tick
    device_lost: bool,
    /// when the apps list was last read (it is read again when a page opens, at most once a minute)
    apps_at: Option<std::time::Instant>,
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
    no_layout_fix: bool,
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
    /// a pinned tray icon being dragged to reorder (on the bar or inside the tray popup's pin mode)
    drag_tray: Option<crate::trayui::TrayDrag>,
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
        CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP, PCWSTR(cls.as_ptr()), PCWSTR(cls.as_ptr()), WS_POPUP, x, y, w, h, None, None, Some(inst.into()), None).ok()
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
    // every start from the bar counts (Start, search, the taskbar): Frequent and the groups' order come from it
    crate::usage::bump(id);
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
    Theme::new(m.dark(), m.accent(), m.cfg.strength, if m.cfg.blur { m.cfg.transp } else { 0 })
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
        let old: Vec<(isize, [(f32, f32, std::time::Instant); 3], bool)> = self.bars.iter().map(|b| (b.mon.handle, b.fold, b.maxed)).collect();
        self.destroy_bars();
        for mon in monitors::list() {
            let now = std::time::Instant::now();
            // a new monitor: the left island turned off starts away, with no motion
            let first = |k: usize| if k == LEFT && self.m.cfg.left >= 2 { 0.0 } else { 1.0 };
            let (fold, maxed) = old.iter().find(|o| o.0 == mon.handle).map(|o| (o.1, o.2)).unwrap_or(([0, 1, 2].map(|k| (first(k), first(k), now)), false));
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
            self.bars.push(Bar { isl: vec![], mon, origin: (x, y), size: (w, h), lay: BarLayout::default(), dock: vec![], hover: None, hidden_for_fullscreen: false, glide: None, preview_wait: None, mag_x: 0.0, mag: (0.0, 0.0, std::time::Instant::now()), magwin: None, shade: None, shade_key: None, fold, maxed, moving: false, fill: None, fill_new: false, stage: None, paints: false });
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

    /// The strip each monitor keeps free in "Reserve space" (pixels at its bottom): the full-width bar's height, or
    /// the islands' band when one of them is in the bottom row. None: no strip.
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
                            for w in b.shade.iter().map(|x| x.surf.hwnd).chain(b.isl.iter().map(|x| x.surf.hwnd)) {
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
        let v = self.bars.iter().filter_map(|b| self.strip_px(b).map(|px| (b.mon.rect, px))).collect();
        rtbcore::taskbar::set_reserve(v);
    }

    fn paint_bar(&mut self, i: usize) {
        if self.m.standalone {
            return;
        }
        // tests: how long each bar frame takes (RTB_SELFTEST / RTB_TRACE_FRAMES)
        let t0 = std::time::Instant::now();
        self.paint_bar_now(i);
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
        let t = bar_theme(&self.m);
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
            crate::baropts::dock_uncombined(&self.m.cfg.pins, &self.m.apps, &self.m.windows, self.m.fg, monitor)
        } else {
            dock(&self.m.cfg.pins, &self.m.apps, &self.m.windows, self.m.fg, monitor)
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
        // a window of a sliding island ends at the screen's sides and bottom (the next monitor never shows it)
        let on_screen = |r: R| {
            let (x0, x1, y1) = (r.x.max(0.0), r.r().min(w), r.b().min(h));
            R::new(x0, r.y, (x1 - x0).max(1.0), (y1 - r.y).max(1.0))
        };
        // a live window draws its glass only: the shade window below draws the islands' shadows
        let t_glass = Theme { glass_shadow: 0.0, ..t };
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
            self.m.page_on = page_on(self.panel.as_ref(), self.m.start_view, i);
            self.m.draw_only = Some(pill);
            draw_bar(cv, &t_glass, &mut self.m, &mut isl.surf.icons, &b.dock, &lay, s, None, b.hover);
            self.m.draw_only = None;
            cv.unclip();
            // the grown icons, in the same picture as the island under them: one present shows both
            if roomy && lay.mag_on {
                draw_mag(cv, &t_glass, &mut self.m, &mut isl.surf.icons, &b.dock, &lay, s);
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
                if g.set(shape, crate::theme::blur_k(self.m.cfg.transp)) {
                    g.commit();
                }
            }
        }
        if trace_frames() {
            if let Ok(mut v) = PART_MS.lock() {
                v.push((t_prep.elapsed().as_secs_f32() * 1000.0, flush_ms));
            }
        }
        // the shadows: a soft shadow under every island, in one window below them all
        let shadows: Vec<(R, f32)> = plates.iter().flatten().copied().collect();
        if !b.hidden_for_fullscreen && !shadows.is_empty() {
            if b.shade.is_none() {
                if let Some(hwnd) = create_window(SHADE_CLASS, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, 0, 0, 1, 1) {
                    if let Some(surf) = surface(self.dev, hwnd, 1, 1) {
                        b.shade = Some(Island { surf, rect: R::default(), rgn: None });
                        restack = true;
                    } else {
                        unsafe {
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                }
            }
            if let Some(sh) = b.shade.as_mut() {
                // its place: around the island windows (not the plates), so it stays put while the magnifier
                // widens the apps island inside its window
                let mg = (28.0 * s).ceil();
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for (k, isl) in b.isl.iter().enumerate() {
                    if plates.get(k).copied().flatten().is_none() {
                        continue;
                    }
                    x0 = x0.min(isl.rect.x);
                    y0 = y0.min(isl.rect.y);
                    x1 = x1.max(isl.rect.r());
                    y1 = y1.max(isl.rect.b());
                }
                let r = on_screen(R::new((x0 - mg).floor(), (y0 - mg).floor(), (x1 - x0 + 2.0 * mg).ceil(), (y1 - y0 + 2.0 * mg).ceil()));
                if r != sh.rect {
                    let first = sh.rect == R::default();
                    sh.rect = r;
                    unsafe {
                        let _ = SetWindowPos(sh.surf.hwnd, None, b.origin.0 + r.x as i32, b.origin.1 + r.y as i32, r.w as i32, r.h as i32, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
                    }
                    if let Some(sw) = sh.surf.swap.as_mut() {
                        lost |= sw.resize(&sh.surf.cv, r.w as u32, r.h as u32).is_err();
                    }
                    // shown again after a full-screen app: back under the islands
                    restack |= first;
                }
                // the window covers only rings around the islands: everything else on the screen stays
                // clickable. The rings are made for the islands at rest; while the magnifier is on, the apps
                // island's ring reaches as far as the island can grow. So the region changes when the magnifier
                // starts and ends, not with every frame of it
                let spread = 24.0 * s;
                let (mut rest, mut apps_at) = (vec![], None);
                for (k, pill) in pills.iter().enumerate() {
                    if plates.get(k).copied().flatten().is_none() {
                        continue;
                    }
                    if Some(k) == apps_k {
                        apps_at = Some(rest.len());
                        let a = lay.apps_rest;
                        rest.push(R::new(a.x.floor(), a.y.floor(), a.w.ceil(), a.h.ceil()));
                    } else {
                        rest.push(*pill);
                    }
                }
                let key = (r, rest, lay.mag_on);
                if b.shade_key.as_ref() != Some(&key) {
                    unsafe {
                        let rgn = CreateRectRgn(0, 0, 0, 0);
                        for (k, ir) in key.1.iter().enumerate() {
                            let o = R::new(ir.x - r.x, ir.y - r.y, ir.w, ir.h);
                            let rad = (RAD * s).min(o.h / 2.0) as i32 * 2;
                            // the magnified apps island lengthens (by its whole growth either way near a screen end)
                            let grow = if key.2 && Some(k) == apps_at { 2.0 * mag_reach(lay.tile) } else { 0.0 };
                            let (gx, gy) = if lay.edge[APPS].vertical() && Some(k) == apps_at { (0.0, grow) } else { (grow, 0.0) };
                            let outer = CreateRoundRectRgn((o.x - gx - spread) as i32, (o.y - gy - spread * 0.5) as i32, (o.r() + gx + spread) as i32, (o.b() + gy + spread * 1.45) as i32, rad + spread as i32, rad + spread as i32);
                            let inner = CreateRoundRectRgn(o.x as i32 + 1, o.y as i32 + 1, o.r() as i32, o.b() as i32, rad, rad);
                            let _ = CombineRgn(Some(outer), Some(outer), Some(inner), RGN_DIFF);
                            let _ = CombineRgn(Some(rgn), Some(rgn), Some(outer), RGN_OR);
                            let _ = DeleteObject(outer.into());
                            let _ = DeleteObject(inner.into());
                        }
                        SetWindowRgn(sh.surf.hwnd, Some(rgn), false);
                    }
                    b.shade_key = Some(key);
                }
                let cv = &sh.surf.cv;
                unsafe {
                    cv.dc.BeginDraw();
                    cv.offset(0.0, 0.0);
                    cv.clear(C(0.0, 0.0, 0.0, 0.0));
                }
                cv.offset(-r.x, -r.y);
                for (pr, rad) in &shadows {
                    cv.shadow_outside(*pr, *rad, 4.0 * s, spread, t.shadow);
                }
                cv.offset(0.0, 0.0);
                let drawn = unsafe { cv.dc.EndDraw(None, None) };
                if drawn.is_err_and(|e| e.code() == windows::Win32::Foundation::D2DERR_RECREATE_TARGET) {
                    lost = true;
                }
                if let Some(sw) = &sh.surf.swap {
                    lost |= !sw.present();
                }
                // under every island: the shadow goes to the top, then each island above it again (only when
                // a window is new)
                if restack {
                    unsafe {
                        let _ = SetWindowPos(sh.surf.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                        for isl in &b.isl {
                            let _ = SetWindowPos(isl.surf.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                        }
                    }
                }
            }
        } else if let Some(sh) = b.shade.as_mut() {
            if sh.rect != R::default() {
                sh.rect = R::default();
                b.shade_key = None;
                unsafe {
                    let _ = ShowWindow(sh.surf.hwnd, SW_HIDE);
                }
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
        let b = &mut self.bars[i];
        // where each window's button is on the screen: Windows minimizes the window into it and brings it back out
        // of it (the tile's resting place, also while its island is away)
        let mut mins = vec![];
        for (k, d) in b.dock.iter().enumerate() {
            if let Some(r) = lay.rest_hit(Hit::Dock(k)) {
                let (x, y) = (b.origin.0 as f32 + r.x, b.origin.1 as f32 + r.y);
                let rc = [x.round() as i16, y.round() as i16, (x + r.w).round() as i16, (y + r.h).round() as i16];
                mins.extend(d.windows.iter().map(|w| (*w, rc)));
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
        let on = blur_now(self.m.cfg.transp);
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
        if kind == PanelKind::Settings && self.kind() != Some(PanelKind::Settings) {
            self.m.set_scroll = 0.0;
        }
        self.open_panel_inner(kind, bar);
        if page_island(kind).is_some() {
            self.fold_check();
        }
        if matches!(kind, PanelKind::Start | PanelKind::Launcher | PanelKind::Settings | PanelKind::DockOverflow) {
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
        m.ctx = None;
        m.armed = None;
        m.caret = true;
        m.renaming = None;
        if let Some((EditField::AiPrompt, f)) = m.edit.take() {
            m.ai_prompt = f.text;
        }
        m.fptr = None;
        m.fdrag = false;
        m.flast = None;
        if kind == PanelKind::Tray {
            m.tray_pin_mode = false;
        }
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
        if matches!(kind, PanelKind::Quick | PanelKind::Settings) {
            m.ai_on = rtbcore::aiwall::enabled();
            m.ai_key = rtbcore::aiwall::has_key();
            m.ai_gemini = rtbcore::aiwall::use_gemini();
        }
        if kind == PanelKind::Settings {
            m.ai_accounts = crate::setpage::ai_accounts();
        }
        if kind == PanelKind::Start {
            m.page_centre = m.open_from_search && m.cfg.launcher_center;
            m.sel = 0;
            m.query.set("");
            m.undo = None;
            m.scope = 0;
            m.results = search::Results::default();
            m.searches = load_searches();
            m.prev_view = StartView::Home;
            m.start_view = StartView::Home;
            m.view_t0 = None;
            m.all_scroll = 0.0;
            m.all_target = 0.0;
            m.letters = false;
            m.sec_scroll = 0.0;
            m.sec_target = 0.0;
            m.start_edit = false;
            m.sel_on = false;
            m.all_wide = m.cfg.st.opens_all;
            m.browse_groups = false;
            m.fx.forget_all("st:tab:");
            m.fx.forget("st:all");
            m.fx.forget("st:appear");
            m.fx.forget_all("sy:");
            m.toast = None;
            m.look_of = None;
            m.alt_on = false;
            m.rsz = None;
            m.fsz = None;
            // the page opens in its state: nothing of the last visit still glides
            m.fx.snap("st:wide", 0.0);
            for k in ["st:search", "fp:k", "toast", "look", "st:alt", "st:edit", "st:let", "fn:k"] {
                m.fx.snap(k, 0.0);
            }
            m.fx.forget_all("rr:");
            for k in ["pg:w", "pg:h", "st:band", "sf:ph"] {
                m.fx.forget(k);
            }
            let (due, hib) = settings::power_state();
            m.restart_due = due;
            m.can_hibernate = hib;
            if m.face.is_none() {
                m.face = settings::account_picture();
            }
            CALM.store(!settings::animations_on(), Ordering::SeqCst);
            m.secdrag = None;
            m.rename_key = None;
            m.renaming = None;
            m.open_folder = None;
            m.fold_scroll = 0.0;
        }
        if kind == PanelKind::Launcher {
            m.fx.forget("launch_h");
            m.query.set("");
            m.undo = None;
            m.scope = 0;
            m.results = search::Results::default();
            m.sel = 0;
            m.searches = load_searches();
            self.no_layout_fix = false;
        }
        if matches!(kind, PanelKind::Quick | PanelKind::Settings) {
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
        if matches!(kind, PanelKind::Start | PanelKind::Launcher) {
            self.load_recent();
            if self.apps_at.is_none_or(|t| t.elapsed().as_secs() >= 60) {
                self.apps_at = Some(std::time::Instant::now());
                let slot = self.apps_slot.clone();
                std::thread::spawn(move || {
                    let _c = util::Com::init();
                    if let Ok(v) = apps::list() {
                        if !v.is_empty() {
                            if let Ok(mut s) = slot.lock() {
                                *s = Some(v);
                            }
                            let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                            unsafe {
                                let _ = PostMessageW(Some(h), WM_APPS, WPARAM(0), LPARAM(0));
                            }
                        }
                    }
                });
            }
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                SetTimer(Some(main), T_CARET, 530, None);
            }
        }
        self.panel = Some(Panel { kind, surf, bar, origin: (x, y), rect: R::default(), glass_rect: R::default(), hits: vec![], hover: None, sliders: vec![], drag: None, born: std::time::Instant::now(), rise: 0, thumbs: vec![], thumbs_for: vec![], sel_rect: None, sel_key: (usize::MAX, 0, 0), glide: None, item_key, out: None, from: if kind == PanelKind::Start && self.m.open_from_search { Some(Hit::Search) } else { panel_from(kind) } });
        self.paint_panel();
        unsafe {
            if matches!(kind, PanelKind::Tip(_)) {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE);
            } else if matches!(kind, PanelKind::Preview(_)) {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE);
                let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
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

    /// Read every app's icon at the sizes the pages use, on a worker: the pages then never wait for the shell
    /// (opening All apps used to stall while ~30 icons were read one by one).
    fn prefetch_icons(&self) {
        // the Start page's pins and the bar's first: the first Start page then opens without waiting for icons
        let mut ids = self.m.cfg.st.favs.clone();
        ids.extend(start_pins(&self.m).into_iter().map(|(id, _)| id).filter(|id| !id.starts_with(FOLDER)));
        ids.extend(self.m.cfg.pins.iter().cloned());
        for a in &self.m.apps {
            ids.push(a.id.clone());
        }
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        let scales: Vec<f32> = self.bars.iter().map(|b| b.mon.scale()).collect();
        let mut sizes: Vec<u32> = vec![];
        for s in scales.iter().copied().chain(std::iter::once(1.0)) {
            // the bar's and the search's sizes, then Start's: the list, a cell, the open folder
            let ic = self.m.cfg.st.icon_px();
            for px in [20.0, 28.0, 22.0, ic, ic + 4.0] {
                let n = (px * s).round() as u32;
                if !sizes.contains(&n) {
                    sizes.push(n);
                }
            }
        }
        // only what is not there yet: every apps refresh used to read every icon at every size again
        let have: std::collections::HashSet<String> = self.m.icons.iter().filter(|(_, v)| v.is_some()).map(|(k, _)| k.clone()).collect();
        ids.retain(|id| sizes.iter().any(|n| !have.contains(&format!("{n}|app:{id}"))));
        if ids.is_empty() {
            return;
        }
        let slot = self.icon_slot.clone();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            let mut batch = vec![];
            for (i, id) in ids.iter().enumerate() {
                for &n in &sizes {
                    let key = format!("{n}|app:{id}");
                    if have.contains(&key) {
                        continue;
                    }
                    batch.push((key, rtbcore::icons::shell_icon(&format!("shell:AppsFolder\\{id}"), n)));
                }
                // hand over in parts so the first icons are there soon
                if i % 20 == 19 || i + 1 == ids.len() {
                    if let Ok(mut v) = slot.lock() {
                        v.append(&mut batch);
                    }
                    let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                    unsafe {
                        let _ = PostMessageW(Some(h), WM_ICONS, WPARAM(0), LPARAM(0));
                    }
                }
            }
        });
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
            EditField::Key => {
                if !b.trim().is_empty() {
                    match rtbcore::aiwall::set_key(&b) {
                        Ok(()) => self.m.ai_key = true,
                        Err(e) => taskbar::log(&format!("gemini key: {e}")),
                    }
                }
            }
            EditField::WifiPass => self.m.qpass = b,
            EditField::WifiSsid => self.m.qssid = b,
            EditField::BtPin => self.m.qbt_pin = b,
        }
    }

    /// Read the background pictures' thumbnails on a worker (a 4K picture takes ~50 ms to decode).
    fn load_thumbs(&self) {
        let bg = &self.m.status.background;
        let mut paths: Vec<String> = bg.history.iter().take(6).cloned().collect();
        if !bg.current.is_empty() {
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

    /// Read the recent files on a worker (Everything can take a moment); the page repaints when they arrive.
    fn load_recent(&self) {
        let slot = self.recent_slot.clone();
        let apps = self.m.apps.clone();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            // Start's Recently added (apps), then the search page's recent files
            let fresh = rtbcore::apps::recently_installed(&apps, RECENT_N);
            if let Ok(mut g) = NEW_APPS.lock() {
                *g = Some(fresh);
            }
            let v = recent_files(RECENT_N);
            if let Ok(mut s) = slot.lock() {
                *s = Some(v);
            }
            let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = PostMessageW(Some(h), WM_RECENT, WPARAM(0), LPARAM(0));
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
        self.commit_rename();
        self.drop_drag_state();
        if self.kind() == Some(PanelKind::Settings) && self.panel.as_ref().is_some_and(|p| p.drag.is_some()) {
            self.m.cfg.save();
        }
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
        self.m.ctx = None;
        self.m.hover = None;
        self.m.pressed = None;
        self.m.look_of = None;
        self.mark_page_buttons();
    }

    /// Search is the Start page's own search (Sajjad 2026-11-28: no second search window): the Search button and
    /// Win+S open Start in its search view, and close it when that view is already open.
    fn toggle_search(&mut self, bar: usize) {
        // "Search page: Centre": only a search box in the middle, its results under it (Sajjad 2026-11-28); the
        // Start page with its pins, recents and footer is only for "Bottom"
        if self.m.cfg.launcher_center {
            if self.panel.as_ref().is_some_and(|p| p.kind == PanelKind::Launcher && p.bar == bar) {
                self.close_panel();
                return;
            }
            self.open_panel(PanelKind::Launcher, bar);
            self.paint_panel();
            self.mark_page_buttons();
            return;
        }
        let here = self.panel.as_ref().is_some_and(|p| p.kind == PanelKind::Start && p.bar == bar);
        if here && self.m.start_view == StartView::Search {
            self.close_panel();
            return;
        }
        if !here {
            // a page opened from Search sits where "Search page" says from its first frame, and comes out of the
            // Search button (it never jumps while open)
            self.m.open_from_search = true;
            self.open_panel(PanelKind::Start, bar);
            self.m.open_from_search = false;
        }
        self.start_view(StartView::Search);
        self.paint_panel();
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
        let base_t = if self.kind() == Some(PanelKind::Start) { crate::pages::start_theme(&self.m) } else { bar_theme(&self.m) };
        let Some(p) = self.panel.as_mut() else { return };
        let has_shadow = p.surf.glass.is_some() && !matches!(p.kind, PanelKind::Tip(_) | PanelKind::Preview(_));
        let t = Theme { glass_shadow: if has_shadow { base_t.glass_shadow } else { 0.0 }, ..base_t };
        let Some(b) = self.bars.get(p.bar) else { return };
        let s = b.mon.scale();
        let (w, h) = ((b.mon.rect.right - b.mon.rect.left) as f32, (b.mon.rect.bottom - b.mon.rect.top) as f32);
        // islands in panel (monitor) coordinates
        let off_y = (b.origin.1 - p.origin.1) as f32;
        let shift = |r: R| R::new(r.x, r.y + off_y, r.w, r.h);
        // pages open where the islands are when out (never at one that slides, or at a handle)
        let hit_rect = |want: Hit| b.lay.rest_hit(want).map(shift);
        // the in-page menu opened or closed since the last frame: its motion starts
        let now = std::time::Instant::now();
        match (&self.m.ctx, self.m.ctx_last.is_some()) {
            (Some(c), had) => {
                if !had {
                    self.m.ctx_t0 = Some(now);
                    self.m.ctx_out = None;
                    start_anim();
                }
                self.m.ctx_last = Some(c.clone());
            }
            (None, true) => {
                self.m.ctx_out = self.m.ctx_last.take().map(|c| (c, now));
                start_anim();
            }
            (None, false) => {}
        }
        if self.m.ctx_out.as_ref().is_some_and(|(_, t)| t.elapsed().as_secs_f32() > 0.2) {
            self.m.ctx_out = None;
        }
        // motion: a page grows out of the button it belongs to and fades in (a soft landing), and goes back into
        // it when it closes; one without a button only fades
        let k = (p.born.elapsed().as_secs_f32() / OPEN_S).min(1.0);
        let grow_in = 1.0 - (1.0 - k).powi(4);
        let mut ease = (k / 0.55).min(1.0);
        let mut grow = grow_in;
        if let Some(t0) = p.out {
            // closing: back into the button, faster, picking up speed
            let ko = (t0.elapsed().as_secs_f32() / CLOSE_S).min(1.0);
            grow = grow.min(1.0 - ko * ko);
            ease = ease.min(1.0 - ko.powi(3));
        }
        // the blur behind the page comes and goes with the page (a page that only changes keeps it)
        let glass_op = ease;
        // where the page grows from: the point of its edge nearest its button (monitor coordinates)
        let fly = p.from.and_then(|hh| hit_rect(hh).or_else(|| if let Hit::Workspace(i) = hh { hit_rect(Hit::Desk(i)) } else { None })).filter(|_| p.rect.w > 0.0 && grow < 0.999).map(|a| {
            let r = if p.glass_rect.w > 0.0 { p.glass_rect } else { p.rect };
            let cx = within(a.cx(), r.x + 12.0 * s, r.r() - 12.0 * s);
            let cy = if a.cy() >= r.b() { r.b() } else if a.cy() <= r.y { r.y } else { a.cy() };
            (FLY_FROM + (1.0 - FLY_FROM) * grow, cx, cy)
        });
        // the selection plate glides 90 ms to a new item
        self.m.plate = match p.glide {
            Some((from, to, t0)) => {
                let k = (t0.elapsed().as_secs_f32() / (0.09 * ANIM)).min(1.0);
                let e = 1.0 - (1.0 - k).powi(3);
                if k >= 1.0 {
                    p.glide = None;
                    None
                } else {
                    Some(R::new(from.x + (to.x - from.x) * e, from.y + (to.y - from.y) * e, from.w + (to.w - from.w) * e, from.h + (to.h - from.h) * e))
                }
            }
            None => None,
        };
        let shown_plate = self.m.plate;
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
        let mut new_sel: Option<R> = None;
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
            PanelKind::Launcher => {
                // the search field never goes over a bottom bar; with the apps island elsewhere the screen is free
                let bar_top = if b.lay.edge[APPS] == Edge::Bottom { shift(b.lay.rest[APPS]).y } else { h };
                let l = draw_launcher(cv, &t, &mut self.m, &mut p.surf.icons, w, h, s, bar_top, None);
                new_sel = l.sel;
                (l.panel, l.hits, vec![])
            }
            PanelKind::Start => {
                self.m.scr_h = h;
                let l = draw_start(cv, &t, &mut self.m, &mut p.surf.icons, w, s, shift(b.lay.rest[APPS]), None);
                new_sel = l.sel;
                (l.panel, l.hits, vec![])
            }
            PanelKind::Quick => {
                self.m.scr_h = (b.mon.rect.bottom - b.mon.rect.top) as f32;
                let q = draw_quick(cv, &t, &mut self.m, &mut p.surf.icons, shift(b.lay.rest[STATUS]), s, None);
                let (_, mut v) = draw_ctx(cv, &t, &self.m, q.panel, s);
                v.extend(q.hits);
                (q.panel, v, q.sliders)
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
                    BarMenu::Start => hit_rect(Hit::Start),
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
                    Hit::Menu(_) | Hit::Ctx(_) => 10.0 * s,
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
        // a new selection (not the same one moved by scrolling) makes the plate glide from where it was
        let key = (self.m.sel, self.m.start_view.code(), self.m.scope);
        let mut again = false;
        if key != p.sel_key {
            if let (Some(from), Some(to), true) = (shown_plate.or(p.sel_rect), new_sel, p.sel_key.0 != usize::MAX && p.sel_key.1 == key.1 && p.sel_key.2 == key.2) {
                if from != to {
                    // draw again at once from the old place (no one-frame jump to the new one)
                    p.glide = Some((from, to, std::time::Instant::now()));
                    again = true;
                    start_anim();
                }
            }
            p.sel_key = key;
        }
        p.sel_rect = new_sel;
        // the window follows the panel: when Win11 shaped glass is active, add a transparent shadow margin around
        // the glass plate (clamped to screen bounds and never overlapping the taskbar strip below)
        p.glass_rect = panel_r;
        let want = if has_shadow && panel_r.w > 0.0 {
            let side = (20.0 * s).ceil();
            let top_m = (14.0 * s).ceil();
            let bar_top = (b.origin.1 - p.origin.1) as f32 + b.lay.apps_isl.y.min(b.lay.status_isl.y);
            let bot_lim = if panel_r.b() <= bar_top + 1.0 { (bar_top - panel_r.b() - 1.0).max(0.0) } else { (h - panel_r.b()).max(0.0) };
            let bot_m = (24.0 * s).ceil().min(bot_lim);
            let x0 = (panel_r.x - side).floor().max(0.0);
            let y0 = (panel_r.y - top_m).floor().max(0.0);
            let x1 = (panel_r.r() + side).ceil().min(w);
            let y1 = (panel_r.b() + bot_m).ceil().min(h);
            R::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0))
        } else {
            R::new(panel_r.x.floor(), panel_r.y.floor(), panel_r.w.ceil(), panel_r.h.ceil())
        };
        let (mx, my) = (b.mon.rect.left, b.mon.rect.top);
        let rise = 0;
        // the page's corner radius, as its glass is drawn
        let rad = match p.kind {
            PanelKind::Launcher => crate::pages::LAUNCH_RAD,
            PanelKind::Start => self.m.cfg.st.radius as f32,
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
        if again {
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
            let (blur, transp) = if p.kind == PanelKind::Start { (crate::pages::start_blur(&self.m), crate::pages::st_transp(&self.m)) } else { (self.m.cfg.blur, self.m.cfg.transp) };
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
    }

    fn tick(&mut self) {
        if self.device_lost {
            self.rebuild_device();
        }
        self.shell_check();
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
            self.m.win_badges = tray::badges();
        }
        self.live_icon_age = self.live_icon_age.wrapping_add(1);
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

    /// Pictures of windows that closed go once there are many (a day with hundreds of windows kept them all).
    fn forget_old_icons(&mut self) {
        if self.m.icons.len() < 600 {
            return;
        }
        let open: Vec<String> = self.m.windows.iter().map(|w| w.hwnd.to_string()).collect();
        // Live keys hold HICONs, not HWNDs. Evicting active icons here caused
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
        for b in &mut self.bars {
            let hide = full == Some(b.mon.handle);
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
        (k == LEFT && c.left >= 2) || c.auto_hide || (b.maxed && c.gives_way(k))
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
        let carried = self.m.ddrag.is_some() || self.drag_pin.is_some() || self.drag_run.is_some() || self.m.dock_drop.is_some();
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
                let keep = !gone && (here || focused || calls || (k == STATUS && self.m.sign_say.is_some()) || page == Some((i, k)) || (k == APPS && carried));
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
    fn check_maximized(&mut self) {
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

    /// Focus a bar island (`Win+T` -> APPS, `Win+B` -> STATUS); pressing `Win+T` again cycles items.
    fn focus_bar(&mut self, bar: usize, island: usize) {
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
            Hit::Start => self.open_panel(PanelKind::Start, i),
            Hit::Search => self.toggle_search(i),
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
            Hit::QSettings => self.open_panel(PanelKind::Settings, i),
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
        if let Some(tg) = id.and_then(|id| self.m.apps.iter().find(|a| a.id == id)).map(|a| if a.path.is_empty() { a.launch_target() } else { a.path.clone() }) {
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
            let fg = unsafe { GetForegroundWindow().0 as isize };
            let pos = d.windows.iter().position(|w| *w == fg).map(|p| (p + 1) % d.windows.len()).unwrap_or(0);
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

    /// Keyboard navigation for in-page context menus (`m.ctx`), all bar/app menus, and all panels (G6).
    fn handle_panel_kb(&mut self, k: VIRTUAL_KEY, shift: bool) -> bool {
        let Some(kind) = self.kind() else { return false };
        // 1. In-page context menu (`m.ctx`): Arrows / Tab / Enter / Space / Esc (including chip rows)
        if let Some(ctx) = self.m.ctx.clone() {
            let is_chip_row = |i: usize| ctx.rows.get(i).is_some_and(|r| matches!(r.2, CtxAct::Chips(_)));
            let ctx_hits: Vec<(R, Hit)> = self
                .panel
                .as_ref()
                .map(|p| {
                    p.hits
                        .iter()
                        .copied()
                        .filter(|(_, hh)| match *hh {
                            Hit::CtxChip(..) => true,
                            Hit::Ctx(i) => !is_chip_row(i),
                            _ => false,
                        })
                        .collect()
                })
                .unwrap_or_default();
            match k {
                VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_TAB => {
                    let delta = if matches!(k, VK_UP | VK_LEFT) || (k == VK_TAB && shift) { -1 } else { 1 };
                    let cur = self.m.panel_focus.filter(|h| matches!(h, Hit::Ctx(_) | Hit::CtxChip(..)));
                    if cur.is_none() {
                        self.m.panel_focus_snap = true;
                    }
                    self.m.panel_focus = crate::kbnav::step_linear(&ctx_hits, cur, delta);
                    self.paint_panel();
                    return true;
                }
                VK_RETURN | VK_SPACE => {
                    let target = self
                        .m
                        .panel_focus
                        .filter(|h| matches!(h, Hit::Ctx(_) | Hit::CtxChip(..)))
                        .or_else(|| ctx_hits.first().map(|(_, h)| *h));
                    match target {
                        Some(Hit::CtxChip(i, c)) => {
                            self.panel_click(Hit::CtxChip(i, c), 0.0);
                        }
                        Some(Hit::Ctx(idx)) => {
                            self.m.panel_focus = None;
                            self.ctx_click(idx);
                        }
                        _ => {
                            self.m.panel_focus = None;
                            self.m.ctx = None;
                            self.paint_panel();
                        }
                    }
                    return true;
                }
                VK_ESCAPE => {
                    self.m.ctx = None;
                    self.m.panel_focus = None;
                    self.paint_panel();
                    return true;
                }
                _ => return false,
            }
        }

        // Start & Search keep their existing rich navigation (only Space/Tab handled there)
        if matches!(kind, PanelKind::Start | PanelKind::Launcher) {
            return false;
        }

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
                                (PanelKind::Settings, 0) => self.m.cfg.strength as f32 / 100.0,
                                (PanelKind::Settings, 1) => self.m.cfg.transp as f32 / 100.0,
                                (PanelKind::Settings, 2) => self.m.cfg.st.tint.unwrap_or(self.m.cfg.strength) as f32 / 100.0,
                                (PanelKind::Settings, 3) => self.m.cfg.st.transp.unwrap_or(self.m.cfg.transp) as f32 / 100.0,
                                (PanelKind::Quick, 0) if self.m.qpage == QPage::Sound => self.m.status.volume as f32 / 100.0,
                                (PanelKind::Quick, k) if self.m.qpage == QPage::Sound => self.m.qdata.sessions.get(k - 1).map(|x| x.volume).unwrap_or(50) as f32 / 100.0,
                                (PanelKind::Quick, 0) => self.m.status.brightness.unwrap_or(50) as f32 / 100.0,
                                (PanelKind::Quick, 1) => self.m.status.volume as f32 / 100.0,
                                _ => 0.5,
                            };
                            let next = (cur + if k == VK_RIGHT { 0.05 } else { -0.05 }).clamp(0.0, 1.0);
                            self.panel_click(Hit::QSlider(idx), sr.x + sr.w * next);
                            if kind == PanelKind::Settings {
                                self.m.cfg.save();
                            }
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
                        self.m.ctx = self.ctx_for(hit, R::new(rect.x + 8.0, rect.cy(), 0.0, 0.0));
                        self.m.panel_focus = None;
                        self.paint_panel();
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
        let fg = unsafe { GetForegroundWindow().0 as isize };
        unsafe {
            if d.windows.len() == 1 && d.windows[0] == fg && !page_was_open {
                let _ = ShowWindowAsync(HWND(fg as *mut _), SW_MINIMIZE);
                return;
            }
            let pos = d.windows.iter().position(|w| *w == fg).map(|p| if page_was_open { p } else { (p + 1) % d.windows.len() }).unwrap_or(0);
            let h = HWND(d.windows[pos] as *mut _);
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            SwitchToThisWindow(h, true);
        }
    }

    fn act_hit(&mut self, hit: &search::Hit, second: bool) -> bool {
        match hit.kind {
            "app" => {
                // Ctrl+Enter: show the program in File Explorer
                match self.m.apps.iter().find(|a| a.id == hit.target).map(|a| a.path.clone()).filter(|p| second && !p.is_empty()) {
                    Some(p) => reveal(&p),
                    None => {
                        launch_bg(&hit.target);
                    }
                }
            }
            "window" => {
                if let Ok(h) = hit.target.parse::<isize>() {
                    let h = HWND(h as *mut _);
                    unsafe {
                        // (closing is the row's own button; Ctrl+Enter never closes a window by surprise)
                        if IsIconic(h).as_bool() {
                            let _ = ShowWindowAsync(h, SW_RESTORE);
                        }
                        SwitchToThisWindow(h, true);
                    }
                }
            }
            "file" => {
                if second {
                    reveal(&hit.target);
                } else {
                    shell_open(&hit.target);
                }
            }
            "setting" => {
                let st = self.m.status.clone();
                let nums: Option<u32> = self.m.query.text.split_whitespace().filter_map(|w| util::to_ascii_digits(w).trim_end_matches('%').parse().ok()).next();
                let on_word = self.m.query.text.split_whitespace().any(|w| w.eq_ignore_ascii_case("on") || w == "روشن");
                let off_word = self.m.query.text.split_whitespace().any(|w| w.eq_ignore_ascii_case("off") || w == "خاموش");
                let flip = move |cur: bool| if on_word { true } else if off_word { false } else { !cur };
                let target = hit.target.clone();
                let qtext = self.m.query.text.clone();
                // a page or tool opens and the search closes; a switch stays to show its new state
                let page = rtbcore::setcat::find(&target).is_some() && (second || !rtbcore::setcat::is_toggle(&target));
                // on a worker (a radio takes 1-3 s); the page repaints when the new status is read
                on_worker(self.status_slot.clone(), move || {
                    let r = match target.as_str() {
                        _ if second && rtbcore::setcat::find(&target).is_some() => rtbcore::setcat::act(&target, "", true, Mode::Apply),
                        _ if second => settings::find(&target).map(|s| settings::open_uri(s.uri, Mode::Apply)).unwrap_or(Err(String::new())),
                        "dark" => settings::set_dark_mode(flip(st.dark), Mode::Apply),
                        "mute" => audio::set_mute(flip(st.muted), Mode::Apply),
                        "volume" => match nums {
                            Some(n) => audio::set_volume(n, Mode::Apply),
                            None => settings::open_uri("ms-settings:sound", Mode::Apply),
                        },
                        "brightness" => match nums {
                            Some(n) => settings::set_brightness(n, Mode::Apply),
                            None => settings::open_uri("ms-settings:display", Mode::Apply),
                        },
                        "wifi" => settings::set_radio("wifi", flip(st.wifi_radio == Some(true)), Mode::Apply),
                        "bluetooth" => settings::set_radio("bluetooth", flip(st.bt_radio == Some(true)), Mode::Apply),
                        "proxy" => settings::set_proxy(flip(st.proxy_on), None, Mode::Apply),
                        "keyboard" => settings::next_keyboard_language(Mode::Apply),
                        // every Windows settings page, classic tool and in-place switch (setcat)
                        id if rtbcore::setcat::find(id).is_some() => rtbcore::setcat::act(id, &qtext, false, Mode::Apply),
                        id => settings::find(id).map(|s| settings::open_uri(s.uri, Mode::Apply)).unwrap_or(Err(String::new())),
                    };
                    if let Err(e) = r {
                        taskbar::log(&format!("setting {target}: {e}"));
                    }
                });
                return page; // a switch keeps the launcher open to show the new state
            }
            "action" => {
                let _ = settings::power_action(&hit.target, Mode::Apply);
            }
            "ai" => {
                self.ask_ai();
                return false;
            }
            "web" => web_search(&self.m.query.text),
            // the calendar answer: the calendar page
            "answer" => {
                let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
                self.close_panel();
                self.open_calendar(bar);
                return false;
            }
            _ => {}
        }
        true
    }

    /// AI search for the text in the box (Shift+Enter or the "Ask AI" row): on a worker; the answer comes back as
    /// WM_AISEARCH and is kept only while the same text is still there.
    fn ask_ai(&mut self) {
        let q = self.m.results.query.trim().to_string();
        if q.chars().count() < 2 || self.m.results.ai_busy {
            return;
        }
        if !rtbcore::aiweb::available() {
            self.m.results.ai_note = rtbcore::aiweb::NEEDS_SIGN_IN.into();
            self.paint_panel();
            return;
        }
        self.m.results.ai_busy = true;
        self.m.results.ai_note = String::new();
        let apps = self.m.apps.clone();
        std::thread::spawn(move || {
            let _c = util::Com::init();
            let r = rtbcore::aisearch::ask(&q, &apps).map(|a| (a.hits, a.note, a.by));
            if let Err(e) = &r {
                taskbar::log(&format!("AI search: {e}"));
            }
            if let Ok(mut s) = AI_SEARCH.lock() {
                *s = Some((q, r));
            }
            let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = PostMessageW(Some(h), WM_AISEARCH, WPARAM(0), LPARAM(0));
            }
        });
        self.paint_panel();
    }

    /// The sign-in window of an AI site (`rtb ai-login`, its own process, no console) or a sign-out (`rtb ai-logout`:
    /// the kept session and the window's cookies go). One at a time; Settings reads the sign-ins again after.
    fn ai_sign(&mut self, p: rtbcore::aiweb::Provider, sign_in: bool) {
        // a test copy never opens the real sites nor forgets a real sign-in
        if std::env::var_os("RTB_SELFTEST").is_some() {
            taskbar::log(&format!("AI {} {} (self-test: not run)", if sign_in { "sign-in" } else { "sign-out" }, p.id()));
            return;
        }
        if AI_SIGNING.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(rtb) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("rtb.exe"))).filter(|r| r.is_file()) else {
            taskbar::log("AI sign-in: rtb.exe is not next to the bar");
            AI_SIGNING.store(false, Ordering::SeqCst);
            return;
        };
        let mut cmd = std::process::Command::new(rtb);
        cmd.arg(if sign_in { "ai-login" } else { "ai-logout" }).arg(p.id()).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        {
            use std::os::windows::process::CommandExt;
            // no console window; the sign-in window is its own
            cmd.creation_flags(0x0800_0000);
        }
        let what = if sign_in { "sign-in" } else { "sign-out" };
        std::thread::spawn(move || {
            match cmd.spawn() {
                Ok(mut c) => {
                    let r = c.wait();
                    taskbar::log(&format!("AI {what} {}: {r:?}", p.id()));
                }
                Err(e) => taskbar::log(&format!("AI {what} {}: {e}", p.id())),
            }
            AI_SIGNING.store(false, Ordering::SeqCst);
            let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = PostMessageW(Some(h), WM_AISEARCH, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn kind(&self) -> Option<PanelKind> {
        self.panel.as_ref().map(|p| p.kind)
    }

    /// Enter (or a click) on the selected thing of the Start page or the search page.
    fn launcher_enter(&mut self, second: bool) {
        if let Some(c) = &self.m.results.calc {
            // only where its card shows (the All scope)
            if !self.m.query.text.trim().is_empty() && self.m.sel == 0 && self.m.scope == 0 && self.searching() {
                copy_text(&c.text);
                remember_search(&mut self.m.searches, &self.m.query.text);
                self.close_panel();
                return;
            }
        }
        if self.kind() == Some(PanelKind::Start) && self.m.start_view != StartView::Search {
            // the home view: the selected tile or row starts, as with a click
            if let Some((_, hit, _)) = self.m.start_nav.get(self.m.sel).cloned().filter(|_| self.m.sel_on) {
                self.panel_click(hit, 0.0);
            }
            return;
        }
        if self.m.query.text.trim().is_empty() {
            // nothing typed (or only spaces): nothing to open (the centred search box shows no recent files)
            return;
        }
        let hits = flat_hits(&self.m);
        if hits.is_empty() {
            // nothing found: the one row is "Search the web"
            web_search(&self.m.query.text);
            remember_search(&mut self.m.searches, &self.m.query.text);
            self.close_panel();
            return;
        }
        let Some(h) = hits.get(self.m.sel).cloned() else { return };
        if h.kind == "action" && ["restart", "shutdown", "signout", "sleep"].contains(&h.target.as_str()) && self.m.armed.as_deref() != Some(h.target.as_str()) {
            // these need a second Enter; the card turns red and asks
            self.m.armed = Some(h.target.clone());
            return;
        }
        remember_search(&mut self.m.searches, &self.m.query.text);
        if self.act_hit(&h, second) {
            self.close_panel();
        } else {
            self.refresh_status_now();
        }
    }

    /// Run a row of an in-page menu or a quick action. Returns true when the page should close.
    fn do_act(&mut self, act: CtxAct) -> bool {
        match act {
            CtxAct::Launch(id) => {
                launch_bg(&id);
                true
            }
            CtxAct::RunAdmin(id) => {
                let target = self.m.apps.iter().find(|a| a.id == id).map(|a| if a.path.is_empty() { a.launch_target() } else { a.path.clone() });
                let Some(tg) = target.filter(|t| !t.is_empty()) else { return false };
                let w = util::wide(&tg);
                shell_bg("runas", w);
                true
            }
            CtxAct::Locate(x) => {
                // an app id (its program file) or a path
                let path = match self.m.apps.iter().find(|a| a.id == x) {
                    Some(a) => a.path.clone(),
                    None => x,
                };
                // nothing to show (a Store app): the page stays
                if path.is_empty() {
                    return false;
                }
                reveal(&path);
                true
            }
            CtxAct::PinStart(id) => return self.do_act(CtxAct::Fav(id, true)),
            CtxAct::UnpinStart(id) => {
                self.m.mark("out");
                self.m.cfg.unpin_start(&id);
                self.start_done(format!("{} is in All apps only", self.m.app_label(&id)));
                false
            }
            CtxAct::Fav(id, on) => {
                self.m.mark("pin");
                self.m.cfg.set_fav(&id, on);
                self.start_done(format!("{} is {}", self.m.app_label(&id), if on { "pinned" } else { "unpinned" }));
                false
            }
            CtxAct::HideApp(id) => {
                self.m.mark("hide");
                self.m.cfg.st.hide.push(id.clone());
                self.m.cfg.st.favs.retain(|x| *x != id);
                self.start_done(format!("{} is hidden from Start", self.m.app_label(&id)));
                false
            }
            CtxAct::Look(id) => {
                self.look_open(&id);
                false
            }
            CtxAct::Colour(item, k) => {
                self.m.mark("colour");
                if k == 0 {
                    self.m.cfg.st.colour.remove(&item);
                } else {
                    self.m.cfg.st.colour.insert(item, k);
                }
                self.start_done("Colour changed".into());
                false
            }
            CtxAct::Order(k) => {
                self.m.mark("order");
                self.m.cfg.st.sort = k.min(2);
                self.start_done(["Most used first", "Sorted by name", "Your own order"][k.min(2) as usize].into());
                false
            }
            CtxAct::Wide(key, on) => {
                self.m.mark("width");
                self.m.cfg.st.wide.retain(|x| *x != key);
                if on {
                    self.m.cfg.st.wide.push(key);
                }
                self.start_done("Section moved".into());
                false
            }
            CtxAct::AllSide(k) => {
                self.m.mark("side");
                self.m.cfg.st.opens_all = k == 2;
                self.m.cfg.show_section(SEC_ALL);
                if k < 2 {
                    self.m.cfg.start_all_right = k == 1;
                }
                self.m.all_wide = k == 2;
                self.start_done("All apps moved".into());
                false
            }
            CtxAct::OpenAll(name) => {
                for id in self.m.folder_list(&name) {
                    launch_bg(&id);
                }
                true
            }
            CtxAct::NewGroup(item) => {
                self.m.mark("group");
                let gi = self.m.cfg.move_item(&item, None, 0);
                self.start_done("New group".into());
                self.m.open_folder = None;
                self.m.sec_target = 1e6;
                self.rename_group_start(gi);
                false
            }
            CtxAct::MoveMenu(id) => {
                let at = self.m.ctx_last.as_ref().map(|c| c.anchor).unwrap_or_default();
                let mine = self.m.cfg.folder_of(&id);
                let mut rows: Vec<(String, u32, CtxAct)> = vec![];
                for (gi, g) in self.m.cfg.groups().iter().enumerate() {
                    if gi > 0 {
                        rows.push((String::new(), 0, CtxAct::Separator));
                    }
                    rows.push((g.0.clone(), 0xF168, CtxAct::ToGroup(id.clone(), gi)));
                    for f in g.1.iter().filter_map(|x| x.strip_prefix(FOLDER)).filter(|f| mine.as_deref() != Some(*f)) {
                        rows.push((f.to_string(), g::FOLDER, CtxAct::AddToFolder(id.clone(), f.to_string())));
                    }
                }
                // a menu longer than the page: the groups only
                if rows.len() > 18 {
                    rows.retain(|x| matches!(x.2, CtxAct::ToGroup(..)));
                }
                rows.push((String::new(), 0, CtxAct::Separator));
                rows.push(("New group".into(), g::ADD, CtxAct::NewGroup(id)));
                self.m.ctx = Some(Ctx { rows, anchor: at, armed: None });
                false
            }
            CtxAct::ToGroup(id, gi) => {
                self.m.mark("move");
                let n = self.m.cfg.groups().get(gi).map(|g| (g.0.clone(), g.1.len())).unwrap_or_default();
                self.m.cfg.move_item(&id, Some(gi), n.1);
                self.start_done(format!("{} is in {}", self.item_name(&id), n.0));
                false
            }
            CtxAct::SwitchTo(id) => {
                let hw = self.m.apps.iter().find(|a| a.id == id).and_then(|a| {
                    let k = a.group_key();
                    self.m.windows.iter().find(|w| w.group == k || (!w.aumid.is_empty() && w.aumid == a.id) || (!a.path.is_empty() && w.exe.eq_ignore_ascii_case(&a.path))).map(|w| w.hwnd)
                });
                match hw {
                    Some(h) => unsafe {
                        let h = HWND(h as *mut _);
                        if IsIconic(h).as_bool() {
                            let _ = ShowWindowAsync(h, SW_RESTORE);
                        }
                        SwitchToThisWindow(h, true);
                    },
                    None => launch_bg(&id),
                }
                true
            }
            CtxAct::PageSize(k) => {
                self.set_option(62, k);
                false
            }
            CtxAct::Chips(_) => false,
            CtxAct::PinBar(id) => {
                if !self.m.cfg.pins.contains(&id) {
                    self.m.cfg.pins.push(id);
                    self.m.cfg.pins_set = true;
                    self.m.cfg.save();
                }
                for i in 0..self.bars.len() {
                    self.paint_bar(i);
                }
                false
            }
            CtxAct::UnpinBar(id) => {
                self.m.cfg.pins.retain(|p| *p != id);
                self.m.cfg.pins_set = true;
                self.m.cfg.save();
                for i in 0..self.bars.len() {
                    self.paint_bar(i);
                }
                false
            }
            CtxAct::OpenPath(p) => {
                shell_open(&p);
                true
            }
            CtxAct::CopyPath(p) => {
                copy_text(&p);
                false
            }
            CtxAct::Power(w) => {
                if let Err(e) = settings::power_action(w, Mode::Apply) {
                    taskbar::log(&format!("power {w}: {e}"));
                }
                true
            }
            CtxAct::CloseWindow(h) => {
                if h != 0 {
                    unsafe {
                        let _ = PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                false
            }
            CtxAct::AppSettings(id) => {
                // a Store app's own page (Advanced options); Windows opens the list when it does not know the app
                let pfn = id.split('!').next().unwrap_or("").to_string();
                shell_open(&format!("ms-settings:appsfeatures-app?{pfn}"));
                true
            }
            CtxAct::Uninstall(id) => {
                if let Some(app) = self.m.apps.iter().find(|a| a.id == id).cloned() {
                    std::thread::spawn(move || {
                        let _c = util::Com::init();
                        let r = rtbcore::apps::uninstall(&app, false);
                        taskbar::log(&format!("uninstall {}: {r:?}", app.name));
                    });
                }
                true
            }
            CtxAct::OpenSettings(id) => {
                if let Some(x) = settings::find(&id) {
                    let _ = settings::open_uri(x.uri, Mode::Apply);
                }
                true
            }
            CtxAct::AddToFolder(id, name) => {
                self.m.mark("move");
                self.m.cfg.add_to_folder(&id, &name);
                self.start_done(format!("{} is in {name}", self.m.app_label(&id)));
                false
            }
            CtxAct::RemoveFromFolder(id, name) => {
                // out of the folder, loose in its group right after it
                self.m.mark("move");
                self.m.cfg.remove_from_folder(&id, &name);
                if !self.m.cfg.start_folders.iter().any(|f| f.0 == name) {
                    self.m.open_folder = None;
                }
                self.start_done(format!("{} is out of {name}", self.m.app_label(&id)));
                false
            }
            CtxAct::Ungroup(name) => {
                self.m.mark("ungroup");
                self.m.cfg.ungroup(&name);
                self.m.open_folder = None;
                self.start_done(format!("{name} is taken apart"));
                false
            }
            CtxAct::RenameFolder(name) => {
                // the folder opens with its name as a text box
                if self.m.cfg.start_folders.iter().any(|f| f.0 == name) {
                    self.show_folder(&name);
                    self.m.rename_key = Some(format!("{FOLDER}{name}"));
                    self.m.renaming = Some(rename_field(&name));
                }
                false
            }
            CtxAct::FolderSize(name, k) => {
                self.m.mark("width");
                self.m.cfg.set_fsize(&name, k);
                self.start_done(format!("{name} is {}", if k == AUTO { "as wide as it needs".to_string() } else if k == 0 { "small".into() } else { format!("{} wide", k + 1) }));
                false
            }
            CtxAct::RenameGroup(gi) => {
                self.rename_group_start(gi);
                false
            }
            CtxAct::HideSection(key) => {
                self.m.mark("section");
                self.m.cfg.hide_section(&key);
                self.start_done(format!("{} is hidden", sec_title(&key)));
                false
            }
            CtxAct::EditLayout => {
                self.set_edit(true);
                false
            }
            CtxAct::BgFit(p) => {
                self.m.status.background.position = p;
                on_worker(self.status_slot.clone(), move || {
                    let _ = settings::set_wallpaper_position(p, Mode::Apply);
                });
                false
            }
            CtxAct::SortFolders => {
                let apps = self.m.apps.clone();
                self.m.mark("sort");
                let n = self.m.cfg.sort_into_folders(&apps, false, false);
                taskbar::log(&format!("start: {n} apps sorted into folders"));
                self.start_done(if n == 1 { "1 app sorted into a folder".into() } else { format!("{n} apps sorted into folders") });
                false
            }
            CtxAct::Separator => false,
        }
    }

    /// The in-page menu for a thing on the Start page or the search page (right-click, power), at `at`.
    fn ctx_for(&self, hit: Hit, at: R) -> Option<Ctx> {
        let m = &self.m;
        let sep = || (String::new(), 0, CtxAct::Separator);
        let row = |l: &str, gl: u32, a: CtxAct| (l.to_string(), gl, a);
        // an app: open it; what to do with it on Start; what Windows offers
        let app_rows = |id: &str| {
            let a = m.apps.iter().find(|a| a.id == id);
            let id = id.to_string();
            let mut v = vec![];
            if crate::startlay::running(m).contains(&id) {
                v.push(row("Go to its window", g::WINDOW, CtxAct::SwitchTo(id.clone())));
                v.push(row("New window", g::NEW_WINDOW, CtxAct::Launch(id.clone())));
            } else {
                v.push(row("Open", g::OPEN_EXT, CtxAct::Launch(id.clone())));
            }
            // a Store app has no program file to show; a packaged desktop program (Terminal) still runs as administrator
            if a.is_some_and(|a| !a.path.is_empty() || a.desktop) {
                v.push(row("Run as administrator", g::ADMIN, CtxAct::RunAdmin(id.clone())));
            }
            if a.is_some_and(|a| !a.path.is_empty()) {
                v.push(row("Open file location", g::FOLDER, CtxAct::Locate(id.clone())));
            }
            // its own recent files, as in its jump list: a worker reads them, they join the open menu (WM_RECENT)
            {
                let id = id.clone();
                std::thread::spawn(move || {
                    let _c = util::Com::init();
                    let v = rtbcore::apps::recent_items(&id, 4);
                    if v.is_empty() {
                        return;
                    }
                    if let Ok(mut g) = CTX_RECENT.lock() {
                        *g = Some((id, v));
                    }
                    let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                    unsafe {
                        let _ = PostMessageW(Some(h), WM_RECENT, WPARAM(0), LPARAM(0));
                    }
                });
            }
            v.push(sep());
            let fav = m.cfg.is_fav(&id);
            v.push(row(if fav { "Unpin from Start" } else { "Pin to Start" }, if fav { g::UNPIN } else { g::PIN }, CtxAct::Fav(id.clone(), !fav)));
            let on_bar = m.cfg.pins.contains(&id);
            v.push(if on_bar { row("Unpin from taskbar", g::UNPIN, CtxAct::UnpinBar(id.clone())) } else { row("Pin to taskbar", g::PIN, CtxAct::PinBar(id.clone())) });
            v.push(row("Move to\u{2026}", 0xE8DE, CtxAct::MoveMenu(id.clone())));
            if let Some(f) = m.cfg.folder_of(&id) {
                v.push((format!("Take out of {f}"), 0xE8C6, CtxAct::RemoveFromFolder(id.clone(), f)));
            }
            v.push(row("Name and icon\u{2026}", 0xE70F, CtxAct::Look(id.clone())));
            v.push(row("Hide from Start", 0xED1A, CtxAct::HideApp(id.clone())));
            v.push(sep());
            if a.is_some_and(|a| a.packaged) {
                v.push(row("App settings", g::SETTINGS, CtxAct::AppSettings(id.clone())));
            }
            v.push(row("Uninstall\u{2026}", g::DELETE, CtxAct::Uninstall(id)));
            v
        };
        let file_rows = |rc: &Recent| {
            let mut v = vec![row("Open", g::OPEN_EXT, CtxAct::OpenPath(rc.lnk.clone()))];
            if !rc.target.is_empty() {
                v.push(row("Open file location", g::FOLDER, CtxAct::Locate(rc.target.clone())));
                v.push(row("Copy path", 0xE8C8, CtxAct::CopyPath(rc.target.clone())));
            }
            v
        };
        let colours = |item: &str| {
            let now = m.cfg.st.colour.get(item).copied().unwrap_or(0);
            CtxAct::Chips((0..=COLOURS.len() as u8).map(|k| (String::new(), now == k, CtxAct::Colour(item.to_string(), k))).collect())
        };
        let order = || CtxAct::Chips(["Use", "Name", "Own"].iter().enumerate().map(|(k, l)| (l.to_string(), m.cfg.st.sort as usize == k, CtxAct::Order(k as u8))).collect());
        // a folder: how wide its card is, its colour, the order inside; its name; open or take apart
        let folder_menu = |name: &str| {
            let now = m.cfg.fsize(name);
            let mut sizes = vec![("Auto".to_string(), now == AUTO, CtxAct::FolderSize(name.to_string(), AUTO)), ("Small".to_string(), now == 0, CtxAct::FolderSize(name.to_string(), 0))];
            sizes.extend((1..=4u8).map(|k| ((k + 1).to_string(), now == k, CtxAct::FolderSize(name.to_string(), k))));
            let mut v = vec![row("Width", 0, CtxAct::Chips(sizes)), row("Colour", 0, colours(&format!("{FOLDER}{name}"))), row("Order", 0, order()), sep()];
            v.push(row("Rename", 0xE8AC, CtxAct::RenameFolder(name.to_string())));
            v.push(row("Move to a new group", g::ADD, CtxAct::NewGroup(format!("{FOLDER}{name}"))));
            let n = m.folder_list(name).len();
            if (2..=8).contains(&n) {
                v.push((format!("Open all {n} apps"), g::OPEN_EXT, CtxAct::OpenAll(name.to_string())));
            }
            v.push(sep());
            v.push(row("Take the folder apart", 0xE8C6, CtxAct::Ungroup(name.to_string())));
            v
        };
        let size = || {
            let now = page_step(&m.cfg.st);
            CtxAct::Chips(["Small", "Normal", "Large"].iter().enumerate().map(|(k, l)| (l.to_string(), now == Some(k as u8), CtxAct::PageSize(k as u8))).collect())
        };
        let grp_item = |gi: usize, ii: usize| m.start_grps.iter().find(|x| x.gi == gi).and_then(|x| x.items.get(ii)).cloned();
        let home = self.kind() == Some(PanelKind::Start) && m.start_view == StartView::Home;
        let rows = match hit {
            Hit::Tile(..) | Hit::GSub(..) | Hit::FApp(_) | Hit::AllApp(_) => app_rows(&crate::startlay::hit_app(m, hit)?),
            Hit::GItem(gi, ii) => {
                let item = grp_item(gi, ii)?;
                match item.strip_prefix(FOLDER) {
                    Some(name) => folder_menu(name),
                    None => app_rows(&item),
                }
            }
            Hit::GMore(gi, ii) | Hit::GEdge(gi, ii) => folder_menu(grp_item(gi, ii)?.strip_prefix(FOLDER)?),
            Hit::FTitle | Hit::FCard => folder_menu(m.open_folder.as_deref()?),
            Hit::GTitle(gi) => {
                let name = m.cfg.groups().get(gi)?.0.clone();
                vec![
                    row("Colour", 0, colours(&format!("group:{name}"))),
                    row("Order", 0, order()),
                    sep(),
                    row("Rename", 0xE8AC, CtxAct::RenameGroup(gi)),
                    row("Sort single apps into folders", SORT_GLYPH, CtxAct::SortFolders),
                    sep(),
                    row("Customise Start", 0xE70F, CtxAct::EditLayout),
                ]
            }
            Hit::SecHead(si) | Hit::SecGrip(si) => {
                if si == crate::startlay::ALL_SEC {
                    let now = if m.cfg.st.opens_all { 2 } else { m.cfg.start_all_right as u8 };
                    vec![
                        row("Place", 0, CtxAct::Chips(["Left", "Right", "Whole page"].iter().enumerate().map(|(k, l)| (l.to_string(), now as usize == k, CtxAct::AllSide(k as u8))).collect())),
                        sep(),
                        row("Hide", 0xED1A, CtxAct::HideSection(SEC_ALL.to_string())),
                        row("Customise Start", 0xE70F, CtxAct::EditLayout),
                    ]
                } else {
                    let key = m.start_secs.get(si)?.key.clone();
                    let wide = m.cfg.st.wide.contains(&key);
                    vec![
                        row("Width", 0, CtxAct::Chips(vec![("Column".into(), !wide, CtxAct::Wide(key.clone(), false)), ("Whole page".into(), wide, CtxAct::Wide(key.clone(), true))])),
                        sep(),
                        row("Hide", 0xED1A, CtxAct::HideSection(key)),
                        row("Customise Start", 0xE70F, CtxAct::EditLayout),
                    ]
                }
            }
            // the page itself
            Hit::EditBtn | Hit::PageEdge(..) | Hit::StartField if home => vec![row("Page", 0, size()), sep(), row("Customise Start", 0xE70F, CtxAct::EditLayout)],
            Hit::Recent(j) => file_rows(m.recent.get(j)?),
            // a search result: what Windows offers for its kind
            Hit::Result(i) => {
                let h = flat_hits(m).get(i).cloned()?;
                match h.kind {
                    "app" => app_rows(&h.target),
                    "file" => vec![
                        row("Open", g::OPEN_EXT, CtxAct::OpenPath(h.target.clone())),
                        row("Open file location", g::FOLDER, CtxAct::Locate(h.target.clone())),
                        row("Copy path", 0xE8C8, CtxAct::CopyPath(h.target.clone())),
                    ],
                    "window" => vec![row("Close window", g::CLOSE, CtxAct::CloseWindow(h.target.parse().unwrap_or(0)))],
                    "setting" => vec![row("Open", g::OPEN_EXT, CtxAct::OpenSettings(h.target.clone()))],
                    _ => return None,
                }
            }
            Hit::Foot(k) if k == crate::pages::FOOT_POWER => power_rows(m),
            _ => return None,
        };
        Some(Ctx { rows, anchor: at, armed: None })
    }

    /// A row of the open in-page menu: power rows that end the session ask once more (the row turns red).
    fn ctx_click(&mut self, i: usize) {
        let Some(c) = self.m.ctx.clone() else { return };
        let Some((_, _, act)) = c.rows.get(i).cloned() else { return };
        if act == CtxAct::Separator || matches!(act, CtxAct::Chips(_)) {
            return;
        }
        if matches!(act, CtxAct::Uninstall(_)) && c.armed != Some(i) {
            if let Some(cc) = self.m.ctx.as_mut() {
                cc.armed = Some(i);
            }
            self.paint_panel();
            return;
        }
        if let CtxAct::Power(w) = act {
            if ["restart", "shutdown", "signout"].contains(&w) && c.armed != Some(i) {
                if let Some(cc) = self.m.ctx.as_mut() {
                    cc.armed = Some(i);
                }
                self.paint_panel();
                return;
            }
        }
        // (a menu that leads to another keeps its place)
        self.m.ctx_last = Some(c);
        self.m.ctx = None;
        if self.do_act(act) {
            self.close_panel();
        } else {
            self.paint_panel();
        }
    }

    /// The Start page shows `v` (the middle part slides over).
    fn start_view(&mut self, v: StartView) {
        if self.m.start_view == v {
            return;
        }
        self.commit_rename();
        self.m.open_folder = None;
        let old = self.m.start_view;
        self.m.prev_view = old;
        self.m.start_view = v;
        // the results come in fresh
        self.m.fx.forget_all("rr:");
        // search results replace the page at once (typing must feel instant); the other views slide
        self.m.view_t0 = None;
        self.m.sel = 0;
        self.m.letters = false;
        self.m.ctx = None;
        if v != StartView::Search {
            self.m.query.set("");
            self.m.scope = 0;
            self.m.undo = None;
            self.m.results = search::Results::default();
            self.m.armed = None;
        }
        start_anim();
        self.paint_panel();
        // the open-page mark moves between Start and Search
        if (v == StartView::Search) != (old == StartView::Search) {
            self.mark_page_buttons();
        }
    }

    /// Typing goes to a search: the search page, or the Start page's search view.
    fn searching(&self) -> bool {
        match self.kind() {
            Some(PanelKind::Launcher) => true,
            Some(PanelKind::Start) => self.m.start_view == StartView::Search,
            _ => false,
        }
    }

    /// The app of tile `i` of shown section `si` (as last drawn), and the section's key.
    fn tile_app(&self, si: usize, i: usize) -> Option<(String, String)> {
        let sec = self.m.start_secs.get(si)?;
        Some((sec.key.clone(), sec.ids.get(i)?.clone()))
    }

    /// Folder `name` of group `gi`'s item `ii` (as last drawn).
    fn grp_folder(&self, gi: usize, ii: usize) -> Option<String> {
        self.m.start_grps.iter().find(|x| x.gi == gi)?.items.get(ii)?.strip_prefix(FOLDER).map(String::from)
    }

    /// A folder's apps as the page shows them.
    fn folder_list(&self, name: &str) -> Vec<String> {
        self.m.folder_list(name)
    }

    /// A change of Start is done: saved, said (with its Undo), and the page glides to it.
    fn start_done(&mut self, text: String) {
        self.m.cfg.save();
        self.m.sel = 0;
        self.m.sel_on = false;
        self.m.done(text);
        start_anim();
    }

    /// Back one step (or forward again).
    fn start_undo(&mut self, back: bool) {
        self.commit_rename();
        let m = &mut self.m;
        let ok = if back { m.steps.undo(&mut m.cfg) } else { m.steps.redo(&mut m.cfg) }.is_some();
        m.ctx = None;
        if !ok {
            return;
        }
        if m.open_folder.as_ref().is_some_and(|n| !m.cfg.start_folders.iter().any(|f| f.0 == *n)) {
            m.open_folder = None;
        }
        m.all_wide = m.cfg.st.opens_all;
        m.cfg.save();
        m.toast = Some((if back { "Undone" } else { "Done again" }.into(), std::time::Instant::now(), false));
        m.sel_on = false;
        start_anim();
        self.paint_panel();
    }

    /// What a menu or a message calls an item ("folder:<name>" or an app).
    fn item_name(&self, item: &str) -> String {
        item.strip_prefix(FOLDER).map(String::from).unwrap_or_else(|| self.m.app_label(item))
    }

    /// The card where an app gets its own name and icon, beside the app.
    fn look_open(&mut self, id: &str) {
        self.commit_rename();
        let near = self.m.start_nav.iter().find(|(_, h, _)| crate::startlay::hit_app(&self.m, *h).as_deref() == Some(id)).map(|x| x.0);
        let at = self.m.ctx_last.as_ref().map(|c| c.anchor).or(near).unwrap_or_default();
        self.m.look_of = Some((id.to_string(), at));
        self.m.rename_key = Some(format!("app:{id}"));
        self.m.renaming = Some(rename_field(&self.m.app_label(id)));
        self.m.caret = true;
        start_anim();
    }

    /// An app of Start starts. Ctrl: the page stays for the next one; Shift: as administrator.
    fn start_app(&mut self, id: &str) {
        let (ctrl, shift) = key_mods();
        self.start_app_as(id, ctrl && !shift, shift);
    }
    fn start_app_as(&mut self, id: &str, stay: bool, admin: bool) {
        if self.m.new_apps.iter().any(|x| x.0 == id) && !self.m.cfg.st.seen.iter().any(|x| x == id) {
            self.m.cfg.st.seen.push(id.to_string());
        }
        self.m.cfg.save();
        if admin {
            self.do_act(CtxAct::RunAdmin(id.to_string()));
        } else {
            launch_bg(id);
        }
        if stay {
            self.m.toast = Some((format!("{} is opening", self.m.app_label(id)), std::time::Instant::now(), false));
            start_anim();
            self.paint_panel();
        } else {
            self.close_panel();
        }
    }

    /// The page, or a folder's card, follows the pulled edge.
    fn pull_tick(&mut self, x: f32, y: f32) {
        let s = self.panel.as_ref().and_then(|p| self.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
        if let Some((sx, sy, (x0, y0), (w0, h0))) = self.m.rsz {
            // a page centred over its island grows to both sides; one anchored to the left or right edge grows to one
            let one_side = self.m.pop_edge.vertical() || (!self.m.page_centre && self.m.cfg.apps_left && (self.m.cfg.full || self.m.cfg.isl_pos[APPS].is_none()));
            let two = if one_side { 1.0 } else { 2.0 };
            let st = &mut self.m.cfg.st;
            if sx != 0 {
                st.w = ((w0 + (x - x0) * sx as f32 * two) / s).clamp(PAGE_MIN.0, PAGE_MAX.0).round() as u16;
            }
            if sy != 0 {
                st.h = ((h0 + (y - y0) * sy as f32) / s).clamp(PAGE_MIN.1, PAGE_MAX.1).round() as u16;
            }
            // near the first size it settles there
            if (st.w as f32 - PAGE_W).abs() < 8.0 {
                st.w = 0;
            }
            if (st.h as f32 - PAGE_H).abs() < 8.0 {
                st.h = 0;
            }
        } else if let Some((name, x0, cells, cw)) = self.m.fsz.clone() {
            let n = (cells + (x - x0) / cw).round().clamp(1.0, SIZE_MAX as f32 + 1.0) as u8;
            self.m.cfg.set_fsize(&name, n.max(2) - 1);
        }
        start_anim();
        self.paint_panel();
    }

    fn pull_end(&mut self) {
        if self.m.rsz.take().is_some() {
            self.start_done("Page size changed".into());
        } else if let Some((name, ..)) = self.m.fsz.take() {
            self.start_done(format!("{name} has its own width"));
        }
        self.paint_panel();
    }

    /// The folder opens over the page (its apps, its name to click and rename).
    fn show_folder(&mut self, name: &str) {
        self.commit_rename();
        // it grows out of its own card or square
        let item = format!("{FOLDER}{name}");
        self.m.fold_from = self.m.start_grps.iter().find_map(|g| g.rest.iter().find(|x| x.0 == item).map(|x| x.1)).unwrap_or_default();
        self.m.sel_on = false;
        self.m.look_of = None;
        self.m.open_folder = Some(name.to_string());
        self.m.fold_scroll = 0.0;
        self.m.sel = 0;
        self.m.ctx = None;
        self.m.letters = false;
        start_anim();
        self.paint_panel();
    }

    /// The open folder closes (a name being typed is kept).
    fn hide_folder(&mut self) {
        self.commit_rename();
        if self.m.open_folder.take().is_some() {
            self.m.sel = 0;
            start_anim();
        }
        self.paint_panel();
    }

    /// Group `gi`'s title turns into a text box holding its name (all of it selected).
    fn rename_group_start(&mut self, gi: usize) {
        let Some(name) = self.m.cfg.groups().get(gi).map(|g| g.0.clone()) else { return };
        self.commit_rename();
        self.m.rename_key = Some(format!("group:{gi}"));
        self.m.renaming = Some(rename_field(&name));
        self.m.caret = true;
        start_anim();
    }

    /// Edit mode on or off (sections show their handles; groups close while it is on).
    fn set_edit(&mut self, on: bool) {
        self.commit_rename();
        self.m.open_folder = None;
        self.m.start_edit = on;
        self.m.sec_scroll = 0.0;
        self.m.sec_target = 0.0;
        self.m.sel_on = false;
        self.m.fx.forget_all("sy:");
        self.m.all_wide = !on && self.m.cfg.st.opens_all;
        self.m.look_of = None;
        self.m.secdrag = None;
        self.m.letters = false;
        self.m.ctx = None;
        if on && self.m.start_view == StartView::Search {
            self.start_view(StartView::Home);
        }
        start_anim();
        self.paint_panel();
    }

    /// The column with the selection scrolls so it shows (keys).
    fn scroll_to_sel(&mut self) {
        let Some((r, _, col)) = self.m.start_nav.get(self.m.sel).cloned() else { return };
        let (lv, rv) = self.m.start_cols;
        let s = self.panel.as_ref().and_then(|p| self.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
        if col >= 2 {
            // the open folder scrolls to the row
            if col == 2 {
                let f = self.m.fold_r;
                if r.b() > f.b() - 8.0 * s {
                    self.m.fold_scroll += r.b() - f.b() + 14.0 * s;
                } else if r.y < f.y + 46.0 * s {
                    self.m.fold_scroll = (self.m.fold_scroll - (f.y + 50.0 * s - r.y)).max(0.0);
                }
                start_anim();
            }
            return;
        }
        let (view, scroll, target) = if col == 0 { (lv, self.m.all_scroll, &mut self.m.all_target) } else { (rv, self.m.sec_scroll, &mut self.m.sec_target) };
        // where it is once the glide in progress ends
        let y = r.y + scroll - *target;
        if y < view.y {
            *target = (*target - (view.y - y) - 8.0 * s).max(0.0);
        } else if y + r.h > view.b() {
            *target += y + r.h - view.b() + 8.0 * s;
        }
        start_anim();
    }

    /// The text box that has the keys now: a folder name, a page's box, or the search text.
    fn focused_field(&mut self) -> Option<&mut Field> {
        if self.m.renaming.is_some() {
            return self.m.renaming.as_mut();
        }
        if self.m.edit.is_some() {
            return self.m.edit.as_mut().map(|e| &mut e.1);
        }
        if self.searching() {
            return Some(&mut self.m.query);
        }
        None
    }

    /// The text box under a press, if it can take the keys: Some(None) = the folder name or the search text,
    /// Some(Some(f)) = a page's box.
    fn field_hit(&self, hit: Option<Hit>) -> Option<Option<EditField>> {
        match hit? {
            Hit::FolderName if self.m.renaming.is_some() => Some(None),
            Hit::QueryText if self.searching() && self.m.renaming.is_none() => Some(None),
            Hit::QAiField => Some(Some(EditField::AiPrompt)),
            Hit::SetField(0) => Some(Some(EditField::Key)),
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
            EditField::Key => String::new(),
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

    /// The search text changed (typed, deleted, pasted, undone): search again. With nothing left the Start page
    /// comes back; a shorter text drops the wrong-layout chip; pasted text is never "fixed".
    fn query_changed(&mut self, before: &str, pasted: bool) {
        if self.m.query.text.len() < before.len() {
            self.m.undo = None;
        }
        self.m.ctx = None;
        self.m.armed = None;
        self.no_layout_fix = pasted;
        if self.m.query.text.is_empty() && self.kind() == Some(PanelKind::Start) {
            self.start_view(StartView::Home);
            return;
        }
        self.search_now();
        self.paint_panel();
    }

    /// Keep the group or folder name being typed (a taken or empty name keeps the old one).
    fn commit_rename(&mut self) {
        let Some(buf) = self.m.renaming.take() else { return };
        let Some(key) = self.m.rename_key.take() else { return };
        let new = buf.text.trim().to_string();
        self.m.mark("name");
        if let Some(id) = key.strip_prefix("app:").map(String::from) {
            // its own name again (or nothing): no name of the user's
            self.m.look_of = None;
            let app = self.m.apps.iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_default();
            if new.is_empty() || new == app {
                self.m.cfg.st.alias.remove(&id);
            } else {
                self.m.cfg.st.alias.insert(id, new);
            }
            self.m.cfg.save();
            start_anim();
        } else if let Some(gi) = key.strip_prefix("group:").and_then(|x| x.parse::<usize>().ok()) {
            if self.m.cfg.rename_group(gi, &new) {
                self.m.cfg.save();
            }
        } else if let Some(old) = key.strip_prefix(FOLDER).map(String::from) {
            if self.m.cfg.rename_folder(&old, &new) {
                if self.m.open_folder.as_deref() == Some(old.as_str()) {
                    self.m.open_folder = Some(new.clone());
                }
                if self.m.fold_last == old {
                    self.m.fold_last = new.clone();
                }
                self.m.cfg.save();
            }
        }
        self.m.steps.tidy(&self.m.cfg);
    }

    /// Re-run the search for the scope now chosen.
    fn set_scope(&mut self, i: usize) {
        self.m.scope = i % SCOPES.len();
        self.m.sel = 0;
        self.m.armed = None;
        if !self.m.query.text.trim().is_empty() {
            self.search_now();
        }
        self.paint_panel();
    }

    /// Read the status again on a worker (about 115 ms) and repaint when it is there.
    fn refresh_status_now(&mut self) {
        on_worker(self.status_slot.clone(), || {});
        self.paint_all();
    }

    /// Search as typed: apps, windows, settings and the calculator at once; files from Everything on a worker
    /// (75-150 ms per query, up to 1.5 s when Everything is busy: never on the UI thread).
    fn search_now(&mut self) {
        self.m.run_search(!self.no_layout_fix, false);
        if self.m.results.layout_switched.is_some() {
            switch_to_english();
        }
        let q = self.m.results.query.trim().to_string();
        if q.chars().count() >= 2 {
            let _ = self.files_tx.send((self.m.search_gen, q, self.m.n_files()));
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
            Hit::Ctx(i) => {
                self.ctx_click(i);
                return;
            }
            Hit::Result(i) => {
                self.m.sel = i;
                self.launcher_enter(false);
            }
            Hit::AllApp(ai) => {
                if let Some(id) = self.m.apps.get(ai).map(|a| a.id.clone()) {
                    self.start_app(&id);
                }
                return;
            }
            Hit::Tile(si, i) => {
                if let Some((_, id)) = self.tile_app(si, i) {
                    self.start_app(&id);
                }
                return;
            }
            Hit::FolderName | Hit::FCard => {}
            // an app of a group starts; a folder opens over the page
            Hit::GItem(gi, ii) => {
                let item = self.m.start_grps.iter().find(|x| x.gi == gi).and_then(|x| x.items.get(ii)).cloned();
                if let Some(item) = item {
                    match item.strip_prefix(FOLDER) {
                        Some(n) => {
                            let n = n.to_string();
                            self.show_folder(&n);
                        }
                        None => self.start_app(&item),
                    }
                    return;
                }
            }
            Hit::GSub(gi, ii, k) => {
                if let Some(id) = self.grp_folder(gi, ii).and_then(|n| self.folder_list(&n).get(k).cloned()) {
                    self.start_app(&id);
                    return;
                }
            }
            Hit::GMore(gi, ii) => {
                if let Some(n) = self.grp_folder(gi, ii) {
                    self.show_folder(&n);
                    return;
                }
            }
            // a click on a group's title: it turns into a text box
            Hit::GTitle(gi) => self.rename_group_start(gi),
            Hit::FApp(i) => {
                if let Some(id) = self.m.open_folder.clone().and_then(|n| self.folder_list(&n).get(i).cloned()) {
                    self.start_app(&id);
                    return;
                }
            }
            Hit::FTitle => {
                if let Some(n) = self.m.open_folder.clone() {
                    self.commit_rename();
                    self.m.rename_key = Some(format!("{FOLDER}{n}"));
                    self.m.renaming = Some(rename_field(&n));
                    self.m.caret = true;
                }
            }
            // a click beside the open folder closes it
            Hit::FOut => {
                self.hide_folder();
                return;
            }
            Hit::SecHide(si) => {
                let key = if si == crate::startlay::ALL_SEC { Some(SEC_ALL.to_string()) } else { self.m.start_secs.get(si).map(|x| x.key.clone()) };
                if let Some(k) = key {
                    self.do_act(CtxAct::HideSection(k));
                }
            }
            Hit::SecShow(k) => {
                if let Some(key) = self.m.cfg.start_hidden.get(k).cloned() {
                    self.m.mark("section");
                    self.m.cfg.show_section(&key);
                    self.start_done(format!("{} shows", sec_title(&key)));
                }
            }
            Hit::EditBtn => {
                let on = !self.m.start_edit;
                self.set_edit(on);
                return;
            }
            Hit::EditReset => {
                self.set_option(65, 0);
            }
            Hit::StartTab(tab) => {
                self.commit_rename();
                let m = &mut self.m;
                m.browse_groups = tab == 1;
                m.all_wide = tab == 2;
                m.letters = false;
                m.sel_on = false;
                m.sel = 0;
                m.all_target = 0.0;
                m.all_scroll = 0.0;
                m.sec_target = 0.0;
                m.sec_scroll = 0.0;
                m.fx.forget_all("sy:");
                m.fx.forget("st:band");
                m.fx.snap("st:appear", 0.0);
                start_anim();
            }
            Hit::ListWide => {
                self.m.all_wide = !self.m.all_wide;
                self.m.letters = false;
                self.m.all_target = 0.0;
                self.m.sel_on = false;
                start_anim();
            }
            Hit::ListOut => self.m.letters = false,
            Hit::ToastUndo | Hit::EUndo => {
                self.start_undo(true);
                return;
            }
            Hit::ERedo => {
                self.start_undo(false);
                return;
            }
            Hit::CtxChip(i, k) => {
                let act = self.m.ctx.as_ref().and_then(|c| c.rows.get(i)).and_then(|r| if let CtxAct::Chips(v) = &r.2 { v.get(k).map(|x| x.2.clone()) } else { None });
                if let Some(act) = act {
                    let mut keep = self.m.ctx.clone();
                    self.do_act(act.clone());
                    // the menu stays: the choice shows on the page at once, another one is one click away
                    if let Some(CtxAct::Chips(v)) = keep.as_mut().and_then(|c| c.rows.get_mut(i)).map(|r| &mut r.2) {
                        for x in v.iter_mut() {
                            x.1 = x.2 == act;
                        }
                    }
                    self.m.ctx = keep;
                    start_anim();
                }
            }
            Hit::LookCard | Hit::PageEdge(..) | Hit::GEdge(..) => {}
            Hit::LookPic => {
                // Windows' own picker takes the focus (the page closes); the picture is there when Start opens again
                if let Some((id, _)) = self.m.look_of.clone() {
                    self.close_panel();
                    if std::env::var_os("RTB_SELFTEST").is_none() {
                        std::thread::spawn(move || {
                            let _c = util::Com::init();
                            if let Some(p) = settings::pick_path(false) {
                                if let Ok(mut g) = PICKED.lock() {
                                    *g = Some((id, p));
                                }
                                let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                                unsafe {
                                    let _ = PostMessageW(Some(h), WM_RECENT, WPARAM(0), LPARAM(0));
                                }
                            }
                        });
                    }
                }
                return;
            }
            Hit::LookReset => {
                if let Some((id, _)) = self.m.look_of.take() {
                    self.m.renaming = None;
                    self.m.rename_key = None;
                    self.m.mark("look");
                    self.m.cfg.st.alias.remove(&id);
                    self.m.cfg.st.pics.remove(&id);
                    self.start_done(format!("{} looks as at first", self.m.app_label(&id)));
                }
            }
            Hit::Recent(i) => {
                if let Some(rc) = self.m.recent.get(i).cloned() {
                    shell_open(&rc.lnk);
                }
                self.close_panel();
                return;
            }
            Hit::RecentAct(i, k) => {
                if let Some(rc) = self.m.recent.get(i).cloned() {
                    let t = if rc.target.is_empty() { rc.lnk.clone() } else { rc.target.clone() };
                    if self.do_act(if k == 0 { CtxAct::Locate(t) } else { CtxAct::CopyPath(t) }) {
                        self.close_panel();
                        return;
                    }
                }
            }
            Hit::BestAct(k) => {
                let top = flat_hits(&self.m).first().cloned();
                if let Some(h) = top.filter(|h| h.kind == "app") {
                    if let Some((_, _, act)) = app_acts(&self.m, &h.target).get(k).cloned() {
                        // Uninstall asks once more (the pill turns red)
                        if let CtxAct::Uninstall(id) = &act {
                            let key = format!("uninstall:{id}");
                            if self.m.armed.as_deref() != Some(key.as_str()) {
                                self.m.armed = Some(key);
                                self.paint_panel();
                                return;
                            }
                        }
                        self.m.armed = None;
                        remember_search(&mut self.m.searches, &self.m.query.text);
                        if self.do_act(act) {
                            self.close_panel();
                            return;
                        }
                        self.search_now();
                    }
                }
            }
            Hit::RowAct(i, k) => {
                let hits = flat_hits(&self.m);
                if let Some(h) = hits.get(i) {
                    if let Some((_, act)) = row_acts(&self.m, h).get(k).cloned() {
                        remember_search(&mut self.m.searches, &self.m.query.text);
                        let close_win = matches!(act, CtxAct::CloseWindow(_));
                        if self.do_act(act) {
                            self.close_panel();
                            return;
                        }
                        if close_win {
                            // the window list changes a moment later
                            self.m.windows.retain(|w| w.hwnd.to_string() != h.target);
                            self.search_now();
                        }
                    }
                }
            }
            Hit::StartField | Hit::QueryText => {
                // the field already has the keys; from another view it goes back home
                if kind == Some(PanelKind::Start) && self.m.start_view != StartView::Search {
                    self.start_view(StartView::Home);
                    return;
                }
            }
            Hit::Letter(_) => {
                self.m.letters = true;
                self.m.hover = None;
            }
            Hit::LetterPick(gi) => {
                self.m.letters = false;
                self.m.hover = None;
                let s = self.bars.get(bar).map(|b| b.mon.scale()).unwrap_or(1.0);
                self.m.all_target = crate::startlay::letter_y(&self.m, gi, s);
                // the selection goes to the group's first app
                self.m.sel_on = true;
                if let Some(first) = crate::startlay::list_groups(&self.m).get(gi).and_then(|g| g.1.first().copied()) {
                    if let Some(k) = self.m.start_nav.iter().position(|(_, h, _)| *h == Hit::AllApp(first)) {
                        self.m.sel = k;
                    }
                }
                start_anim();
            }
            Hit::User => {
                // like Windows: the account menu (account settings, lock, sign out)
                let at = self.panel.as_ref().and_then(|p| p.hits.iter().find(|(_, h)| *h == Hit::User).map(|(r, _)| *r)).unwrap_or_default();
                let rows = vec![
                    ("Change account settings".to_string(), g::SETTINGS, CtxAct::OpenPath("ms-settings:yourinfo".into())),
                    (String::new(), 0, CtxAct::Separator),
                    ("Lock".to_string(), g::LOCK, CtxAct::Power("lock")),
                    ("Switch user".to_string(), 0xE716, CtxAct::Power("switch")),
                    ("Sign out".to_string(), g::SIGNOUT, CtxAct::Power("signout")),
                ];
                self.m.ctx = Some(Ctx { rows, anchor: at, armed: None });
            }
            Hit::Foot(i) => {
                if i == crate::pages::FOOT_POWER {
                    // the one power button: its small menu, or closed again
                    let open = self.m.ctx.as_ref().is_some_and(|c| matches!(c.rows.first().map(|r| &r.2), Some(CtxAct::Power(_))));
                    let at = self.panel.as_ref().and_then(|p| p.hits.iter().find(|(_, h)| *h == Hit::Foot(i)).map(|(r, _)| *r)).unwrap_or_default();
                    self.m.ctx = if open { None } else { self.ctx_for(Hit::Foot(i), at) };
                } else {
                    // the gear: the taskbar's own settings (Sajjad 2026-12-01)
                    self.open_panel(PanelKind::Settings, bar);
                    return;
                }
            }
            Hit::Scope(i) => {
                self.set_scope(i);
                return;
            }
            Hit::RecentSearch(i) => {
                if let Some(q) = self.m.searches.get(i).cloned() {
                    self.m.query.set(&q);
                    self.m.undo = None;
                    self.no_layout_fix = true;
                    self.search_now();
                }
            }
            Hit::WebSearch => {
                web_search(&self.m.query.text);
                remember_search(&mut self.m.searches, &self.m.query.text);
                self.close_panel();
                return;
            }
            Hit::ClearQuery => {
                if kind == Some(PanelKind::Start) {
                    self.start_view(StartView::Home);
                    return;
                }
                self.m.query.set("");
                self.m.undo = None;
                self.m.results = search::Results::default();
                self.m.sel = 0;
                self.m.armed = None;
            }
            Hit::LayoutUndo => {
                if let Some(u) = self.m.undo.take() {
                    self.m.query.set(&u);
                }
                self.no_layout_fix = true;
                self.search_now();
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
            Hit::QPower => {
                // the Start page with its power menu open
                self.open_panel(PanelKind::Start, bar);
                let fp = Hit::Foot(crate::pages::FOOT_POWER);
                let at = self.panel.as_ref().and_then(|p| p.hits.iter().find(|(_, h)| *h == fp).map(|(r, _)| *r)).unwrap_or_default();
                self.m.ctx = self.ctx_for(fp, at);
                self.paint_panel();
                return;
            }
            Hit::QBgMode(k) => {
                let bg = self.m.status.background.clone();
                if (k == 1) != bg.slideshow {
                    self.m.status.background.slideshow = k == 1;
                    if k == 1 {
                        // a slideshow needs a folder: the last one, or Windows' folder picker
                        let folder = bg.folder.clone();
                        on_worker(self.status_slot.clone(), move || {
                            let f = if std::path::Path::new(&folder).is_dir() { Some(folder) } else { settings::pick_path(true) };
                            if let Some(f) = f {
                                let _ = settings::set_slideshow(&f, Mode::Apply);
                            }
                        });
                    } else {
                        let pic = if bg.current.is_empty() { bg.history.first().cloned().unwrap_or_default() } else { bg.current.clone() };
                        on_worker(self.status_slot.clone(), move || {
                            let _ = settings::set_wallpaper(&pic, Mode::Apply);
                        });
                    }
                }
            }
            Hit::QBgThumb(i) => {
                if let Some(p) = self.m.status.background.history.get(i).cloned() {
                    self.m.status.background.current = p.clone();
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
                let folder = self.m.status.background.slideshow;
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
                    self.m.set_sec = crate::setpage::SEC_AI;
                    self.open_panel(PanelKind::Settings, bar);
                    return;
                }
            }
            Hit::SetNav(k) => {
                self.settings_section(k);
                return;
            }
            // Settings > AI: each site has its own sign-in and sign-out; both can be signed in
            Hit::SetBtn(b) => {
                use rtbcore::aiweb::Provider;
                match b {
                    1 => self.ai_sign(Provider::DeepSeek, true),
                    2 => self.ai_sign(Provider::Mistral, true),
                    3 => self.ai_sign(Provider::DeepSeek, false),
                    4 => self.ai_sign(Provider::Mistral, false),
                    _ => {}
                }
                self.paint_panel();
                return;
            }
            Hit::SetField(_) => self.focus_edit(EditField::Key),
            Hit::SetClear(_) => {
                rtbcore::aiwall::clear_key();
                self.m.ai_key = false;
                self.m.edit = None;
            }
            Hit::QBgFit => {
                let cur = self.m.status.background.position;
                let at = self.panel.as_ref().and_then(|p| p.hits.iter().find(|(_, h)| *h == Hit::QBgFit).map(|(r, _)| *r)).unwrap_or_default();
                let rows = FIT_NAMES.iter().enumerate().map(|(k, n)| (n.to_string(), if k as u32 == cur { g::CHECK } else { 0x20 }, CtxAct::BgFit(k as u32))).collect();
                self.m.ctx = Some(Ctx { rows, anchor: at, armed: None });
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
                self.open_panel(PanelKind::Settings, bar);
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
            Hit::TrayPinToggle if kind == Some(PanelKind::Tray) => {
                let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                if !main.0.is_null() {
                    unsafe {
                        let _ = KillTimer(Some(main), T_TRAY_CLOSE);
                    }
                }
                self.m.tray_pin_mode = !self.m.tray_pin_mode;
                self.paint_panel();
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
                if self.m.tray_pin_mode {
                    if let Some(ic) = self.m.tray.get(i).cloned() {
                        if crate::trayui::toggle_tray_pin(&mut self.m.cfg.tray_pins, &ic.stable_key()) {
                            self.m.cfg.save();
                            for bi in 0..self.bars.len() {
                                self.paint_bar(bi);
                            }
                            self.paint_panel();
                        }
                    }
                    return;
                }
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
                    let target = self.m.apps.iter().find(|a| Some(&a.id) == d.app_id.as_ref()).map(|a| if a.path.is_empty() { a.launch_target() } else { a.path.clone() });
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
                        let _ = SetWindowPos(HWND(hw as *mut _), Some(if on { HWND_NOTOPMOST } else { HWND_TOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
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
                self.open_panel(PanelKind::Start, bar);
                self.panel_click(Hit::Foot(crate::pages::FOOT_POWER), 0.0);
                return;
            }
            MenuAct::TaskManager => shell_open("taskmgr.exe"),
            MenuAct::ShowDesktop => self.show_desk.toggle(&self.m.windows),
            MenuAct::BarSettings => {
                self.open_panel(PanelKind::Settings, bar);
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
        let (hide, show) = self.m.ws.switch(to);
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
        let ours = pid == std::process::id() && self.panel.is_some();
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

    /// The Settings window opens section `k`: its plate glides there and its page slides in from that side.
    fn settings_section(&mut self, k: u8) {
        let k = k.min(crate::setpage::SECTIONS.len() as u8 - 1);
        if k == self.m.set_sec {
            return;
        }
        // a text box on the page that goes keeps what was typed
        self.leave_edit();
        self.m.set_dir = if k > self.m.set_sec { 1.0 } else { -1.0 };
        self.m.set_sec = k;
        self.m.set_scroll = 0.0;
        self.m.fx.snap("set:pg", 0.0);
        start_anim();
        self.paint_panel();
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
            4 => c.launcher_center = v == 0,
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
            44 => {
                c.icon_size = v.min(2);
                rebuild = true;
                restrip = true;
            }
            45..=48 | 70..=75 => {
                c.more.set(o, v);
                crate::signs::COUNT.store(c.more.sign_notifs, Ordering::SeqCst);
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
            30..=38 => return,
            50..=69 => {
                self.start_option(o, v);
                return;
            }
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
            9 => {
                if let Err(e) = rtbcore::aiwall::set_gemini(v == 1) {
                    taskbar::log(&format!("settings: picture maker: {e}"));
                }
                self.m.ai_gemini = v == 1;
            }
            _ => {}
        }
        c.save();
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

    /// Settings > Start and the page's own strip in edit mode: option `o` set to `v`. Every one is a step of undo and
    /// shows at once.
    fn start_option(&mut self, o: u8, v: u8) {
        if o == 67 {
            // the page itself, ready to change
            let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
            self.open_panel(PanelKind::Start, bar);
            self.set_edit(true);
            return;
        }
        self.m.mark("look");
        let st = &mut self.m.cfg.st;
        let what = match o {
            50 => {
                st.icon = v.min(2);
                "Icon size changed"
            }
            51 => {
                st.dense = v.min(2);
                "Density changed"
            }
            52 => {
                st.names = !st.names;
                if st.names { "Names show" } else { "Names are hidden" }
            }
            53 => {
                st.cols = if v == 0 { 0 } else { v.clamp(4, 14) };
                "Columns changed"
            }
            54 => {
                st.sort = v.min(2);
                "Order changed"
            }
            55 => {
                st.field_low = v == 1;
                "Search moved"
            }
            56 => {
                if let Some(x) = st.look_in.get_mut(v as usize) {
                    *x = !*x;
                }
                "Search changed"
            }
            57 => {
                st.opens_all = v == 1;
                "Opening changed"
            }
            58 => {
                st.accent = if v == 0 { None } else { ACCENTS.get(v as usize - 1).copied() };
                "Accent changed"
            }
            59 => {
                st.transp = if st.transp.is_some() { None } else { Some(self.m.cfg.transp) };
                st.tint = if st.tint.is_some() { None } else { Some(self.m.cfg.strength) };
                // both together: a look of its own, or the bar's
                if st.transp.is_some() != st.tint.is_some() {
                    st.tint = st.transp.map(|_| self.m.cfg.strength);
                }
                "Look changed"
            }
            61 => {
                st.radius = [8, 16, 24, 32][v.min(3) as usize];
                "Corners changed"
            }
            62 => {
                (st.w, st.h) = PAGE_STEPS[v.min(2) as usize];
                "Page size changed"
            }
            63 => {
                // All apps: left, right, off
                if v == 2 {
                    self.m.cfg.hide_section(SEC_ALL);
                } else {
                    self.m.cfg.show_section(SEC_ALL);
                    self.m.cfg.start_all_right = v == 1;
                }
                "All apps moved"
            }
            64 => {
                st.hide.clear();
                "Hidden apps show again"
            }
            66 => {
                if let Some(k) = [SEC_FAVS, SEC_FREQ, SEC_RECENT, SEC_PINNED, SEC_FILES].get(v as usize) {
                    if self.m.cfg.start_hidden.iter().any(|x| x == k) {
                        self.m.cfg.show_section(k);
                    } else {
                        self.m.cfg.hide_section(k);
                    }
                }
                "Sections changed"
            }
            _ => {
                self.m.cfg.reset_look();
                self.m.all_wide = false;
                "Back to the default look"
            }
        };
        self.start_done(what.into());
        self.paint_panel();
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
        // a page: opening (rise and fade), the Start page's views sliding, the plate gliding, the list scrolling
        let Some(p) = self.panel.as_ref() else { return moving };
        let opening = p.born.elapsed().as_secs_f32() < OPEN_S + 0.02 || (p.kind == PanelKind::Quick && self.m.qpage_t0.is_some_and(|t| t.elapsed().as_secs_f32() < crate::ui::QPAGE_S + 0.02));
        let gliding = p.glide.is_some();
        let sliding = p.kind == PanelKind::Start && self.m.view_t0.is_some_and(|t| t.elapsed().as_secs_f32() < 0.26);
        let d = self.m.all_target - self.m.all_scroll;
        let d2 = self.m.sec_target - self.m.sec_scroll;
        let scrolling = d.abs() > 0.5 || d2.abs() > 0.5;
        // ease toward the target: about 120 ms to settle
        if d.abs() > 0.5 {
            self.m.all_scroll += d * 0.35;
        } else {
            self.m.all_scroll = self.m.all_target;
        }
        if d2.abs() > 0.5 {
            self.m.sec_scroll += d2 * 0.35;
        } else {
            self.m.sec_scroll = self.m.sec_target;
        }
        let sec_carried = self.m.secdrag.as_ref().is_some_and(|d| d.moved);
        // a section carried near the right column's top or bottom scrolls it (the All apps column never does)
        if let Some(d) = self.m.secdrag.clone().filter(|d| d.moved && d.key != SEC_ALL) {
            let (_, col) = self.m.start_cols;
            if d.x >= col.x && d.x <= col.r() {
                self.edge_scroll(d.y);
            }
        }
        let fx = self.m.fx.running()
            || self.m.fxh.borrow().running()
            || self.m.ctx_t0.is_some_and(|t| t.elapsed().as_secs_f32() < 0.17)
            || self.m.ctx_out.as_ref().is_some_and(|(_, t)| t.elapsed().as_secs_f32() < 0.13);
        if self.m.sdrag.as_ref().is_some_and(|d| d.moved) {
            // a carried tile: resting on another one arms the folder ring, and resting outside its open folder
            // takes it out, with no pointer move
            self.sdrag_tick();
            moving = true;
        }
        // a carried Quick Settings tile held at the grid's edge turns the page, with no pointer move
        let qcarry = self.m.qdrag.as_ref().is_some_and(|d| d.moved);
        if qcarry {
            self.qdrag_tick();
        }
        let qcarry = qcarry || self.m.qland.is_some();
        if opening || gliding || sliding || scrolling || fx || qcarry || sec_carried || self.m.sdrag.as_ref().is_some_and(|d| d.moved) {
            self.paint_panel();
            moving = true;
        } else if self.m.view_t0.is_some() {
            // the last frame of a slide
            self.m.view_t0 = None;
            self.paint_panel();
        }
        moving
    }

    /// No carried Start tile and no mark on the bar (a page that closes mid-drag changes nothing: a tile takes its
    /// new place only when it is let go).
    fn drop_drag_state(&mut self) {
        if let Some(d) = self.m.sdrag.take().filter(|d| d.moved) {
            self.end_carry(&d);
        }
        // a carried Quick Settings tile or section, or a pulled edge: Esc or a closing page cancels it
        self.m.qdrag = None;
        self.m.secdrag = None;
        self.m.rsz = None;
        self.m.fsz = None;
        if self.m.dock_drop.take().is_some() {
            for i in 0..self.bars.len() {
                self.paint_bar(i);
            }
        }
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
                    self.m.ctx = None;
                    turned = Some(now);
                    start_anim();
                    self.paint_panel();
                }
            }
            acc = 0.0;
        }
        self.m.qwheel = (acc, Some(now), turned);
    }

    /// A press on an app or a folder of the Start page may become a drag (it starts once the pointer moves a few
    /// pixels): an item of a group or of a folder (it moves), or an app of Frequent, Recently added or All apps (let
    /// go on a group, it is pinned there).
    fn start_carry(&mut self, hit: Hit, x: f32, y: f32) {
        if self.kind() != Some(PanelKind::Start) || self.m.renaming.is_some() || self.m.start_view != StartView::Home {
            return;
        }
        let Some(r) = self.panel.as_ref().and_then(|p| p.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| *r)) else { return };
        let s = self.panel.as_ref().and_then(|p| self.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
        let (id, src) = match hit {
            Hit::GItem(gi, ii) => match self.m.start_grps.iter().find(|g| g.gi == gi).and_then(|g| g.items.get(ii)) {
                Some(x) => (x.clone(), Some("grp".to_string())),
                None => return,
            },
            Hit::GSub(gi, ii, k) => {
                let Some(n) = self.grp_folder(gi, ii) else { return };
                match self.folder_list(&n).get(k) {
                    Some(id) => (id.clone(), Some(format!("fold:{n}"))),
                    None => return,
                }
            }
            Hit::FApp(i) => {
                let Some(n) = self.m.open_folder.clone() else { return };
                match self.folder_list(&n).get(i) {
                    Some(id) => (id.clone(), Some(format!("fold:{n}"))),
                    None => return,
                }
            }
            Hit::Tile(si, i) => match self.tile_app(si, i) {
                Some((k, id)) => (id, (k == SEC_FAVS).then(|| "favs".to_string())),
                None => return,
            },
            Hit::AllApp(ai) => match self.m.apps.get(ai) {
                Some(a) => (a.id.clone(), None),
                None => return,
            },
            _ => return,
        };
        let name = self.item_name(&id);
        // a row (All apps, Recently added) is carried as a tile, held at its middle
        let cell = (72.0 * s, (self.m.cfg.st.icon_px() + 28.0) * s);
        let big = !matches!(hit, Hit::AllApp(_)) && r.h >= 40.0 * s && r.w < r.h * 2.0 && !id.starts_with(FOLDER);
        let (size, grab) = if big { ((r.w, r.h), (x - r.x, y - r.y)) } else { (cell, (cell.0 / 2.0, cell.1 * 0.45)) };
        self.m.sdrag = Some(SDrag { id, name, src, x0: x, y0: y, x, y, grab, size, moved: false, over: None, at: DropAt::None, since: std::time::Instant::now(), bar_at: None });
    }

    /// The carried item is let go (or the drag is dropped): it glides from the pointer to its place while its lifted
    /// plate and the marks fade.
    fn end_carry(&mut self, d: &SDrag) {
        let (ox, oy) = self.m.grp_origin;
        self.m.fx.snap(&format!("gi:{}:x", d.id), d.x - d.grab.0 - ox);
        self.m.fx.snap(&format!("gi:{}:y", d.id), d.y - d.grab.1 - oy);
        self.m.sdrag_end = Some((std::time::Instant::now(), d.id.clone()));
        self.m.fx.keep(0.3);
        start_anim();
    }

    /// Esc, or the capture taken away, while a Start tile is carried: nothing changes, the tile goes back.
    fn cancel_carry(&mut self) -> bool {
        let Some(d) = self.m.sdrag.take() else { return false };
        if !d.moved {
            return false;
        }
        self.end_carry(&d);
        if self.m.dock_drop.take().is_some() {
            self.paint_all();
        }
        self.paint_panel();
        true
    }

    /// The pointer near the top or the bottom of the right column while something is carried: it scrolls.
    fn edge_scroll(&mut self, y: f32) {
        let s = self.panel.as_ref().and_then(|p| self.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
        let (_, col) = self.m.start_cols;
        if col.h <= 0.0 {
            return;
        }
        let zone = 28.0 * s;
        if y < col.y + zone {
            self.m.sec_target = (self.m.sec_target - 9.0 * s).max(0.0);
        } else if y > col.b() - zone {
            self.m.sec_target += 9.0 * s;
        }
    }

    /// Where the carried item is now: over the bar (an app is pinned there), over a group (before or after one of
    /// its items, or resting on an app or a folder: the two make a folder / it joins the folder), over the room
    /// below the last group (a new group), or nowhere (it goes back). The items of the group under the pointer make
    /// room for it as it moves; where it lands is worked out on the items without it, so a place never flips back.
    /// Carried out of an open folder, the folder closes.
    fn sdrag_tick(&mut self) {
        let Some(mut d) = self.m.sdrag.clone() else { return };
        let Some(p) = self.panel.as_ref() else { return };
        let bar = p.bar;
        let page_origin = p.origin;
        let Some(b) = self.bars.get(bar) else { return };
        let s = b.mon.scale();
        let (origin, lay_hits, dock) = (b.origin, b.lay.hits.clone(), b.dock.clone());
        // 1. an app over the bar's apps: a mark shows the pinned place it takes (page and bar share the screen)
        let (sx, sy) = (d.x + (page_origin.0 - origin.0) as f32, d.y + (page_origin.1 - origin.1) as f32);
        let on_bar = !d.id.starts_with(FOLDER) && b.lay.apps_zone(4.0 * s, 14.0 * s).has(sx, sy);
        let mut bar_mark = None;
        if on_bar {
            let pinned: Vec<R> = lay_hits
                .iter()
                .filter_map(|(r, h)| match h {
                    Hit::Dock(i) if dock.get(*i).is_some_and(|x| x.pinned && x.app_id.as_deref() != Some(d.id.as_str())) => Some(*r),
                    _ => None,
                })
                .collect();
            let (at, x) = b.lay.pin_slot(&pinned, sx, sy, s);
            d.bar_at = Some(at);
            bar_mark = Some(x);
        } else {
            d.bar_at = None;
        }
        if self.m.dock_drop != bar_mark {
            self.m.dock_drop = bar_mark;
            self.paint_bar(bar);
        }
        // 2. out of an open folder: it closes and the groups show under the pointer
        if self.m.open_folder.is_some() {
            if self.m.fold_r.inset(-6.0 * s, -6.0 * s).has(d.x, d.y) {
                d.over = None;
                d.at = DropAt::None;
                self.m.sdrag = Some(d);
                return;
            }
            self.commit_rename();
            self.m.open_folder = None;
            start_anim();
        }
        // 3. the group under the pointer (its title too: let go there, it goes at the end)
        let (_, col) = self.m.start_cols;
        let in_col = col.inset(-4.0 * s, -4.0 * s).has(d.x, d.y);
        if in_col {
            self.edge_scroll(d.y);
        }
        let now = std::time::Instant::now();
        let mut over: Option<String> = None;
        let mut at = DropAt::None;
        // the Pinned section takes an app at the place under the pointer (only while visible in its column or full-width)
        let favs_wide = self.m.cfg.st.wide.iter().any(|k| k == SEC_FAVS);
        let favs = (favs_wide || in_col)
            .then(|| self.m.start_secs.iter().position(|x| x.key == SEC_FAVS && x.r.inset(-6.0 * s, -8.0 * s).has(d.x, d.y)))
            .flatten();
        if let Some(si) = favs.filter(|_| !on_bar && !d.id.starts_with(FOLDER)) {
            let n = self.m.start_secs[si].ids.len();
            let cells: Vec<R> = (0..n).filter_map(|i| self.m.start_nav.iter().find(|x| x.1 == Hit::Tile(si, i)).map(|x| x.0)).collect();
            over = Some("favs".to_string());
            at = crate::model::group_drop(&cells, d.x, d.y, &|_| false, if d.over.as_deref() == Some("favs") { d.at } else { DropAt::None });
        } else if !on_bar && in_col {
            if let Some(g) = self.m.start_grps.iter().find(|g| g.r.inset(-6.0 * s, -12.0 * s).has(d.x, d.y)) {
                let key = format!("grp:{}", g.gi);
                let prev = if d.over.as_deref() == Some(key.as_str()) { d.at } else { DropAt::None };
                let rects: Vec<R> = g.rest.iter().map(|x| x.1).collect();
                let keys: Vec<String> = g.rest.iter().map(|x| x.0.clone()).collect();
                let app = !d.id.starts_with(FOLDER);
                let merge = |k: usize| app && keys.get(k).is_some_and(|x| *x != d.id);
                at = crate::model::group_drop(&rects, d.x, d.y, &merge, prev);
                over = Some(key);
            } else if self.m.new_group_r.is_some_and(|r| r.has(d.x, d.y)) {
                over = Some("new".to_string());
                at = DropAt::Gap { at: 0, tail: false };
            }
        }
        if at != d.at || over != d.over {
            d.at = at;
            d.over = over;
            d.since = now;
        }
        self.m.sdrag = Some(d);
    }

    /// A carried item let go: an app pinned to the bar; a new group made below the last one (its title ready to
    /// type); a folder made with the app it rests on (it opens, its name ready to type) or the folder it rests on
    /// joined; or its place in a group (out of its old group or folder; from Frequent, Recently added or All apps
    /// it is pinned there).
    fn drop_carried(&mut self, d: SDrag) {
        let bar = self.panel.as_ref().map(|p| p.bar).unwrap_or(0);
        self.end_carry(&d);
        self.m.mark("move");
        let what = self.item_name(&d.id);
        let mut said = None;
        if d.over.as_deref() == Some("favs") {
            if let DropAt::Gap { at, .. } = d.at {
                // shown places to stored ones: pinned apps that are not installed now keep theirs
                let shown: Vec<String> = self.m.cfg.st.favs.iter().filter(|x| self.m.apps.iter().any(|a| a.id == **x)).cloned().collect();
                let before = shown.iter().skip(at).find(|x| **x != d.id).cloned();
                let f = &mut self.m.cfg.st.favs;
                f.retain(|x| *x != d.id);
                let i = before.and_then(|b| f.iter().position(|x| *x == b)).unwrap_or(f.len());
                f.insert(i, d.id.clone());
                said = Some(format!("{what} is pinned"));
            }
        } else if let Some(at) = d.bar_at {
            // the pinned app at that place on the bar: the new one goes before it
            let before = self.bars.get(bar).and_then(|b| b.dock.iter().filter(|x| x.pinned && x.app_id.as_deref() != Some(d.id.as_str())).nth(at)).and_then(|x| x.app_id.clone());
            let pins = &mut self.m.cfg.pins;
            pins.retain(|p| *p != d.id);
            match before.and_then(|b| pins.iter().position(|p| *p == b)) {
                Some(i) => pins.insert(i, d.id.clone()),
                None => pins.push(d.id.clone()),
            }
            self.m.cfg.pins_set = true;
            self.m.toast = Some((format!("{what} is on the taskbar"), std::time::Instant::now(), false));
        } else if d.over.as_deref() == Some("new") {
            said = Some("New group".to_string());
            let gi = self.m.cfg.move_item(&d.id, None, 0);
            self.rename_group_start(gi);
        } else if let Some(gi) = d.over.as_deref().and_then(|k| k.strip_prefix("grp:")).and_then(|x| x.parse::<usize>().ok()) {
            let g = self.m.start_grps.iter().find(|g| g.gi == gi).cloned();
            match (d.at, g) {
                // a folder only after the 0.15 s rest that shows the ring; a quick drop on a middle changes nothing
                (DropAt::Onto(k), Some(g)) if d.merge_on() == Some(k) => {
                    if let Some(target) = g.rest.get(k).map(|x| x.0.clone()) {
                        let apps = self.m.apps.clone();
                        let joined = target.starts_with(FOLDER);
                        if let Some(name) = self.m.cfg.merge_into(&d.id, &target, &apps) {
                            said = Some(format!("{what} is in {name}"));
                            if !joined {
                                self.m.fold_from = g.rest[k].1;
                                // a new folder: it opens with its name ready to type
                                self.m.open_folder = Some(name.clone());
                                self.m.fold_scroll = 0.0;
                                self.m.sel = 0;
                                self.m.rename_key = Some(format!("{FOLDER}{name}"));
                                self.m.renaming = Some(rename_field(&name));
                                self.m.caret = true;
                            }
                        }
                    }
                }
                (DropAt::Gap { at, .. }, Some(g)) => {
                    // before the item that rests at that place (after the last one at the end), in the stored list
                    let list: Vec<String> = self.m.cfg.groups().get(gi).map(|x| x.1.iter().filter(|y| **y != d.id).cloned().collect()).unwrap_or_default();
                    let idx = match g.rest.get(at) {
                        Some((k, _)) => list.iter().position(|x| x == k).unwrap_or(list.len()),
                        None => g.rest.last().and_then(|(k, _)| list.iter().position(|x| x == k)).map(|i| i + 1).unwrap_or(list.len()),
                    };
                    let to = self.m.cfg.move_item(&d.id, Some(gi), idx);
                    said = Some(format!("{what} is in {}", self.m.cfg.groups().get(to).map(|g| g.0.clone()).unwrap_or_default()));
                }
                _ => {}
            }
        }
        self.m.cfg.save();
        // nothing moved: nothing to say
        let before = self.m.steps.len();
        self.m.steps.tidy(&self.m.cfg);
        if let Some(x) = said.filter(|_| self.m.steps.len() == before) {
            self.m.done(x);
        }
        self.m.sel_on = false;
        self.m.dock_drop = None;
        start_anim();
        self.paint_all();
        self.paint_panel();
    }

    /// A press on a section's handle in edit mode may carry the section (to a new place in the right column; the All
    /// apps column to the other side).
    fn start_secdrag(&mut self, hit: Hit, x: f32, y: f32) {
        if self.kind() != Some(PanelKind::Start) || !self.m.start_edit {
            return;
        }
        let Hit::SecGrip(si) = hit else { return };
        let s = self.panel.as_ref().and_then(|p| self.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
        let (key, r, to) = if si == crate::startlay::ALL_SEC {
            let l = self.m.start_cols.0;
            let top = l.y - (crate::startlay::LIST_HEAD * s).round();
            (SEC_ALL.to_string(), R::new(l.x, top, l.w, l.b() - top), self.m.cfg.start_all_right as usize)
        } else {
            match self.m.start_secs.get(si) {
                Some(x) => (x.key.clone(), x.r, si),
                None => return,
            }
        };
        self.commit_rename();
        let wide = key != SEC_ALL && self.m.cfg.st.wide.iter().any(|x| x == &key);
        self.m.secdrag = Some(SecDrag { key, x0: x, y0: y, x, y, grab: (x - r.x, y - r.y), moved: false, to, wide });
    }

    /// The carried All apps column: the side it goes to (the right column's place is worked out as it is drawn).
    fn secdrag_tick(&mut self) {
        let s = self.panel.as_ref().and_then(|p| self.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
        let (l, r) = self.m.start_cols;
        let Some(d) = self.m.secdrag.as_mut() else { return };
        if d.key == SEC_ALL {
            let mid = (l.x.min(r.x) + l.r().max(r.r())) / 2.0;
            d.to = (d.x > mid) as usize;
        } else {
            // up over the columns: the section takes the whole width
            d.wide = d.y < self.m.start_top + if d.wide { 30.0 * s } else { -2.0 * s };
        }
    }

    /// The carried section let go: it takes the place it showed (saved at once).
    fn drop_section(&mut self, d: SecDrag) {
        self.m.mark("section");
        if d.key == SEC_ALL {
            self.m.cfg.start_all_right = d.to == 1;
        } else {
            self.m.cfg.st.wide.retain(|x| *x != d.key);
            if d.wide {
                self.m.cfg.st.wide.push(d.key.clone());
            } else {
                // its place among the sections drawn in the column, in the list of all shown ones
                let wide = self.m.cfg.st.wide.clone();
                let shown: Vec<String> = self.m.cfg.start_shown().into_iter().filter(|k| *k != d.key).collect();
                let col: Vec<&String> = shown.iter().filter(|k| !wide.contains(k) && self.m.start_secs.iter().any(|x| x.key == **k)).collect();
                let to = col.get(d.to).and_then(|k| shown.iter().position(|x| x == *k)).unwrap_or(shown.len());
                self.m.cfg.move_section(&d.key, to);
            }
        }
        self.start_done(format!("{} moved", sec_title(&d.key)));
        self.paint_panel();
    }

    fn slider_to(&mut self, i: usize, x: f32) {
        let Some(p) = self.panel.as_ref() else { return };
        // the settings page: colour strength (0) and transparency (1), live while dragging; saved on release
        if p.kind == PanelKind::Settings {
            let Some(tr) = p.sliders.get(i).copied().filter(|r| r.w > 0.0) else { return };
            let v = (((x - tr.x) / tr.w).clamp(0.0, 1.0) * 100.0).round() as u8;
            if i >= 2 {
                // Start's own tint and transparency
                if i == 2 {
                    self.m.cfg.st.tint = Some(v);
                } else {
                    self.m.cfg.st.transp = Some(v);
                }
            } else if i == 0 {
                self.m.cfg.strength = v;
            } else {
                // 0 % is solid: no blur behind any window (and back on above 0)
                self.m.cfg.transp = v;
                self.blur_changed();
            }
            if self.panel.as_ref().is_some_and(|p| p.drag.is_none()) {
                self.m.cfg.save();
                self.paint_all();
            } else {
                // dragging: the motion timer repaints (one frame per tick, not one per mouse move)
                self.look_dirty = true;
                start_anim();
            }
            return;
        }
        if self.m.qpage == QPage::Sound {
            let Some(tr) = p.sliders.get(i).copied() else { return };
            let v = (((x - tr.x) / tr.w).clamp(0.0, 1.0) * 100.0).round() as u32;
            if i == 0 {
                self.m.status.volume = v;
                set_level(None, Some(v));
            } else if let Some(ss) = self.m.qdata.sessions.get_mut(i - 1) {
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

/// After a wrong-layout fix the keyboard of the launcher switches to English (plan).
fn switch_to_english() {
    let (_, en) = layout::installed();
    if let Some(hkl) = en {
        unsafe {
            let _ = ActivateKeyboardLayout(hkl, ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0));
        }
    }
}

/// A folder name ready to type over: all of it selected, as Explorer's rename box opens.
fn rename_field(name: &str) -> crate::field::Field {
    let mut f = crate::field::Field::new(name);
    f.select_all();
    f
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

/// Search the web in the default browser (only when the user asks: Alt+Enter, or the row shown when nothing
/// local is found).
fn web_search(q: &str) {
    let q = q.trim();
    if q.is_empty() {
        return;
    }
    let mut enc = String::new();
    for b in q.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => enc.push(*b as char),
            b' ' => enc.push('+'),
            x => enc.push_str(&format!("%{x:02X}")),
        }
    }
    shell_open(&format!("https://www.google.com/search?q={enc}"));
}

/// The power menu: Lock and Sleep at once; Restart and Shut down ask once more. (Sign out is in the account menu.)
pub fn power_rows(m: &Model) -> Vec<(String, u32, CtxAct)> {
    let mut v = vec![("Lock".to_string(), g::LOCK, CtxAct::Power("lock")), ("Sleep".to_string(), g::SLEEP, CtxAct::Power("sleep"))];
    if m.can_hibernate {
        v.push(("Hibernate".to_string(), 0xE823, CtxAct::Power("hibernate")));
    }
    v.push((String::new(), 0, CtxAct::Separator));
    v.push((if m.restart_due { "Restart to finish updates" } else { "Restart" }.to_string(), g::RESTART, CtxAct::Power("restart")));
    v.push(("Shut down".to_string(), g::POWER, CtxAct::Power("shutdown")));
    v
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

fn copy_text(s: &str) {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let w = util::wide(s);
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hm) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(hm) as *mut u16;
            let mut given = false;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(hm);
                given = SetClipboardData(13, Some(HANDLE(hm.0))).is_ok(); // CF_UNICODETEXT
            }
            // the clipboard owns it only once it took it
            if !given {
                let _ = GlobalFree(Some(hm));
            }
        }
        let _ = CloseClipboard();
    }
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
fn is_text_hit(hit: Option<Hit>, renaming: bool) -> bool {
    matches!(hit, Some(Hit::StartField | Hit::QueryText | Hit::QAiField | Hit::SetField(_) | Hit::QField(_))) || (renaming && hit == Some(Hit::FolderName))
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
                VK_ESCAPE => a.unfocus_bar(),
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
                    a.drag_tray = Some(crate::trayui::TrayDrag { bar: i, key: ic.stable_key(), start: (x + ox, y + oy), moved: false, off: false, in_popup: false });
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
            if let Some(d) = a.drag_tray.take() {
                if d.moved {
                    a.m.cfg.save();
                    a.paint_all();
                }
            }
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
            let isl = a.bars[i].lay.rest[STATUS];
            let vert = a.bars[i].lay.edge[STATUS].vertical();
            let across = if vert { (px - isl.cx()).abs() } else { (py - isl.cy()).abs() };
            d.off = across > 36.0 * s;
            if !d.off {
                let target_idx = a.bars[i].lay.hits.iter().find(|(r, hh)| {
                    matches!(hh, Hit::TrayPinned(_)) && if vert { py >= r.y && py < r.b() } else { px >= r.x && px < r.r() }
                }).and_then(|(_, hh)| if let Hit::TrayPinned(idx) = hh { Some(*idx) } else { None });
                if let Some(tkey) = target_idx.and_then(|idx| a.m.tray.get(idx)).map(|ic| ic.stable_key()) {
                    if crate::trayui::reorder_tray_pin(&mut a.m.cfg.tray_pins, &d.key, &tkey) {
                        a.paint_all();
                    }
                }
            }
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
            let off = a.bars[i].lay.off_apps(x, y, 36.0 * s);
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
                if let Some(d) = a.drag_tray.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if d.moved {
                        if d.off {
                            a.m.cfg.tray_pins.retain(|k| k != &d.key);
                        }
                        a.m.cfg.save();
                        a.paint_all();
                        return;
                    }
                }
            }
            let tray_dbl = m == WM_LBUTTONUP && std::mem::take(&mut a.tray_dbl);
            let Some((i, ox, oy)) = a.bar_of(h) else { return };
            let Some(hit) = a.bars[i].lay.hit(x + ox, y + oy) else { return };
            let open = a.panel.as_ref().map(|p| (p.kind, p.bar));
            match hit {
                Hit::Start => {
                    if open == Some((PanelKind::Start, i)) {
                        a.close_panel();
                    } else {
                        a.open_panel(PanelKind::Start, i);
                    }
                }
                Hit::Search => a.toggle_search(i),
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
                    if open == Some((PanelKind::Settings, i)) {
                        a.close_panel();
                    } else {
                        a.open_panel(PanelKind::Settings, i);
                    }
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
                        a.m.status.volume = v;
                        set_level(None, Some(v));
                        a.paint_bar(i);
                    }
                    Some(Hit::Dock(d)) => {
                        // Scroll wheel over a multi-window dock icon cycles through that app's windows
                        if let Some(wins) = a.bars[i].dock.get(d).filter(|x| x.windows.len() > 1).map(|x| x.windows.clone()) {
                            let fg = unsafe { GetForegroundWindow().0 as isize };
                            let cur = wins.iter().position(|&w| w == fg).unwrap_or(0);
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
            a.open_panel(PanelKind::Settings, bar);
        })
        .is_some(),
        // the hidden main window lies on the first screen: another screen's new scaling comes only to the islands on
        // it. A window that is just being made hears of its screen's scaling too: only a real change counts
        WM_DPICHANGED if h.0 as isize != MAIN_HWND.load(Ordering::SeqCst) => with_app(|a| {
            let now = monitors::list();
            let same = now.len() == a.bars.len() && a.bars.iter().all(|b| now.iter().any(|m| m.handle == b.mon.handle && m.dpi == b.mon.dpi && util::rect_eq(&m.rect, &b.mon.rect)));
            if !same {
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
            if a.kind() == Some(PanelKind::Tray) && !a.m.tray_pin_mode {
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
            a.close_panel();
            a.request_rebuild();
        })
        .is_some(),
        WM_POWERBROADCAST_MSG if h.0 as isize == MAIN_HWND.load(Ordering::SeqCst) && (wp.0 == PBT_APMRESUMESUSPEND_CODE || wp.0 == PBT_APMRESUMEAUTOMATIC_CODE) => with_app(|a| {
            if a.tray_on {
                tray::keep_on_top();
                a.m.tray = tray::icons();
                a.m.win_badges = tray::badges();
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
                a.m.win_badges = tray::badges();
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
                taskbar::mark_session_ending();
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
            let _ = tray::announce(Mode::Apply);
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
            if !on_panel && !on_tile && !dnd_active {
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
            if matches!(a.kind(), Some(PanelKind::Start | PanelKind::Launcher)) || (a.m.edit.is_some() && a.panel.is_some()) {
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
        WM_AISEARCH => with_app(|a| {
            let Some((q, r)) = AI_SEARCH.lock().ok().and_then(|mut s| s.take()) else {
                // a sign-in window closed (or a sign-out ended): Settings > AI shows the sign-ins as they are now
                a.m.ai_accounts = crate::setpage::ai_accounts();
                if a.kind() == Some(PanelKind::Settings) {
                    a.paint_panel();
                }
                return;
            };
            // an answer for text that is no longer there is dropped
            if a.m.results.query.trim() != q {
                return;
            }
            a.m.results.ai_busy = false;
            match r {
                Ok((hits, note, by)) => {
                    a.m.results.ai = hits;
                    // the AI's own short note; never which AI answered
                    let _ = by;
                    a.m.results.ai_note = note;
                }
                // one plain line (the reason is in the log)
                Err(e) => a.m.results.ai_note = rtbcore::aiweb::plain(&e),
            }
            a.m.shown = usize::MAX;
            if a.searching() {
                a.paint_panel();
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
                // the Start page's steps need the app list (read on a worker at start): up to 10 s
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
                // the Start page's first layout: the apps in their topic folders (never over one the user made)
                if a.m.cfg.start_defaults(&v) {
                    a.m.cfg.save();
                }
                // an older profile: Sort into folders runs once by itself (the default groups, finer topics)
                if a.m.cfg.migrate_start(&v) {
                    taskbar::log("start: the pinned apps were put into their groups and folders once");
                    a.m.cfg.save();
                }
                if a.m.cfg.init_home(&v) {
                    a.m.cfg.save();
                }
                a.m.apps = v;
                a.prefetch_icons();
                a.paint_all();
            }
        })
        .is_some(),
        WM_FILES => with_app(|a| {
            let Some((g_no, r)) = a.files_slot.lock().ok().and_then(|mut s| s.take()) else { return };
            // an answer for older text is dropped
            if g_no != a.m.search_gen {
                return;
            }
            match r {
                Ok((total, hits)) => {
                    a.m.results.files_total = total;
                    a.m.results.files = hits;
                    a.m.results.files_note.clear();
                }
                Err(e) => a.m.results.files_note = e,
            }
            if a.searching() {
                a.paint_panel();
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
        WM_RECENT => with_app(|a| {
            // a picture picked for an app's own icon
            if let Some((id, p)) = PICKED.lock().ok().and_then(|mut g| g.take()) {
                a.m.mark("look");
                let name = a.m.app_label(&id);
                a.m.cfg.st.pics.insert(id, p);
                a.start_done(format!("{name} has its own icon"));
                a.paint_panel();
            }
            // the recent files of the app whose menu is open: after its own first rows
            if let Some((id, v)) = CTX_RECENT.lock().ok().and_then(|mut g| g.take()) {
                let mut paint = false;
                if let Some(c) = a.m.ctx.as_mut() {
                    let mine = c.rows.iter().any(|r| matches!(&r.2, CtxAct::Fav(x, _) if *x == id)) && !c.rows.iter().any(|r| matches!(r.2, CtxAct::OpenPath(_)));
                    if let (true, Some(at)) = (mine, c.rows.iter().position(|r| r.2 == CtxAct::Separator)) {
                        let n = v.len() + 1;
                        let new = std::iter::once((String::new(), 0, CtxAct::Separator)).chain(v.into_iter().map(|(n, p)| (n, g::DOC, CtxAct::OpenPath(p))));
                        c.rows.splice(at..at, new);
                        c.armed = c.armed.map(|k| if k >= at { k + n } else { k });
                        if let Some(Hit::Ctx(k)) = a.m.panel_focus.filter(|h| matches!(h, Hit::Ctx(k) if *k >= at)) {
                            a.m.panel_focus = Some(Hit::Ctx(k + n));
                        }
                        a.m.pressed = a.m.pressed.map(|h| match h {
                            Hit::Ctx(k) if k >= at => Hit::Ctx(k + n),
                            Hit::CtxChip(k, c) if k >= at => Hit::CtxChip(k + n, c),
                            _ => h,
                        });
                        paint = true;
                    }
                }
                if paint {
                    a.paint_panel();
                }
            }
            if let Some(v) = NEW_APPS.lock().ok().and_then(|mut g| g.take()) {
                if v != a.m.new_apps {
                    a.m.new_apps = v;
                    if a.kind() == Some(PanelKind::Start) {
                        a.paint_panel();
                    }
                }
            }
            if let Some(v) = a.recent_slot.lock().ok().and_then(|mut s| s.take()) {
                if v.iter().map(|r| &r.lnk).ne(a.m.recent.iter().map(|r| &r.lnk)) || v.iter().map(|r| &r.age).ne(a.m.recent.iter().map(|r| &r.age)) {
                    a.m.recent = v;
                    if matches!(a.kind(), Some(PanelKind::Start | PanelKind::Launcher)) {
                        a.paint_panel();
                    }
                }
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
        WM_WINKEY if wp.0 > 0 => with_app(|a| {
            let fg = unsafe { GetForegroundWindow() };
            let mon = monitors::of_window(fg).map(|m| m.handle);
            let bar = a.bars.iter().position(|b| Some(b.mon.handle) == mon).unwrap_or(0);
            use rtbcore::winkey::*;
            match wp.0 {
                ACT_SEARCH => a.toggle_search(bar),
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
            // the launcher opens on the monitor of the active window
            let fg = unsafe { GetForegroundWindow() };
            let mon = monitors::of_window(fg).map(|m| m.handle);
            let bar = a.bars.iter().position(|b| Some(b.mon.handle) == mon).unwrap_or(0);
            // Win alone = the Start page (like Windows); typing there moves to the search page
            if a.panel.as_ref().is_some_and(|p| p.kind == PanelKind::Start || p.kind == PanelKind::Launcher) {
                a.close_panel();
            } else {
                a.open_panel(PanelKind::Start, bar);
            }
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
                    a.m.win_badges = tray::badges();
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
                a.m.ws.sync(&visible, |h| unsafe { IsWindow(Some(HWND(h as *mut _))).as_bool() });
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

unsafe extern "system" fn panel_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = match m {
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
                // the page's edges and a folder's right edge can be pulled
                let edge = a.m.rsz.map(|z| Hit::PageEdge(z.0, z.1)).or(a.m.fsz.as_ref().map(|_| Hit::GEdge(0, 0))).or(hit);
                match edge {
                    Some(Hit::PageEdge(_, 0) | Hit::GEdge(..)) => IDC_SIZEWE,
                    Some(Hit::PageEdge(0, _)) => IDC_SIZENS,
                    Some(Hit::PageEdge(sx, sy)) => if sx == sy { IDC_SIZENWSE } else { IDC_SIZENESW },
                    _ if a.m.fdrag || is_text_hit(hit, a.m.renaming.is_some()) => IDC_IBEAM,
                    _ => IDC_ARROW,
                }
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
            if a.m.rsz.is_some() || a.m.fsz.is_some() {
                a.pull_tick(x, y);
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
                    a.m.ctx = None;
                }
                if a.m.qdrag.as_ref().is_some_and(|d| d.moved) {
                    a.qdrag_tick();
                    start_anim();
                    a.paint_panel();
                    return;
                }
            }
            if a.m.secdrag.is_some() {
                let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
                let Some(d) = a.m.secdrag.as_mut() else { return };
                d.x = x;
                d.y = y;
                if !d.moved && ((x - d.x0).powi(2) + (y - d.y0).powi(2)).sqrt() > 5.0 * s {
                    d.moved = true;
                    a.m.pressed = None;
                    a.m.ctx = None;
                }
                if a.m.secdrag.as_ref().is_some_and(|d| d.moved) {
                    a.secdrag_tick();
                    start_anim();
                    a.paint_panel();
                    return;
                }
            }
            if a.m.sdrag.is_some() {
                let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
                let Some(d) = a.m.sdrag.as_mut() else { return };
                d.x = x;
                d.y = y;
                if !d.moved && ((x - d.x0).powi(2) + (y - d.y0).powi(2)).sqrt() > 6.0 * s {
                    d.moved = true;
                    a.m.pressed = None;
                    a.m.ctx = None;
                }
                if a.m.sdrag.as_ref().is_some_and(|d| d.moved) {
                    a.sdrag_tick();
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
                    let target_idx = a.panel.as_ref().and_then(|p| p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, hh)| *hh)).and_then(|hh| if let Hit::Dock(i) = hh { Some(i) } else { None });
                    if let Some(tkey) = target_idx.and_then(|i| a.m.tray.get(i)).map(|ic| ic.stable_key()) {
                        if crate::trayui::reorder_tray_pin(&mut a.m.cfg.tray_pins, &d.key, &tkey) {
                            for bi in 0..a.bars.len() {
                                a.paint_bar(bi);
                            }
                            a.paint_panel();
                        }
                    }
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
                        let th = Theme::new(a.m.dark(), a.m.accent(), a.m.cfg.strength, a.m.cfg.transp);
                        a.overflow_tip.show(a.dev, &th, &a.m, i, tip, anchor, b.mon.rect, b.mon.scale());
                    }
                } else {
                    a.overflow_tip.hide();
                }
            }
            // on lists and grids the pointer moves the selection (one plate for mouse and keys)
            if a.m.ctx.is_none() {
                match (kind, hit) {
                    (PanelKind::Launcher, Some(Hit::Result(i) | Hit::Recent(i))) => a.m.sel = i,
                    (PanelKind::Start, Some(Hit::Result(i))) => a.m.sel = i,
                    (PanelKind::Start, Some(hh @ (Hit::Recent(_) | Hit::StartTab(_) | Hit::Tile(..) | Hit::AllApp(_) | Hit::GItem(..) | Hit::GSub(..) | Hit::GMore(..) | Hit::FApp(_)))) => {
                        // the arrows go on from the pointer; the plate shows only for keys
                        if let Some(k) = a.m.start_nav.iter().position(|(_, x, _)| *x == hh) {
                            a.m.sel = k;
                            a.m.sel_on = false;
                        }
                    }
                    _ => {}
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
            let dragged = a.panel.as_mut().and_then(|p| p.drag.take());
            if dragged.is_some() && a.kind() == Some(PanelKind::Settings) {
                a.m.cfg.save();
            }
            if a.m.rsz.is_some() || a.m.fsz.is_some() {
                a.pull_end();
            }
            // a carried Quick Settings tile whose capture was taken away: it lands where it would have
            if let Some(d) = a.m.qdrag.take().filter(|d| d.moved) {
                a.drop_qdrag(d);
            }
            // a carried tile whose capture was taken away: nothing changes, it goes back
            if !a.cancel_carry() {
                a.m.sdrag = None;
            }
            if a.m.secdrag.take().is_some_and(|d| d.moved) {
                start_anim();
                a.paint_panel();
            }
            if let Some(d) = a.drag_tray.take() {
                if d.moved {
                    a.m.cfg.save();
                    a.paint_all();
                    a.paint_panel();
                }
            }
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
            // a press in a text box: it takes the keys and the caret goes under the pointer; a drag selects, a
            // second press soon after selects a word (a drag then grows by words), Shift extends the selection
            if let Some(which) = a.field_hit(hit) {
                match which {
                    Some(f) => a.focus_edit(f),
                    None => a.leave_edit(),
                }
                a.m.ctx = None;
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
            let on_card = matches!(hit, Some(Hit::FolderName | Hit::LookCard | Hit::LookPic | Hit::LookReset));
            // a click beside the name and icon card closes it (the name stays)
            if a.m.look_of.is_some() && !on_card {
                a.commit_rename();
                a.m.look_of = None;
                start_anim();
                a.paint_panel();
                return;
            }
            if a.m.renaming.is_some() && !on_card {
                a.commit_rename();
            }
            if let Some((f, _)) = a.m.edit.as_ref() {
                let own = matches!((f, hit), (EditField::AiPrompt, Some(Hit::QAiField | Hit::QAiCreate | Hit::QAiSet | Hit::QAiAgain)));
                if !own {
                    a.leave_edit();
                }
            }
            // a click beside an open in-page menu only closes the menu
            if a.m.ctx.is_some() && !matches!(hit, Some(Hit::Ctx(_) | Hit::CtxChip(..))) {
                a.m.ctx = None;
                a.paint_panel();
                return;
            }
            match hit {
                Some(Hit::QSlider(i)) => {
                    unsafe {
                        SetCapture(h);
                    }
                    a.panel_click(Hit::QSlider(i), x);
                }
                // the action runs when the button comes up over the same thing (press effect meanwhile)
                Some(Hit::PageEdge(sx, sy)) => {
                    let g = a.panel.as_ref().map(|p| p.glass_rect).unwrap_or_default();
                    a.m.mark("page size");
                    a.m.rsz = Some((sx, sy, (x, y), (g.w, g.h)));
                    unsafe {
                        SetCapture(h);
                    }
                }
                Some(Hit::GEdge(gi, ii)) => {
                    let r = a.panel.as_ref().and_then(|p| p.hits.iter().find(|(_, x)| *x == Hit::GItem(gi, ii)).map(|x| x.0)).unwrap_or_default();
                    let cw = (a.m.start_cols.1.w / a.m.cols_now.max(1) as f32).max(20.0);
                    if let Some(name) = a.grp_folder(gi, ii) {
                        a.m.mark("folder width");
                        a.m.fsz = Some((name, x, (r.w / cw).round().max(1.0), cw));
                        unsafe {
                            SetCapture(h);
                        }
                    }
                }
                Some(hit) => {
                    if a.kind() == Some(PanelKind::Tray) && a.m.tray_pin_mode {
                        if let Hit::Dock(i) = hit {
                            if let Some(ic) = a.m.tray.get(i) {
                                let key = ic.stable_key();
                                if a.m.cfg.tray_pins.contains(&key) {
                                    let bar = a.panel.as_ref().map(|p| p.bar).unwrap_or(0);
                                    a.drag_tray = Some(crate::trayui::TrayDrag { bar, key, start: (x, y), moved: false, off: false, in_popup: true });
                                }
                            }
                        }
                    }
                    a.start_carry(hit, x, y);
                    a.start_secdrag(hit, x, y);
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
            if a.m.rsz.is_some() || a.m.fsz.is_some() {
                a.pull_end();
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
            if let Some(d) = a.m.sdrag.take() {
                if d.moved {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    a.m.pressed = None;
                    a.drop_carried(d);
                    return;
                }
            }
            if let Some(d) = a.m.secdrag.take() {
                if d.moved {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    a.m.pressed = None;
                    a.drop_section(d);
                    return;
                }
            }
            if let Some(d) = a.drag_tray.take() {
                if d.moved {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    a.m.pressed = None;
                    a.m.cfg.save();
                    a.paint_all();
                    a.paint_panel();
                    return;
                }
            }
            let dragged = a.panel.as_mut().and_then(|p| p.drag.take());
            if dragged.is_some() && a.kind() == Some(PanelKind::Settings) {
                a.m.cfg.save();
            }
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
            // on Start: open it and keep the page for the next one
            if p.kind == PanelKind::Start {
                if let Some(id) = hit.and_then(|h| crate::startlay::hit_app(&a.m, h)) {
                    a.start_app_as(&id, true, false);
                }
                return;
            }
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
                if a.kind() != Some(PanelKind::Tray) || a.m.tray_pin_mode {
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
            a.m.ctx = hit.and_then(|hh| a.ctx_for(hh, R::new(x, y, 0.0, 0.0)));
            a.paint_panel();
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
        WM_MOUSEWHEEL if with_app(|a| a.kind() == Some(PanelKind::Settings)).unwrap_or(false) => with_app(|a| {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
            a.m.set_scroll -= delta / 120.0 * 60.0 * s;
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
        WM_MOUSEWHEEL => with_app(|a| {
            // All apps scrolls smoothly: the wheel moves a target, the list glides to it
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            if a.kind() == Some(PanelKind::Start) && a.m.start_view == StartView::Home {
                let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
                // the wheel's place comes in screen pixels (none from a test: the right column)
                let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
                unsafe {
                    let _ = ScreenToClient(h, &mut pt);
                }
                let (ox, oy) = a.panel.as_ref().map(|p| (p.rect.x, p.rect.y)).unwrap_or((0.0, 0.0));
                let (px, py) = (pt.x as f32 + ox, pt.y as f32 + oy);
                let (list, _) = a.m.start_cols;
                let on_list = lp.0 != 0 && R::new(list.x, list.y - 40.0 * s, list.w, list.h + 40.0 * s).has(px, py);
                a.m.ctx = None;
                let step = delta / 120.0 * 3.0 * crate::startlay::LIST_ROW * s;
                // an open folder scrolls its own apps
                if a.m.open_folder.is_some() {
                    a.m.fold_scroll = (a.m.fold_scroll - step).max(0.0);
                    a.paint_panel();
                    return;
                }
                if on_list && !a.m.letters {
                    a.m.all_target = (a.m.all_target - step).max(0.0);
                } else if !on_list {
                    a.m.sec_target = (a.m.sec_target - step * 1.4).max(0.0);
                }
                start_anim();
                a.paint_panel();
            }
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
            // a page's text box or a folder name takes the keys
            if a.m.edit.is_some() || a.m.renaming.is_some() {
                let max = a.m.edit.as_ref().map(|e| e.0.max()).unwrap_or(RENAME_MAX);
                let Some(f) = a.focused_field() else { return };
                if field_char(f, c, max) {
                    a.paint_panel();
                }
                return;
            }
            // typing on the Start page searches right there: the results take the middle part
            if a.kind() == Some(PanelKind::Start) && a.m.start_view != StartView::Search {
                if c.is_control() || c.is_whitespace() {
                    return;
                }
                a.start_view(StartView::Search);
            }
            if !a.searching() {
                return;
            }
            let before = a.m.query.text.clone();
            if field_char(&mut a.m.query, c, QUERY_MAX) {
                a.query_changed(&before, false);
            }
        })
        .is_some(),
        // Alt held on Start: the first nine apps show their number, Alt + 1 to 9 opens one
        WM_SYSKEYDOWN | WM_SYSKEYUP | WM_KEYUP if wp.0 as u16 == VK_MENU.0 && with_app(|a| a.kind() == Some(PanelKind::Start)).unwrap_or(false) => with_app(|a| {
            let on = m == WM_SYSKEYDOWN && a.m.start_view == StartView::Home && a.m.renaming.is_none();
            if a.m.alt_on != on {
                a.m.alt_on = on;
                start_anim();
                a.paint_panel();
            }
        })
        .is_some(),
        WM_SYSKEYDOWN if (0x31..=0x39).contains(&wp.0) && with_app(|a| a.kind() == Some(PanelKind::Start) && a.m.start_view == StartView::Home).unwrap_or(false) => with_app(|a| {
            let i = crate::startlay::alt_order(&a.m, &a.m.start_nav).get(wp.0 - 0x31).copied();
            if let Some(id) = i.and_then(|i| a.m.start_nav.get(i).map(|x| x.1)).and_then(|h| crate::startlay::hit_app(&a.m, h)) {
                a.m.alt_on = false;
                a.start_app_as(&id, false, false);
            }
        })
        .is_some(),
        // F10 comes as a system key: Shift+F10 is the menu key
        WM_SYSKEYDOWN if VIRTUAL_KEY(wp.0 as u16) == VK_F10 && key_mods().1 => return unsafe { panel_proc(h, WM_KEYDOWN, wp, lp) },
        WM_SYSKEYDOWN if VIRTUAL_KEY(wp.0 as u16) == VK_RETURN => with_app(|a| {
            // Alt+Enter: search the web for what is typed
            if a.searching() && !a.m.query.text.trim().is_empty() {
                web_search(&a.m.query.text);
                remember_search(&mut a.m.searches, &a.m.query.text);
                a.close_panel();
            }
        })
        .is_some(),
        WM_KEYDOWN => with_app(|a| {
            let k = VIRTUAL_KEY(wp.0 as u16);
            let (ctrl, shift) = key_mods();
            let kind = a.kind();
            let start = kind == Some(PanelKind::Start);
            let searching = a.searching();
            let home = start && a.m.start_view == StartView::Home;
            a.m.caret = true;
            // Esc while a Start tile is carried: the drag is dropped, the page stays
            if k == VK_ESCAPE && a.m.secdrag.as_ref().is_some_and(|d| d.moved) {
                a.m.secdrag = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                start_anim();
                a.paint_panel();
                return;
            }
            // Esc while an edge is pulled: it stays where it is (Undo takes it back), the page stays open
            if k == VK_ESCAPE && (a.m.rsz.is_some() || a.m.fsz.is_some()) {
                a.pull_end();
                unsafe {
                    let _ = ReleaseCapture();
                }
                return;
            }
            if k == VK_ESCAPE && a.m.sdrag.as_ref().is_some_and(|d| d.moved) {
                a.cancel_carry();
                unsafe {
                    let _ = ReleaseCapture();
                }
                return;
            }
            if k == VK_ESCAPE && a.m.secdrag.as_ref().is_some_and(|d| d.moved) {
                a.m.secdrag = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                start_anim();
                a.paint_panel();
                return;
            }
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
            // the folder name being typed: Enter keeps it, Esc drops it; other keys stay with the name
            if a.m.renaming.is_some() {
                match k {
                    VK_RETURN => a.commit_rename(),
                    VK_ESCAPE => {
                        a.m.renaming = None;
                        a.m.rename_key = None;
                        a.m.look_of = None;
                        start_anim();
                    }
                    VK_BACK => return,
                    _ => {
                        let Some(f) = a.m.renaming.as_mut() else { return };
                        if field_key(f, k, ctrl, shift, RENAME_MAX, false).is_none() {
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
            // the Settings window: Up and Down move through its sections
            if kind == Some(PanelKind::Settings) && matches!(k, VK_UP | VK_DOWN) {
                let to = if k == VK_UP { a.m.set_sec.saturating_sub(1) } else { a.m.set_sec + 1 };
                a.settings_section(to);
                return;
            }
            // nothing typed: Ctrl+Z and Ctrl+Y are Start's own steps, F2 renames what is picked
            if home && ctrl && matches!(k, VK_Z | VK_Y) {
                a.start_undo(k == VK_Z && !shift);
                return;
            }
            if home && k == VK_F2 {
                match a.m.start_nav.get(a.m.sel).map(|x| x.1).filter(|_| a.m.sel_on) {
                    None if a.m.open_folder.is_some() => a.panel_click(Hit::FTitle, 0.0),
                    None => {}
                    Some(h) => match crate::startlay::hit_app(&a.m, h) {
                        Some(id) => {
                            a.m.ctx_last = None;
                            a.look_open(&id);
                        }
                        None => {
                            if let Hit::GItem(gi, ii) | Hit::GMore(gi, ii) = h {
                                if let Some(n) = a.grp_folder(gi, ii) {
                                    a.do_act(CtxAct::RenameFolder(n));
                                }
                            }
                        }
                    },
                }
                a.paint_panel();
                return;
            }
            // the search text is a real text box: caret keys, selection, clipboard, undo. Up and Down still move
            // through the results; on the Start page's grids, with nothing typed, the arrows still move the tiles
            let paste = (ctrl && !shift && k == VK_V) || (shift && !ctrl && k == VK_INSERT);
            let edit_key = paste || matches!(k, VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_DELETE) || (ctrl && matches!(k, VK_A | VK_C | VK_X | VK_Z | VK_INSERT));
            if edit_key && ((searching && (!a.m.query.text.is_empty() || paste)) || (paste && start)) {
                if paste && !searching {
                    if clipboard_text().trim().is_empty() {
                        return;
                    }
                    a.start_view(StartView::Search);
                }
                let before = a.m.query.text.clone();
                match field_key(&mut a.m.query, k, ctrl, shift, QUERY_MAX, false) {
                    None => {}
                    Some(true) => a.query_changed(&before, paste),
                    Some(false) => a.paint_panel(),
                }
                return;
            }
            let s = a.panel.as_ref().and_then(|p| a.bars.get(p.bar)).map(|b| b.mon.scale()).unwrap_or(1.0);
            let nav = match k {
                VK_LEFT => Some(Nav::Left),
                VK_RIGHT => Some(Nav::Right),
                VK_UP => Some(Nav::Up),
                VK_DOWN => Some(Nav::Down),
                _ => None,
            };
            if let Some(dir) = nav {
                a.m.ctx = None;
                if home {
                    a.m.letters = false;
                    let items: Vec<(R, u8)> = a.m.start_nav.iter().map(|(r, _, c)| (*r, *c)).collect();
                    // the first arrow shows where it starts: the pointer's place, or the first app of the sections
                    if a.m.sel_on {
                        a.m.sel = crate::startlay::nav_step(&items, a.m.sel, dir, a.m.start_cols);
                    } else {
                        a.m.sel_on = true;
                        if a.m.hover.is_none() || a.m.sel >= items.len() {
                            a.m.sel = items.iter().position(|x| x.1 != 0).unwrap_or(0);
                        }
                    }
                    a.scroll_to_sel();
                } else if searching && matches!(dir, Nav::Up | Nav::Down) {
                    let n = if !a.m.query.text.trim().is_empty() { flat_hits(&a.m).len().max(1) } else if kind == Some(PanelKind::Launcher) { 1 } else { a.m.recent.len().min(RECENT_N) };
                    a.m.sel = if dir == Nav::Down { (a.m.sel + 1).min(n.saturating_sub(1)) } else { a.m.sel.saturating_sub(1) };
                    a.m.armed = None;
                }
                a.paint_panel();
                return;
            }
            match k {
                VK_ESCAPE => {
                    if a.m.ctx.is_some() {
                        a.m.ctx = None;
                    } else if a.m.look_of.is_some() {
                        a.m.look_of = None;
                        start_anim();
                    } else if home && a.m.open_folder.is_some() {
                        a.hide_folder();
                        return;
                    } else if home && a.m.letters {
                        a.m.letters = false;
                    } else if home && a.m.all_wide && !a.m.cfg.st.opens_all {
                        a.panel_click(Hit::StartTab(0), 0.0);
                        return;
                    } else if home && a.m.browse_groups && !a.m.start_edit {
                        a.panel_click(Hit::StartTab(0), 0.0);
                        return;
                    } else if home && a.m.start_edit {
                        a.set_edit(false);
                        return;
                    } else if start && searching {
                        a.start_view(StartView::Home);
                        return;
                    } else if kind == Some(PanelKind::Launcher) && !a.m.query.text.is_empty() {
                        a.m.query.set("");
                        a.m.undo = None;
                        a.m.results = search::Results::default();
                        a.m.sel = 0;
                        a.m.armed = None;
                    } else {
                        a.close_panel();
                        return;
                    }
                    a.paint_panel();
                }
                // a held key repeats: Enter must be pressed again to confirm Restart, Shut down or Sign out
                VK_RETURN if lp.0 & 0x4000_0000 != 0 => {}
                VK_RETURN => {
                    if a.m.ctx.is_some() {
                        a.m.ctx = None;
                        a.paint_panel();
                        return;
                    }
                    if matches!(kind, Some(PanelKind::Start | PanelKind::Launcher)) {
                        // Ctrl+Shift+Enter (on the home view Shift+Enter too): as administrator
                        if shift && (ctrl || !searching) {
                            let id = if searching {
                                flat_hits(&a.m).get(a.m.sel).filter(|h| h.kind == "app").map(|h| h.target.clone())
                            } else {
                                a.m.start_nav.get(a.m.sel).filter(|_| a.m.sel_on).and_then(|x| crate::startlay::hit_app(&a.m, x.1))
                            };
                            if let Some(id) = id {
                                a.start_app_as(&id, false, true);
                            }
                            return;
                        }
                        // Shift+Enter: AI search for the typed text
                        if shift && searching && !a.m.query.text.trim().is_empty() {
                            a.ask_ai();
                            return;
                        }
                        a.launcher_enter(ctrl);
                        a.paint_panel();
                    }
                }
                VK_TAB if searching && rtbcore::search::complete_filter(&a.m.query.text).is_some() => {
                    let before = a.m.query.text.clone();
                    if let Some(done) = rtbcore::search::complete_filter(&before) {
                        a.m.query.set(&done);
                        a.query_changed(&before, false);
                    }
                }
                // from part to part: the sections, All apps, the footer
                VK_TAB if home => {
                    let mut parts: Vec<u8> = vec![];
                    for x in &a.m.start_nav {
                        if !parts.contains(&x.2) {
                            parts.push(x.2);
                        }
                    }
                    parts.sort_by_key(|c| [3u8, 1, 0, 2, 5, 4].iter().position(|x| x == c));
                    let n = parts.len().max(1);
                    let now = a.m.start_nav.get(a.m.sel).filter(|_| a.m.sel_on).and_then(|x| parts.iter().position(|c| *c == x.2));
                    let to = match now {
                        Some(i) if shift => (i + n - 1) % n,
                        Some(i) => (i + 1) % n,
                        None => 0,
                    };
                    if let Some(c) = parts.get(to).copied() {
                        a.m.sel = a.m.start_nav.iter().position(|x| x.2 == c).unwrap_or(0);
                        a.m.sel_on = true;
                        a.scroll_to_sel();
                    }
                    a.paint_panel();
                }
                VK_TAB if searching => {
                    let n = SCOPES.len();
                    a.set_scope(if shift { a.m.scope + n - 1 } else { a.m.scope + 1 });
                }
                // a page of the column the selection is in
                VK_PRIOR | VK_NEXT if home => {
                    let col = a.m.start_nav.get(a.m.sel).map(|x| x.2).unwrap_or(1);
                    let (lv, rv) = a.m.start_cols;
                    let page = (if col == 0 { lv.h } else { rv.h } - 2.0 * crate::startlay::LIST_ROW * s).max(40.0 * s);
                    let tg = if col == 0 { &mut a.m.all_target } else { &mut a.m.sec_target };
                    *tg = if k == VK_PRIOR { (*tg - page).max(0.0) } else { *tg + page };
                    start_anim();
                    a.paint_panel();
                }
                // the menu key (or Shift+F10): the selected thing's menu
                VK_APPS | VK_F10 if start && !searching && (k == VK_APPS || shift) => {
                    a.m.sel_on = true;
                    let hit = a.m.start_nav.get(a.m.sel).map(|x| x.1);
                    let at = a.panel.as_ref().and_then(|p| p.sel_rect).map(|r| R::new(r.x + 12.0, r.cy(), 0.0, 0.0)).unwrap_or_default();
                    a.m.ctx = hit.and_then(|hh| a.ctx_for(hh, at));
                    a.paint_panel();
                }
                _ => {}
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
    // the Windows taskbar: hidden (with its guard) on its own thread, before anything else is made, so at sign-in
    // it is gone as early as possible (Sajjad 2026-11-29: it showed for a few seconds before ours)
    let holder = target.clone().map(|t| {
        std::thread::spawn(move || {
            let _ = taskbar::hold(taskbar::HoldOpts { target: t, guard: true, poll_ms: 1500 });
        })
    });
    unsafe {
        let inst = GetModuleHandleW(None).map_err(|e| e.message())?;
        crate::fill::register_class();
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
    cfg.blur = blur_now(cfg.transp);
    let mut m = Model::new(cfg);
    m.standalone = standalone;
    // Fast theme/language seed on UI thread (< 2 ms); full COM/WMI/WinRT status runs immediately on the status worker
    m.status.dark = settings::dark_mode().0;
    m.status.accent = settings::windows_accent();
    m.status.kb_mark = settings::keyboard_language().1;
    m.searches = load_searches();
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
    let post = |msg: u32| {
        let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0));
        }
    };
    let stop = Arc::new(AtomicBool::new(false));
    let recent_slot = Arc::new(Mutex::new(None));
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
    let files_slot: Arc<Mutex<Option<(u64, Result<(u32, Vec<search::Hit>), String>)>>> = Arc::new(Mutex::new(None));
    let (files_tx, files_rx) = std::sync::mpsc::channel::<(u64, String, usize)>();
    {
        let slot = files_slot.clone();
        std::thread::spawn(move || {
            while let Ok(mut req) = files_rx.recv() {
                while let Ok(newer) = files_rx.try_recv() {
                    req = newer;
                }
                let (g_no, q, n) = req;
                let r = search::search_files(&q, n as u32);
                if let Ok(mut s) = slot.lock() {
                    *s = Some((g_no, r));
                }
                let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
                unsafe {
                    let _ = PostMessageW(Some(h), WM_FILES, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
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
                    if let Some(hi) = icons::dynamic_window_icon(HWND(hw as *mut _)) {
                        map.insert(hw, hi);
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
    let app = App { dev, meas, m, bars: vec![], panel: None, acts: acts.clone(), status_slot: status_slot.clone(), apps_slot: apps_slot.clone(), recent_slot, files_tx, files_slot, ai_slot: Arc::new(Mutex::new(None)), device_lost: false, apps_at: Some(std::time::Instant::now()), setting_due: false, high_surrogate: None, icon_slot, fill_tx, meter_slot, live_icon_tx, jump_tx, jump_slot, jump_seq: 0, live_icon_age: 0, selftest_i: 0, selftest_wait: 0, menu_at: R::default(), lang_target: 0, q_tx, q_slot, q_age: 0, closing: None, drag_pin: None, drag_run: None, drag_tray: None, overflow_tip: crate::trayui::OverflowTip::default(), drag_isl: None, tip_wait: None, look_dirty: false, last_rebuild: None, rebuild_due: false, fill_timer: false, cal_fail: None, test_win: 0, last_minute: String::new(), no_layout_fix: false, tray_on: target.is_some(), show_desk: crate::showdesk::ShowDesktop::default(), secs_on: false, tray_dbl: false, focus_hwnd: 0, shell_seen: taskbar::shell_came(), apps_again: false };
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
    if !standalone {
        read_usb();
        rtbcore::hwstatus::watch_printers(|v| tell_signs(|x| x.prints = Some(v)));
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
        a.load_recent();
        a.m.windows = winlist::windows();
        a.m.fg = unsafe { GetForegroundWindow().0 as isize };
        a.tick();
        a.fill_sync();
    });
    let hook = if win_key { winkey::start_thread(main, WM_WINKEY) } else { None };
    if standalone {
        with_app(|a| a.open_panel(PanelKind::Settings, 0));
    }
    unsafe {
        SetTimer(Some(main), T_TICK, 1000, None);
        SetTimer(Some(main), T_LANG, 100, None);
        if need_announce {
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
// self-test (RTB_SELFTEST=1, test copies on a hidden desktop only): drives the Start page and the search page
// through their real window procedures with posted keys, wheel turns and clicks, one step every 250 ms, and logs
// each step to selftest.log in the data folder. Nothing that starts an app, opens a file or acts on the system is
// pressed (no Enter, no clicks on apps, files or the footer's Downloads and Settings).

#[derive(Clone, Copy, Debug)]
enum Step {
    Open(PanelKind),
    Key(VIRTUAL_KEY),
    Char(char),
    Wheel(i32),
    /// a wheel turn over a thing (the wheel's place in screen pixels, like Windows sends it)
    WheelAt(fn(&Hit) -> bool, i32),
    Click(fn(&Hit) -> bool),
    RClick(fn(&Hit) -> bool),
    Move(fn(&Hit) -> bool),
    Check(&'static str),
    /// the Start page's footer buttons and field win every click on them over the scrolled content under them
    Overlays,
    /// the last group gets loose apps (pinned from All apps, or a small folder ungrouped) for the drags
    Loose,
    /// while an item is carried: the pointer to an item resting in a group (which group and item: the finder; x
    /// offset in % of its width from its middle), remembered for Expect
    DragRest(fn(&[GroupDrawn]) -> Option<(usize, usize)>, i8),
    /// while an item is carried: the pointer to the room for a new group
    DragNew,
    /// 20 settings flipped as fast as a hand can (Bar, Maximized apps, Magnify), ending as they were
    Flip,
    /// a drag: press on a thing, move to a thing (x offset in % of its width from its middle), let go
    Press(fn(&Hit) -> bool),
    DragTo(fn(&Hit) -> bool, i8),
    Release,
    /// move to a thing and let go at once (no rest there)
    Flick(fn(&Hit) -> bool, i8),
    /// remember the Start pins and folders / compare them with what is there now (logs ok or FAIL)
    Snap,
    Expect(&'static str, fn(&StSnap, &StSnap) -> bool),
    /// the self-test's own window on its hidden desktop: maximized (true) or gone (false)
    MaxWin(bool),
    /// the test window minimizes (Windows asks the shell hook where its button is) and comes back
    MinWin,
    /// launch counts for the first three pinned apps, in memory only (Frequent shows them)
    SeedUse,
}

/// The Start page's groups (their items), its folders (their apps), the sections shown in order, the folders' sizes.
type StSnap = (Vec<(String, Vec<String>)>, Vec<(String, Vec<String>)>, Vec<String>, Vec<(String, u8)>);
static ST_SNAP: Mutex<Option<StSnap>> = Mutex::new(None);

fn selftest_steps() -> Vec<Step> {
    use Step::*;
    vec![
        // The home tabs, then groups with the optional All apps column enabled.
        Open(PanelKind::Start),
        Check("start open"),
        Click(|h| matches!(h, Hit::StartTab(2))),
        Check("all apps from home"),
        Click(|h| matches!(h, Hit::StartTab(0))),
        Click(|h| matches!(h, Hit::StartTab(1))),
        Check("groups from home"),
        // folders scrolled under the footer never take its buttons' clicks (Sajjad 2026-12-01)
        Overlays,
        WheelAt(|h| matches!(h, Hit::GItem(..)), -120),
        Overlays,
        WheelAt(|h| matches!(h, Hit::GItem(..)), -120),
        Overlays,
        WheelAt(|h| matches!(h, Hit::GItem(..)), 600),
        WheelAt(|h| matches!(h, Hit::AllApp(_)), -360),
        Overlays,
        WheelAt(|h| matches!(h, Hit::AllApp(_)), 1200),
        SeedUse,
        Loose,
        Check("groups with loose apps"),
        Key(VK_DOWN),
        Key(VK_RIGHT),
        Key(VK_DOWN),
        Key(VK_UP),
        Key(VK_LEFT),
        Key(VK_LEFT),
        Key(VK_LEFT),
        Key(VK_LEFT),
        Key(VK_DOWN),
        Key(VK_NEXT),
        Key(VK_RIGHT),
        Check("keys moved"),
        // the right column at its end: the last group (with the loose apps) shows
        WheelAt(|h| matches!(h, Hit::GTitle(_)), -4800),
        Check("column at its end"),
        RClick(|h| st_app(h, 0)),
        Check("app menu"),
        Key(VK_ESCAPE),
        RClick(|h| st_fold(h, 0)),
        Check("folder menu"),
        Key(VK_ESCAPE),
        RClick(|h| matches!(h, Hit::AllApp(_))),
        Check("all apps menu"),
        Key(VK_ESCAPE),
        RClick(|h| st_title(h)),
        Check("group title menu"),
        Key(VK_ESCAPE),
        Click(|h| matches!(h, Hit::Foot(k) if *k == crate::pages::FOOT_POWER)),
        Check("power menu"),
        Click(|h| matches!(h, Hit::Foot(k) if *k == crate::pages::FOOT_POWER)),
        // a small folder opens over the page; its name is a text box after a click; Esc drops the name, then
        // closes the folder; a "More" cell opens its folder too, a click beside it closes it
        Click(|h| st_small(h)),
        Check("folder open"),
        Click(|h| matches!(h, Hit::FTitle)),
        Check("folder name box"),
        Char('X'),
        Key(VK_ESCAPE),
        Check("folder rename dropped"),
        Key(VK_ESCAPE),
        Check("folder closed"),
        Click(|h| matches!(h, Hit::GMore(..))),
        Check("more opens the folder"),
        Click(|h| matches!(h, Hit::FOut)),
        Check("closed by a click beside it"),
        WheelAt(|h| matches!(h, Hit::AllApp(_)), -360),
        Check("all apps scrolled"),
        WheelAt(|h| matches!(h, Hit::GTitle(_)), -240),
        Check("right column scrolled"),
        WheelAt(|h| matches!(h, Hit::GTitle(_)), 480),
        Click(|h| matches!(h, Hit::Letter(_))),
        Check("letters"),
        Click(|h| matches!(h, Hit::LetterPick(3))),
        Check("letter picked"),
        Char('c'),
        Check("search page"),
        Char('h'),
        Char('r'),
        Key(VK_DOWN),
        Key(VK_DOWN),
        Key(VK_UP),
        Key(VK_TAB),
        Key(VK_TAB),
        Key(VK_TAB),
        Key(VK_TAB),
        Key(VK_TAB),
        Check("scopes"),
        Char('\u{8}'),
        Char('\u{8}'),
        Char('\u{8}'),
        Char('\u{8}'),
        Check("search empty"),
        Key(VK_DOWN),
        Char('q'),
        Char('z'),
        Char('x'),
        Char('q'),
        Check("nothing found"),
        Click(|h| matches!(h, Hit::Scope(2))),
        Click(|h| matches!(h, Hit::ClearQuery)),
        Char('1'),
        Char('2'),
        Char('*'),
        Char('3'),
        Check("calculator"),
        Key(VK_ESCAPE),
        Key(VK_ESCAPE),
        Check("closed"),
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
        Open(PanelKind::Launcher),
        Char('c'),
        Char('h'),
        Char('r'),
        Char('o'),
        Char('m'),
        Char('e'),
        Check("app best match with actions"),
        RClick(|h| matches!(h, Hit::Result(0))),
        Check("result menu"),
        Key(VK_ESCAPE),
        Key(VK_ESCAPE),
        Key(VK_ESCAPE),
        Open(PanelKind::Start),
        Char('ق'),
        Char('ع'),
        Char('س'),
        Char('ف'),
        Check("wrong layout"),
        Key(VK_ESCAPE),
        Check("start home after esc"),
        Click(|h| matches!(h, Hit::StartTab(1))),
        // a group renamed by a click on its title (a real text box: typed over the selected name, Enter keeps it)
        WheelAt(|h| matches!(h, Hit::GTitle(_)), -4800),
        Snap,
        Click(|h| st_title(h)),
        Check("group title box"),
        Char('M'),
        Char('a'),
        Char('i'),
        Char('n'),
        Key(VK_RETURN),
        Expect("group renamed", |_, a| a.0.last().is_some_and(|g| g.0 == "Main")),
        // a folder's width from its menu (the first row's choices: Auto, Small, 2, 3, 4, 5 cells)
        Snap,
        RClick(|h| st_fold(h, 0)),
        Click(|h| matches!(h, Hit::CtxChip(0, 3))),
        Expect("folder made three wide", |b, a| st_size(b, a) == Some(2)),
        Click(|h| matches!(h, Hit::CtxChip(0, 1))),
        Expect("folder small", |b, a| st_size(b, a) == Some(0)),
        Key(VK_ESCAPE),
        // one step back and forward again
        Key(VK_ESCAPE),
        Open(PanelKind::Start),
        Click(|h| matches!(h, Hit::EditBtn)),
        Click(|h| matches!(h, Hit::EUndo)),
        Expect("undone", |b, a| st_size(b, a) == Some(2)),
        Click(|h| matches!(h, Hit::ERedo)),
        Expect("done again", |b, a| st_size(b, a) == Some(0)),
        Click(|h| matches!(h, Hit::EditBtn)),
        // all apps over the page and back
        Click(|h| matches!(h, Hit::StartTab(1))),
        Click(|h| matches!(h, Hit::ListWide)),
        Check("all apps over the page"),
        Click(|h| matches!(h, Hit::ListWide)),
        WheelAt(|h| matches!(h, Hit::GTitle(_)), -4800),
        // Hide a visible section and restore it, then move the permanent list.
        Click(|h| matches!(h, Hit::EditBtn)),
        Check("edit mode"),
        Snap,
        Click(|h| st_hide(h, SEC_FREQ)),
        Expect("frequent hidden", |b, a| b.2.iter().any(|k| k == SEC_FREQ) && !a.2.iter().any(|k| k == SEC_FREQ)),
        Click(|h| matches!(h, Hit::SecShow(0))),
        Expect("frequent shown again", |_, a| a.2.iter().any(|k| k == SEC_FREQ)),
        Press(|h| matches!(h, Hit::SecGrip(crate::startlay::ALL_SEC))),
        DragTo(|h| matches!(h, Hit::EditBtn), 0),
        DragTo(|h| matches!(h, Hit::EditBtn), 10),
        Check("all apps carried"),
        Release,
        Check("all apps at the right"),
        Click(|h| matches!(h, Hit::EditReset)),
        Expect("layout reset", |_, a| a.2 == [SEC_FAVS, SEC_FREQ, SEC_RECENT, SEC_FILES, SEC_PINNED]),
        Click(|h| matches!(h, Hit::EditBtn)),
        Check("edit mode off"),
        Click(|h| matches!(h, Hit::StartTab(1))),
        // drags (the right column at its end: the last group and the room below it show). The items make room as
        // the pointer moves; where it lands is read on the items at rest
        WheelAt(|h| matches!(h, Hit::GTitle(_)), -4800),
        Check("column at its end"),
        // 1. an app after another app of its group
        Snap,
        Press(|h| st_app(h, 0)),
        DragTo(|h| st_app(h, 0), 30),
        DragRest(|g| st_rest_app(g, 1), 40),
        Check("place held after an app"),
        Release,
        Expect("dropped after an app", |b, a| st_placed(b, a, true)),
        // 2. an app before another
        Snap,
        Press(|h| st_app(h, 2)),
        DragTo(|h| st_app(h, 2), 30),
        DragRest(|g| st_rest_app(g, 0), -40),
        Release,
        Expect("dropped before an app", |b, a| st_placed(b, a, false)),
        // 3. next to nowhere and Esc: nothing changes
        Snap,
        Press(|h| st_app(h, 1)),
        DragTo(|h| st_app(h, 1), 30),
        DragTo(|h| matches!(h, Hit::User), 0),
        Check("no place far from the groups"),
        Release,
        Press(|h| st_app(h, 1)),
        DragTo(|h| st_app(h, 1), 30),
        DragRest(|g| st_rest_app(g, 0), -40),
        Key(VK_ESCAPE),
        Release,
        Check("drag dropped by Esc"),
        Expect("nothing changed", |b, a| a.0 == b.0 && a.1 == b.1),
        // 4. below the last group: a new group (its title typed after; Enter keeps it)
        Snap,
        Press(|h| st_app(h, 0)),
        DragTo(|h| st_app(h, 0), 30),
        DragNew,
        Check("new group room"),
        Release,
        Char('Z'),
        Key(VK_RETURN),
        Expect("new group made by dragging", |b, a| st_new_group(b, a, "Z")),
        // 5. into another group: the new group's app back before an app of the group above (the new group goes)
        Snap,
        Press(|h| st_app(h, 0)),
        DragTo(|h| st_app(h, 0), 30),
        DragRest(|g| st_prev_app(g, 0), -40),
        Release,
        Expect("into another group", |b, a| st_placed(b, a, false) && a.0.len() + 1 == b.0.len()),
        // 6. an app resting on another: the two make a folder (it opens, its name typed after)
        Snap,
        Press(|h| st_app(h, 0)),
        DragTo(|h| st_app(h, 0), 30),
        DragRest(|g| st_rest_app(g, 1), 0),
        DragRest(|g| st_rest_app(g, 1), 3),
        Check("folder ring"),
        Release,
        Char('Q'),
        Key(VK_RETURN),
        Expect("folder made by dragging", |b, a| st_merged(b, a, "Q")),
        // 7. an app carried out of the open folder (it closes) before an item of the last group
        Snap,
        Press(|h| matches!(h, Hit::FApp(0))),
        DragTo(|h| matches!(h, Hit::FApp(0)), 30),
        DragTo(|h| matches!(h, Hit::User), 0),
        Check("folder closed by the drag"),
        DragRest(|g| g.last().map(|x| (x.gi, 0)), -40),
        Release,
        Expect("out of the folder", |b, a| st_placed(b, a, false)),
        // 8. Restore the side column after Reset, then drag from All apps onto a group.
        Click(|h| matches!(h, Hit::EditBtn)),
        Click(|h| matches!(h, Hit::SecShow(0))),
        Click(|h| matches!(h, Hit::EditBtn)),
        WheelAt(|h| matches!(h, Hit::GTitle(_)), -4800),
        Snap,
        Press(|h| matches!(h, Hit::AllApp(_))),
        DragTo(|h| matches!(h, Hit::AllApp(_)), 30),
        DragRest(|g| g.last().map(|x| (x.gi, 0)), 40),
        Release,
        Expect("pinned from All apps", |b, a| st_placed(b, a, true)),
        // 9. a folder's menu (three rows of choices, a line, then its actions): renamed (it opens with its name as a text box), ungrouped; then Sort into folders
        RClick(|h| st_fold(h, 0)),
        Click(|h| matches!(h, Hit::Ctx(4))),
        Check("folder rename from its menu"),
        Char('R'),
        Key(VK_RETURN),
        Expect("folder renamed", |_, a| a.1.iter().any(|f| f.0 == "R")),
        Key(VK_ESCAPE),
        Snap,
        RClick(|h| st_fold(h, 0)),
        Click(|h| matches!(h, Hit::Ctx(7) | Hit::Ctx(8))),
        Expect("ungrouped", |b, a| a.1.len() + 1 == b.1.len()),
        RClick(|h| st_title(h)),
        Click(|h| matches!(h, Hit::Ctx(4))),
        Expect("sorted into folders", |_, a| a.0.iter().all(|g| g.1.iter().all(|x| x.starts_with(FOLDER)))),
        Check("after the drags"),
        Char('n'),
        Char('o'),
        Check("start search"),
        Key(VK_DOWN),
        Key(VK_TAB),
        Char('\u{8}'),
        Char('\u{8}'),
        Check("back home"),
        Key(VK_ESCAPE),
        // round 6: the new settings (test data only; never the on/off switch, never a desktop button)
        Open(PanelKind::Settings),
        Check("settings open"),
        // the Settings window's sections (Appearance, Layout, Status, AI)
        Click(|h| matches!(h, Hit::SetNav(0))),
        Click(|h| matches!(h, Hit::QSlider(1))),
        Check("transparency slider"),
        Click(|h| matches!(h, Hit::QSlider(0))),
        Click(|h| matches!(h, Hit::SetOpt(0, 2))),
        Click(|h| matches!(h, Hit::SetOpt(0, 0))),
        Click(|h| matches!(h, Hit::SetNav(1))),
        Check("settings layout"),
        Click(|h| matches!(h, Hit::SetOpt(12, 1))),
        Check("left desktops"),
        Click(|h| matches!(h, Hit::SetOpt(30, 2))),
        Check("left off"),
        Click(|h| matches!(h, Hit::SetOpt(12, 0))),
        // maximized apps (Sajjad 2026-12-01): Reserve space keeps the islands with a strip under them, Full screen
        // sends them away; one choice for the islands and the full-width bar
        Click(|h| matches!(h, Hit::SetOpt(39, 1))),
        MaxWin(true),
        Check("maximized, reserve space"),
        // the test window took the focus: the settings page closed
        Open(PanelKind::Settings),
        Click(|h| matches!(h, Hit::SetNav(1))),
        Click(|h| matches!(h, Hit::SetOpt(39, 0))),
        Check("maximized, full screen"),
        MinWin,
        // a page of an island keeps it out over the maximized app (the test window took the focus: the
        // settings page closed)
        Open(PanelKind::Start),
        Check("start keeps the apps island out"),
        Key(VK_ESCAPE),
        Open(PanelKind::Settings),
        Click(|h| matches!(h, Hit::SetNav(1))),
        Click(|h| matches!(h, Hit::SetOpt(35, 1))),
        Check("full width, maximized, full screen"),
        Click(|h| matches!(h, Hit::SetOpt(39, 1))),
        Check("full width, maximized, reserve space"),
        MaxWin(false),
        Check("full width, app gone"),
        Click(|h| matches!(h, Hit::SetOpt(39, 0))),
        Click(|h| matches!(h, Hit::SetOpt(35, 0))),
        Check("islands again"),
        // quick flips (shot 107: the bar lagged, lost its glass and its strip): every window still has its glass
        // and the strip asked for is the one the settings mean once they settle
        Flip,
        Check("right after quick flips"),
        Check("quick flips settled"),
        // the keys move through the sections; the Status page (meter, VPN tiles) and the AI page
        Key(VK_DOWN),
        Check("settings start"),
        Key(VK_DOWN),
        Check("settings status"),
        Key(VK_DOWN),
        Check("settings ai"),
        Wheel(-240),
        Wheel(240),
        Check("settings scrolled"),
        Key(VK_UP),
        Key(VK_ESCAPE),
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

/// The Start sections as last drawn (the self-test's step finders read them).
static ST_SECS: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());
/// The groups as last drawn: each one's index and its items (with a folder's size; 9 for an app).
static ST_GRPS: Mutex<Vec<(usize, Vec<(String, u8)>)>> = Mutex::new(Vec::new());
/// The last carried item and the item it was let go next to (or "" for a new group).
static ST_MOVE: Mutex<Option<(String, String)>> = Mutex::new(None);

/// The shown index of section `key`.
fn st_sec(key: &str) -> Option<usize> {
    ST_SECS.lock().ok()?.iter().position(|x| x.0 == key)
}
fn st_hide(h: &Hit, key: &str) -> bool {
    st_sec(key).is_some_and(|k| *h == Hit::SecHide(k))
}
/// Item n of the last group that is an app (folder false) or a folder (true).
fn st_nth(folder: bool, n: usize) -> Option<Hit> {
    let g = ST_GRPS.lock().ok()?;
    let (gi, items) = g.last()?;
    let ii = items.iter().enumerate().filter(|(_, x)| x.0.starts_with(FOLDER) == folder).nth(n)?.0;
    Some(Hit::GItem(*gi, ii))
}
fn st_app(h: &Hit, n: usize) -> bool {
    st_nth(false, n) == Some(*h)
}
fn st_fold(h: &Hit, n: usize) -> bool {
    st_nth(true, n) == Some(*h)
}
/// A small folder of any group (the first one on show is pointed at).
fn st_small(h: &Hit) -> bool {
    let Hit::GItem(gi, ii) = *h else { return false };
    let Ok(g) = ST_GRPS.lock() else { return false };
    g.iter().any(|(k, items)| *k == gi && items.get(ii).is_some_and(|x| x.0.starts_with(FOLDER) && x.1 == 0))
}
/// The last group's title.
fn st_title(h: &Hit) -> bool {
    ST_GRPS.lock().ok().and_then(|g| g.last().map(|x| x.0)).is_some_and(|gi| *h == Hit::GTitle(gi))
}
/// The resting app n of the last group (the carried one left out).
fn st_rest_app(g: &[GroupDrawn], n: usize) -> Option<(usize, usize)> {
    let x = g.last()?;
    let k = x.rest.iter().enumerate().filter(|(_, r)| !r.0.starts_with(FOLDER)).nth(n)?.0;
    Some((x.gi, k))
}
/// The resting app n of the group before the last.
fn st_prev_app(g: &[GroupDrawn], n: usize) -> Option<(usize, usize)> {
    let x = g.get(g.len().checked_sub(2)?)?;
    let k = x.rest.iter().enumerate().filter(|(_, r)| !r.0.starts_with(FOLDER)).nth(n)?.0;
    Some((x.gi, k))
}
/// The size the first folder of the last group has now (the folder is named in the snapshot before).
fn st_size(b: &StSnap, a: &StSnap) -> Option<u8> {
    let name = b.0.last()?.1.iter().find_map(|x| x.strip_prefix(FOLDER))?.to_string();
    a.3.iter().find(|x| x.0 == name).map(|x| x.1)
}
/// The carried item lies right after (or before) the item it was let go next to, and nothing else moved.
fn st_placed(b: &StSnap, a: &StSnap, after: bool) -> bool {
    let Some((c, t)) = ST_MOVE.lock().ok().and_then(|g| g.clone()) else { return false };
    let Some(list) = a.0.iter().find(|g| g.1.contains(&t)).map(|g| &g.1) else { return false };
    let (Some(ic), Some(it)) = (list.iter().position(|x| *x == c), list.iter().position(|x| *x == t)) else { return false };
    let next = if after { ic == it + 1 } else { ic + 1 == it };
    // a folder it emptied went with it
    let gone = |x: &String| x.strip_prefix(FOLDER).is_some_and(|n| !a.1.iter().any(|f| f.0 == n));
    let strip = |s: &StSnap| s.0.iter().map(|g| g.1.iter().filter(|x| **x != c && !gone(x)).cloned().collect::<Vec<_>>()).filter(|v| !v.is_empty()).collect::<Vec<_>>();
    next && strip(a) == strip(b) && !a.1.iter().any(|f| f.1.contains(&c))
}
/// A new group at the end, named `name`, holding only the carried item.
fn st_new_group(b: &StSnap, a: &StSnap, name: &str) -> bool {
    let Some((c, _)) = ST_MOVE.lock().ok().and_then(|g| g.clone()) else { return false };
    a.0.len() == b.0.len() + 1 && a.0.last().is_some_and(|g| g.0 == name && g.1 == [c])
}
/// A new folder `name` holding the carried app and the app it rested on.
fn st_merged(b: &StSnap, a: &StSnap, name: &str) -> bool {
    let Some((c, t)) = ST_MOVE.lock().ok().and_then(|g| g.clone()) else { return false };
    a.1.len() == b.1.len() + 1 && a.1.iter().any(|f| f.0 == name && f.1.contains(&c) && f.1.contains(&t))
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
        let asked: Vec<i32> = rtbcore::taskbar::reserve_now().iter().map(|x| x.1).collect();
        let want: Vec<i32> = self.bars.iter().filter_map(|b| self.strip_px(b)).collect();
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
        if let Ok(mut g) = ST_SECS.lock() {
            *g = self.m.start_secs.iter().map(|x| (x.key.clone(), x.ids.len())).collect();
        }
        if let Ok(mut g) = ST_GRPS.lock() {
            *g = self.m.start_grps.iter().map(|x| (x.gi, x.items.iter().map(|k| (k.clone(), k.strip_prefix(FOLDER).map(|n| self.m.cfg.fsize(n)).unwrap_or(9))).collect())).collect();
        }
        let snap = |m: &Model| -> StSnap { (m.cfg.groups().to_vec(), m.cfg.start_folders.clone(), m.cfg.start_shown(), m.cfg.start_folders.iter().map(|f| (f.0.clone(), m.cfg.fsize(&f.0))).collect()) };
        let panel = self.panel.as_ref().map(|p| (p.surf.hwnd, p.hits.clone(), p.rect));
        let post = |h: HWND, msg: u32, wp: usize, lp: isize| unsafe {
            let _ = PostMessageW(Some(h), msg, WPARAM(wp), LPARAM(lp));
        };
        let at = |hits: &[(R, Hit)], rect: R, f: fn(&Hit) -> bool| hits.iter().find(|(_, h)| f(h)).map(|(r, hit)| {
            // The centre of an expanded card belongs to an app. Target the folder heading.
            let header = matches!(hit, Hit::GItem(..)) && hits.iter().any(|(child, h)| matches!(h, Hit::GSub(..)) && child.has(r.cx(), r.cy()));
            let y = if header { r.y + 10.0 } else { r.cy() };
            ((r.cx() - rect.x) as i32, (y - rect.y) as i32)
        });
        let lp = |x: i32, y: i32| ((y as isize & 0xFFFF) << 16) | (x as isize & 0xFFFF);
        let what = match st {
            Step::Open(k) => {
                self.open_panel(k, 0);
                format!("open {k:?}")
            }
            Step::Loose => {
                // apps not on Start yet are pinned (they land in the last group); short of four, the smallest folder
                // of the last group is ungrouped
                // Automatic cards may have no small folder for this test.
                if let Some(name) = self.m.cfg.groups().last().and_then(|g| g.1.iter().find_map(|x| x.strip_prefix(FOLDER))).map(str::to_owned) {
                    self.m.cfg.set_fsize(&name, 0);
                }
                let free: Vec<String> = self.m.apps.iter().filter(|a| !self.m.cfg.on_start(&a.id) && !a.path.is_empty()).take(4).map(|a| a.id.clone()).collect();
                for id in &free {
                    self.m.cfg.pin_start(id);
                }
                let mut ungrouped = None;
                if free.len() < 4 {
                    let last = self.m.cfg.groups().last().map(|g| g.1.clone()).unwrap_or_default();
                    let small = last.iter().filter_map(|x| x.strip_prefix(FOLDER)).min_by_key(|n| self.m.cfg.folder_apps(n).len()).map(String::from);
                    if let Some(n) = small {
                        self.m.cfg.ungroup(&n);
                        ungrouped = Some(n);
                    }
                }
                self.paint_panel();
                format!("loose apps: {} pinned, ungrouped {ungrouped:?}; last group {:?}", free.len(), self.m.cfg.groups().last())
            }
            Step::DragRest(f, dx) => {
                let carried = self.m.sdrag.as_ref().map(|d| d.id.clone());
                match (f(&self.m.start_grps), self.panel.as_ref().map(|p| (p.surf.hwnd, p.rect))) {
                    (Some((gi, k)), Some((h, rect))) => match self.m.start_grps.iter().find(|g| g.gi == gi).and_then(|g| g.rest.get(k)).cloned() {
                        Some((key, r)) => {
                            if let Ok(mut g) = ST_MOVE.lock() {
                                *g = carried.clone().map(|c| (c, key.clone()));
                            }
                            let (x, y) = ((r.cx() + r.w * dx as f32 / 100.0 - rect.x) as i32, (r.cy() - rect.y) as i32);
                            post(h, WM_MOUSEMOVE, 1, lp(x - 3, y));
                            post(h, WM_MOUSEMOVE, 1, lp(x, y));
                            format!("carried {carried:?} to {key} of group {gi} at {x},{y}")
                        }
                        None => "drag: no such item".into(),
                    },
                    _ => "drag: nothing to point at".into(),
                }
            }
            Step::DragNew => {
                let carried = self.m.sdrag.as_ref().map(|d| d.id.clone());
                // the column's glide to its end is not waited for
                self.m.sec_scroll = self.m.sec_target;
                self.paint_panel();
                match (self.m.new_group_r, self.panel.as_ref().map(|p| (p.surf.hwnd, p.rect))) {
                    (Some(r), Some((h, rect))) => {
                        if let Ok(mut g) = ST_MOVE.lock() {
                            *g = carried.clone().map(|c| (c, String::new()));
                        }
                        let (x, y) = ((r.cx() - rect.x) as i32, (r.cy() - rect.y) as i32);
                        post(h, WM_MOUSEMOVE, 1, lp(x - 3, y));
                        post(h, WM_MOUSEMOVE, 1, lp(x, y));
                        format!("carried {carried:?} to the new group room at {x},{y}")
                    }
                    _ => "drag: no new group room".into(),
                }
            }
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
            Step::SeedUse => {
                let ids: Vec<String> = self.m.cfg.start_folders.first().map(|f| f.1.clone()).unwrap_or_default();
                let v: Vec<(String, u32)> = ids.iter().take(3).enumerate().map(|(i, id)| (id.clone(), 5 - 2 * i as u32)).collect();
                crate::usage::seed(&v);
                self.paint_panel();
                format!("launch counts {v:?}")
            }
            Step::Snap => {
                let now: StSnap = snap(&self.m);
                if let Ok(mut g) = ST_SNAP.lock() {
                    *g = Some(now);
                }
                "snap".into()
            }
            Step::Expect(name, f) => {
                let now: StSnap = snap(&self.m);
                let before = ST_SNAP.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
                // a wrong shape (a missing folder) is a failure too, not a crash
                match std::panic::catch_unwind(|| f(&before, &now)) {
                    Ok(true) => format!("expect {name}: ok"),
                    _ => format!("expect {name}: FAIL, before {before:?}, now {now:?}"),
                }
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
            Step::Overlays => match self.panel.as_ref() {
                Some(p) => {
                    let first = |x: f32, y: f32| p.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h);
                    let over: Vec<(R, Hit)> = p.hits.iter().filter(|(_, h)| matches!(h, Hit::Foot(_) | Hit::EditBtn | Hit::User | Hit::StartField)).cloned().collect();
                    let mut bad: Vec<String> = vec![];
                    for (r, h) in &over {
                        // a grid of points all over the control: each one reaches the control itself
                        for i in 0..6 {
                            for j in 0..6 {
                                let (x, y) = (r.x + r.w * (i as f32 + 0.5) / 6.0, r.y + r.h * (j as f32 + 0.5) / 6.0);
                                if first(x, y) != Some(*h) {
                                    bad.push(format!("{h:?} at {x:.0},{y:.0} gives {:?}", first(x, y)));
                                }
                            }
                        }
                    }
                    let is_content = |h: &Hit| matches!(h, Hit::Recent(_) | Hit::StartTab(_) | Hit::GItem(..) | Hit::GSub(..) | Hit::GMore(..) | Hit::GTitle(_) | Hit::AllApp(_) | Hit::Tile(..) | Hit::Letter(_));
                    let foot_top = over.iter().filter(|(_, h)| matches!(h, Hit::Foot(_))).map(|(r, _)| r.y).fold(f32::MAX, f32::min);
                    let field_b = over.iter().filter(|(_, h)| *h == Hit::StartField).map(|(r, _)| r.b()).fold(0.0, f32::max);
                    let content: Vec<&(R, Hit)> = p.hits.iter().filter(|(_, h)| is_content(h)).collect();
                    let low = content.iter().map(|(r, _)| r.b()).fold(0.0, f32::max);
                    let high = content.iter().map(|(r, _)| r.y).fold(f32::MAX, f32::min);
                    if low > foot_top || high < field_b {
                        bad.push(format!("content reaches {high:.0}..{low:.0}, past the field's end {field_b:.0} or the footer's top {foot_top:.0}"));
                    }
                    format!("overlays {}: {} controls, {} content hits between {high:.0} and {low:.0} (field ends {field_b:.0}, footer buttons start {foot_top:.0}), scroll {:.0} / {:.0}{}", if bad.is_empty() && !over.is_empty() { "ok" } else { "FAIL" }, over.len(), content.len(), self.m.sec_scroll, self.m.all_scroll, if bad.is_empty() { String::new() } else { format!(" {:?}", &bad[..bad.len().min(4)]) })
                }
                None => "overlays FAIL: no page open".into(),
            },
            Step::Check(name) => {
                let p = self.panel.as_ref();
                format!(
                    "check {name}: page {:?}, view {:?}, sections {:?}, hidden {:?}, all at right {}, edit {}, open folder {:?}, scroll {:.0}/{:.0}, nav {}, section carried {:?}, drag {:?}, sel {}, scope {}, query {:?}, hits {}, menu {}, letters {}, scroll {:.0}/{:.0}, rect {:?}, renaming {:?} {:?}, groups {:?}, qpage {:?}, best acts {}, folders {:?}, tile page {} of {}, carried {:?}, tiles {:?}, islands {}",
                    p.map(|p| p.kind),
                    self.m.start_view,
                    self.m.start_secs.iter().map(|x| format!("{} {}", x.key, x.ids.len())).collect::<Vec<_>>(),
                    self.m.cfg.start_hidden,
                    self.m.cfg.start_all_right,
                    self.m.start_edit,
                    self.m.open_folder,
                    self.m.sec_scroll,
                    self.m.sec_target,
                    self.m.start_nav.len(),
                    self.m.secdrag.as_ref().map(|d| (d.key.clone(), d.moved, d.to)),
                    self.m.sdrag.as_ref().map(|d| (d.moved, d.at, d.src.clone(), d.over.clone())),
                    self.m.sel,
                    self.m.scope,
                    self.m.query.text,
                    p.map(|p| p.hits.len()).unwrap_or(0),
                    self.m.ctx.as_ref().map(|c| c.rows.len()).unwrap_or(0),
                    self.m.letters,
                    self.m.all_scroll,
                    self.m.all_target,
                    p.map(|p| p.rect),
                    self.m.rename_key,
                    self.m.renaming.as_ref().map(|f| f.text.clone()),
                    self.m.cfg.groups().iter().map(|g| format!("{}: {}", g.0, g.1.join(", "))).collect::<Vec<_>>(),
                    self.m.qpage,
                    p.map(|p| p.hits.iter().filter(|(_, h)| matches!(h, Hit::BestAct(_))).count()).unwrap_or(0),
                    self.m.cfg.start_folders.iter().map(|f| format!("{} ({}) {}", f.0, match self.m.cfg.fsize(&f.0) { AUTO => "auto".to_string(), k => k.to_string() }, f.1.len())).collect::<Vec<_>>(),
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
                    Step::Char(c) => {
                        post(h, WM_CHAR, c as usize, 0);
                        format!("char {c:?}")
                    }
                    Step::Wheel(d) => {
                        post(h, WM_MOUSEWHEEL, (d as i16 as u16 as usize) << 16, 0);
                        format!("wheel {d}")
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
                    Step::Flick(f, dx) => match hits.iter().find(|(_, hh)| f(hh)) {
                        Some((r, _)) => {
                            let (x, y) = ((r.cx() + r.w * dx as f32 / 100.0 - rect.x) as i32, (r.cy() - rect.y) as i32);
                            post(h, WM_MOUSEMOVE, 1, lp(x - 3, y));
                            post(h, WM_MOUSEMOVE, 1, lp(x, y));
                            post(h, WM_LBUTTONUP, 0, lp(x, y));
                            format!("flick to {x},{y}")
                        }
                        None => "flick: nothing to point at".into(),
                    },
                    Step::Move(f) | Step::Click(f) | Step::RClick(f) => match at(&hits, rect, f) {
                        Some((x, y)) => {
                            post(h, WM_MOUSEMOVE, 0, lp(x, y));
                            match st {
                                Step::Click(_) => {
                                    post(h, WM_LBUTTONDOWN, 1, lp(x, y));
                                    post(h, WM_LBUTTONUP, 0, lp(x, y));
                                }
                                Step::RClick(_) => post(h, WM_RBUTTONUP, 0, lp(x, y)),
                                _ => {}
                            }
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
        assert_eq!(page_island(PanelKind::Start), Some(APPS));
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
