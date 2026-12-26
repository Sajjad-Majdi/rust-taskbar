//! The bar's small windows of their own (Smooth's tools, Sajjad 2026-12-26): the clipboard list (Win+V), the window
//! switcher with live windows (Alt+Tab), a screenshot that waits on the bar and its pen, a login code from a
//! notification, and a window carried by its preview.
//!
//! Each is one glass window, made when it opens and gone when it closes: nothing of them stays in memory while they
//! are shut. The keys of Win+V and Alt+Tab come from the keyboard hook (rtbcore::winkey); the clipboard from
//! WM_CLIPBOARDUPDATE on the bar's main window; the notifications from a worker that reads Windows' centre.
//!
//! Child module of `live`: it borrows the bar's device and theme, and works on the UI thread.
use super::*;
use rtbcore::cliphist::{self, Body, History};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;

pub(super) const POP_CLASS: &str = "RustTaskbarPop";
/// from the notification worker: new login codes wait in CODES
pub(super) const WM_POPS: u32 = WM_APP + 41;
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
/// timers on the bar's main window
const T_SWITCH: usize = 900;
const T_PASTE: usize = 901;
const T_SHOT: usize = 902;
const T_CODE: usize = 903;
const T_WINDRAG: usize = 904;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Clip,
    Switch,
    Shot,
    Code,
    Draw,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    /// a row of the clipboard list (its index in the list as shown)
    Row(usize),
    Pin(u64),
    Del(u64),
    Clear,
    /// a window card of the switcher (index in the filtered list)
    Card(usize),
    CardClose(usize),
    ShotPic,
    ShotEdit,
    ShotSave,
    ShotClose,
    CodeCopy,
    /// the pen: a colour, a width
    Ink(usize),
    Width(usize),
    Undo,
    Copy,
    Save,
    Close,
    /// the picture itself in the pen window (where one draws)
    Paper,
}

struct Win {
    kind: Kind,
    surf: Surface,
    /// its size on the screen (pixels)
    w: i32,
    h: i32,
    s: f32,
    hits: Vec<(R, Act)>,
    hover: Option<Act>,
    pressed: Option<Act>,
    born: Instant,
    shown: bool,
    thumbs: Vec<isize>,
    thumbs_for: Vec<(R, isize)>,
    bmps: HashMap<String, ID2D1Bitmap>,
}

struct Switch {
    /// hwnd, title, the app's icon key
    all: Vec<(isize, String, String)>,
    sel: usize,
    q: String,
    shown: bool,
}

struct Shot {
    img: Arc<rtbcore::icons::Image>,
    file: std::path::PathBuf,
    until: Instant,
    saved: bool,
    /// being carried out right now: the window stays until the drop
    dragging: bool,
}

struct Code {
    code: String,
    app: String,
    until: Instant,
    copied: Option<Instant>,
}

/// The pen on a screenshot: strokes in the picture's own pixels.
struct Draw {
    img: Arc<rtbcore::icons::Image>,
    strokes: Vec<(usize, usize, Vec<(f32, f32)>)>,
    ink: usize,
    width: usize,
    /// where the picture stands in the window, and its scale there
    paper: R,
    k: f32,
    drawing: bool,
    said: Option<(&'static str, Instant)>,
}

/// One window being carried by its preview.
struct Carry {
    hw: isize,
    start: (i32, i32),
    moving: bool,
    was_max: bool,
    grab: (i32, i32),
    mon0: isize,
}

#[derive(Default)]
struct State {
    wins: Vec<Win>,
    hist: Option<History>,
    clip_q: String,
    clip_sel: usize,
    clip_scroll: f32,
    clip_follow: bool,
    /// the window that had the keys before Win+V
    clip_prev: isize,
    sw: Option<Switch>,
    shot: Option<Shot>,
    shot_down: Option<(f32, f32)>,
    code: Option<Code>,
    draw: Option<Draw>,
    /// Print Screen or Win+Shift+S was pressed: the next picture on the clipboard is a screenshot
    snap: Option<Instant>,
    /// a paste waits for the keys to be let go: (window, since)
    paste: Option<(isize, Instant)>,
    carry: Option<Carry>,
    feats: (bool, bool, bool, bool),
    started: bool,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}

/// The login codes the worker found: (code, app).
static CODES: Mutex<Vec<(String, String)>> = Mutex::new(vec![]);
/// Is the login-code worker wanted?
static CODES_ON: AtomicBool = AtomicBool::new(false);

const INKS: [u32; 6] = [0xFF3B30, 0xFF9F0A, 0xFFD60A, 0x30D158, 0x0A84FF, 0xFFFFFF];
const WIDTHS: [f32; 3] = [3.0, 6.0, 12.0];

fn rgb(c: u32) -> C {
    C(((c >> 16) & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0, 1.0)
}

fn main_hwnd() -> HWND {
    HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _)
}

/// What a window of ours needs from the bar: its device, its colours, whether glass blurs.
struct Cx {
    dev: &'static Dev,
    t: Theme,
    blur: bool,
}

fn cx() -> Option<Cx> {
    with_app(|a| Cx { dev: a.dev, t: bar_theme(&a.m), blur: a.m.cfg.blur && blur_now(a.m.cfg.clear()) })
}

// ---------------------------------------------------------------------------------------------------------------
// start, settings, messages

pub(super) fn register() {
    unsafe {
        let Ok(inst) = GetModuleHandleW(None) else { return };
        let cls = util::wide(POP_CLASS);
        let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(pop_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&wc);
    }
}

/// The bar's main window is there: the clipboard is followed, the keys are asked for, the notifications read.
pub(super) fn start(main: HWND, more: &crate::barmore::BarMore) {
    let first = ST.with_borrow_mut(|st| !std::mem::replace(&mut st.started, true));
    if first {
        unsafe {
            let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(main);
        }
        std::thread::spawn(codes_worker);
    }
    follow(more);
}

/// The tools' switches changed (or the bar started).
pub(super) fn follow(more: &crate::barmore::BarMore) {
    use rtbcore::winkey::*;
    let mut bits = 0;
    if more.clip_list {
        bits |= FEAT_CLIP;
    }
    if more.switcher {
        bits |= FEAT_SWITCH;
    }
    set_features(bits);
    CODES_ON.store(more.codes, Ordering::SeqCst);
    ST.with_borrow_mut(|st| st.feats = (more.clip_list, more.switcher, more.codes, more.shot_linger));
    if !more.switcher {
        close(Kind::Switch);
        end_switching();
    }
}

/// A key the hook gave the bar (rtbcore::winkey ACT_CLIP .. ACT_SNAP). True: it was one of these.
pub(super) fn key(act: usize, lp: usize) -> bool {
    use rtbcore::winkey::*;
    match act {
        ACT_CLIP => toggle_clip(),
        ACT_SWITCH => switch_step(if lp & 1 == 1 { -1 } else { 1 }),
        ACT_SWITCH_KEY => switch_key((lp & 0xFFFF) as u32, lp >> 16 & 1 == 1),
        ACT_SWITCH_END => switch_end(lp == 1),
        ACT_SNAP => ST.with_borrow_mut(|st| st.snap = Some(Instant::now())),
        _ => return false,
    }
    true
}

/// Messages of the bar's main window that are ours. Some(result): handled.
pub(super) fn main_msg(m: u32, wp: WPARAM) -> Option<LRESULT> {
    match m {
        WM_CLIPBOARDUPDATE => {
            copied();
            Some(LRESULT(0))
        }
        WM_POPS => {
            let found = CODES.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default();
            if let Some((code, app)) = found.into_iter().last() {
                show_code(code, app);
            }
            Some(LRESULT(0))
        }
        WM_TIMER => {
            match wp.0 {
                T_SWITCH => {
                    unsafe {
                        let _ = KillTimer(Some(main_hwnd()), T_SWITCH);
                    }
                    let go = ST.with_borrow_mut(|st| st.sw.as_mut().map(|s| !std::mem::replace(&mut s.shown, true)).unwrap_or(false));
                    if go {
                        open_switch();
                    }
                }
                T_PASTE => paste_tick(),
                T_SHOT => shot_tick(),
                T_CODE => code_tick(),
                T_WINDRAG => carry_tick(),
                _ => return None,
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// windows

/// The monitor of the window in front (where a tool opens).
fn front_monitor() -> Option<monitors::Monitor> {
    let fg = unsafe { GetForegroundWindow() };
    monitors::of_window(fg).or_else(|| monitors::list().into_iter().find(|m| m.primary))
}

/// The status island of the bar on this monitor, on the screen (where notes from the bar stand), or the work area's
/// lower right corner.
fn status_anchor(mon: &monitors::Monitor) -> (i32, i32, i32, i32) {
    let isl = with_app(|a| {
        let b = a.bars.iter().find(|b| b.mon.handle == mon.handle)?;
        let r = b.lay.rest[STATUS];
        (r.w > 0.0).then(|| (b.origin.0 + r.x as i32, b.origin.1 + r.y as i32, b.origin.0 + r.r() as i32, b.origin.1 + r.b() as i32))
    })
    .flatten();
    isl.unwrap_or((mon.work.right - 300, mon.work.bottom, mon.work.right - 12, mon.work.bottom))
}

/// A tool's window at (x, y), w x h on the screen. `keys`: it takes the keyboard (the clipboard list, the pen).
fn make(kind: Kind, x: i32, y: i32, w: i32, h: i32, s: f32, keys: bool) -> bool {
    let Some(c) = cx() else { return false };
    let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | if keys { WINDOW_EX_STYLE(0) } else { WS_EX_NOACTIVATE };
    let Some(hwnd) = create_window(POP_CLASS, ex, x, y, w, h) else { return false };
    let Some(mut surf) = glass_surface(c.dev, hwnd, c.blur, true) else {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return false;
    };
    if let Some(sw) = surf.swap.as_mut() {
        let _ = sw.resize(&surf.cv, w as u32, h as u32);
    }
    if surf.glass.is_none() {
        set_region(hwnd, &[(0, 0, w, h)], (18.0 * s) as i32);
    }
    let win = Win { kind, surf, w, h, s, hits: vec![], hover: None, pressed: None, born: Instant::now(), shown: false, thumbs: vec![], thumbs_for: vec![], bmps: HashMap::new() };
    ST.with_borrow_mut(|st| {
        if let Some(i) = st.wins.iter().position(|w| w.kind == kind) {
            let old = st.wins.remove(i);
            drop_win(old);
        }
        st.wins.push(win);
    });
    true
}

fn drop_win(w: Win) {
    unsafe {
        for th in &w.thumbs {
            let _ = windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail(*th);
        }
    }
    destroy_surface(w.surf);
}

fn close(kind: Kind) {
    let w = ST.with_borrow_mut(|st| st.wins.iter().position(|w| w.kind == kind).map(|i| st.wins.remove(i)));
    if let Some(w) = w {
        drop_win(w);
    }
    // (the keys stay the switcher's until Alt is let go: an app then sees no lone Alt that opens its menu)
    if kind == Kind::Switch {
        ST.with_borrow_mut(|st| st.sw = None);
    }
}

fn is_open(kind: Kind) -> bool {
    ST.with_borrow(|st| st.wins.iter().any(|w| w.kind == kind))
}

fn hwnd_of(kind: Kind) -> Option<HWND> {
    ST.with_borrow(|st| st.wins.iter().find(|w| w.kind == kind).map(|w| w.surf.hwnd))
}

/// Paint a tool's window again.
fn paint(kind: Kind) {
    let Some(c) = cx() else { return };
    let taken = ST.with_borrow_mut(|st| st.wins.iter().position(|w| w.kind == kind).map(|i| st.wins.remove(i)));
    let Some(mut w) = taken else { return };
    ST.with_borrow_mut(|st| draw_win(&mut w, st, &c));
    ST.with_borrow_mut(|st| st.wins.push(w));
}

fn draw_win(w: &mut Win, st: &mut State, c: &Cx) {
    let t = &c.t;
    let s = w.s;
    let full = R::new(0.0, 0.0, w.w as f32, w.h as f32);
    let rad = match w.kind {
        Kind::Code => 18.0,
        Kind::Shot => 16.0,
        _ => 20.0,
    } * s;
    let cv = &w.surf.cv;
    unsafe {
        cv.dc.BeginDraw();
        cv.offset(0.0, 0.0);
        cv.clear(C(0.0, 0.0, 0.0, 0.0));
    }
    crate::ui::glass(cv, t, full, rad, s, None, true, c.blur);
    let mut hits = vec![];
    let mut frames = vec![];
    let hover = w.hover;
    let pressed = w.pressed;
    match w.kind {
        Kind::Clip => draw_clip(cv, t, st, &mut w.bmps, full, s, hover, &mut hits),
        Kind::Switch => frames = draw_switch(cv, t, st, &mut w.bmps, full, s, hover, &mut hits),
        Kind::Shot => draw_shot(cv, t, st, &mut w.bmps, full, s, hover, &mut hits),
        Kind::Code => draw_code(cv, t, st, full, s, hover, &mut hits),
        Kind::Draw => draw_pen(cv, t, st, &mut w.bmps, full, s, hover, &mut hits),
    }
    if let Some(p) = pressed
        && let Some((r, _)) = hits.iter().find(|(_, a)| *a == p)
        && !matches!(p, Act::Paper | Act::ShotPic)
    {
        cv.fill_round(*r, 10.0 * s, t.press);
    }
    let _ = unsafe { cv.dc.EndDraw(None, None) };
    w.hits = hits;
    if let Some(sw) = &w.surf.swap {
        sw.present();
    }
    if w.thumbs_for != frames {
        for th in w.thumbs.drain(..) {
            unsafe {
                let _ = windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail(th);
            }
        }
        for (fr, hw) in &frames {
            if let Some(th) = thumbnail(w.surf.hwnd, HWND(*hw as *mut _), *fr) {
                w.thumbs.push(th);
            }
        }
        w.thumbs_for = frames;
    }
    if let Some(g) = w.surf.glass.as_mut() {
        if g.set(c.blur.then_some((full, rad)), 1.0) {
            g.commit();
        }
    }
    if !w.shown {
        w.shown = true;
        unsafe {
            let _ = ShowWindow(w.surf.hwnd, if w.kind == Kind::Clip || w.kind == Kind::Draw { SW_SHOW } else { SW_SHOWNA });
        }
    }
}

/// A picture of the model's icon store (apps, windows), made once per window.
fn icon_bmp(cv: &Canvas, bmps: &mut HashMap<String, ID2D1Bitmap>, key: &str, size: u32, dark: bool) -> Option<ID2D1Bitmap> {
    if let Some(b) = bmps.get(key) {
        return Some(b.clone());
    }
    let img = Model::load_icon_raw(key, size, dark)?;
    let b = cv.make_bitmap(img.w, img.h, &img.px)?;
    bmps.insert(key.to_string(), b.clone());
    Some(b)
}

fn pic_bmp(cv: &Canvas, bmps: &mut HashMap<String, ID2D1Bitmap>, key: &str, img: &rtbcore::icons::Image) -> Option<ID2D1Bitmap> {
    if let Some(b) = bmps.get(key) {
        return Some(b.clone());
    }
    let b = cv.make_bitmap(img.w, img.h, &img.px)?;
    bmps.insert(key.to_string(), b.clone());
    Some(b)
}

/// A picture `w` x `h` fitted into `r` (kept whole, centred).
fn fit(w: u32, h: u32, r: R) -> R {
    let k = (r.w / w.max(1) as f32).min(r.h / h.max(1) as f32);
    let (fw, fh) = ((w as f32 * k).round(), (h as f32 * k).round());
    R::new((r.x + (r.w - fw) / 2.0).round(), (r.y + (r.h - fh) / 2.0).round(), fw, fh)
}

/// A round button with a glyph; hover lights it.
#[allow(clippy::too_many_arguments)]
fn icon_btn(cv: &Canvas, t: &Theme, r: R, gl: u32, act: Act, hover: Option<Act>, s: f32, ink: C, hits: &mut Vec<(R, Act)>) {
    if hover == Some(act) {
        cv.fill_round(r, r.h / 2.0, t.hover);
    }
    cv.glyph(gl, r, 13.0 * s, ink);
    hits.push((r, act));
}

// ---------------------------------------------------------------------------------------------------------------
// the clipboard list

fn hist(st: &mut State) -> &mut History {
    st.hist.get_or_insert_with(cliphist::load_pinned)
}

/// Something new is on the clipboard: into the list; a picture right after a screenshot key waits on the bar.
fn copied() {
    // (with both tools off the clipboard is never read)
    if ST.with_borrow(|st| !st.feats.0 && !st.feats.3) {
        return;
    }
    let Some(body) = cliphist::read(main_hwnd()) else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let pic = if let Body::Pic(p, _) = &body { Some(p.clone()) } else { None };
    let (clip_on, shot_on, snapped) = ST.with_borrow_mut(|st| {
        let snapped = st.snap.is_some_and(|t| t.elapsed() < Duration::from_secs(45));
        if pic.is_some() && snapped {
            st.snap = None;
        }
        if st.feats.0 {
            hist(st).add(body, now);
        }
        (st.feats.0, st.feats.3, snapped)
    });
    if clip_on && is_open(Kind::Clip) {
        paint(Kind::Clip);
    }
    if let (Some(p), true, true) = (pic, shot_on, snapped) {
        // Snipping Tool says the same a moment later (or did just now): its notification is taken away as it comes
        std::thread::spawn(|| {
            let _com = util::Com::init();
            // (ticks are 100 ns)
            let since = rtbcore::notifs::ticks_now() - 5 * 10_000_000;
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(8) && !rtbcore::notifs::drop_snip(since) {
                std::thread::sleep(Duration::from_millis(60));
            }
        });
        show_shot(p);
    }
}

fn toggle_clip() {
    if is_open(Kind::Clip) {
        return close(Kind::Clip);
    }
    let Some(mon) = front_monitor() else { return };
    let s = mon.scale();
    let (w, h) = ((400.0 * s).round() as i32, (520.0 * s).round() as i32);
    // above the bar, in the middle of the screen of the window in front (where one was working)
    let x = (mon.work.left + mon.work.right) / 2 - w / 2;
    let y = mon.work.bottom - h - (14.0 * s) as i32;
    ST.with_borrow_mut(|st| {
        st.clip_prev = unsafe { GetForegroundWindow() }.0 as isize;
        st.clip_q.clear();
        st.clip_sel = 0;
        st.clip_scroll = 0.0;
        st.clip_follow = true;
        let _ = hist(st);
    });
    if make(Kind::Clip, x, y, w, h, s, true) {
        paint(Kind::Clip);
        if let Some(h) = hwnd_of(Kind::Clip) {
            force_foreground(h);
        }
    }
}

const CLIP_TEXT_H: f32 = 56.0;
const CLIP_PIC_H: f32 = 118.0;

#[allow(clippy::too_many_arguments)]
fn draw_clip(cv: &Canvas, t: &Theme, st: &mut State, bmps: &mut HashMap<String, ID2D1Bitmap>, full: R, s: f32, hover: Option<Act>, hits: &mut Vec<(R, Act)>) {
    let pad = 12.0 * s;
    // the search line
    let field = R::new(pad, pad, full.w - 2.0 * pad, (38.0 * s).round());
    cv.fill_round(field, 11.0 * s, t.field);
    cv.stroke_round(field, 11.0 * s, t.field_border, 1.0);
    cv.glyph(0xE721, R::new(field.x + 6.0 * s, field.y, 26.0 * s, field.h), 13.0 * s, t.text2);
    let tr = R::new(field.x + 36.0 * s, field.y, field.w - 44.0 * s, field.h);
    if st.clip_q.is_empty() {
        cv.text("Search the clipboard", tr, 13.0 * s, 400, Align::Left, t.text3);
    } else {
        cv.text(&st.clip_q, tr, 13.0 * s, 500, Align::Left, t.text);
        let cw = cv.measure(&st.clip_q, 13.0 * s, 500).min(tr.w);
        let caret = if crate::gfx::is_rtl_text(&st.clip_q) { tr.r() - 1.0 } else { tr.x + cw + 1.0 };
        cv.line(caret, field.y + 10.0 * s, caret, field.b() - 10.0 * s, t.accent, 1.5 * s);
    }
    let q = st.clip_q.clone();
    let sel = st.clip_sel;
    let foot = (40.0 * s).round();
    let list = R::new(pad, field.b() + 10.0 * s, full.w - 2.0 * pad, full.h - field.b() - 10.0 * s - foot - 4.0 * s);
    let rows: Vec<(u64, Option<Arc<rtbcore::icons::Image>>, String, bool, bool)> = hist(st)
        .shown(&q)
        .into_iter()
        .map(|c| (c.id, if let Body::Pic(_, th) = &c.body { Some(th.clone()) } else { None }, c.line(), c.pinned, c.text().is_some_and(crate::gfx::is_rtl_text)))
        .collect();
    let heights: Vec<f32> = rows.iter().map(|r| if r.1.is_some() { CLIP_PIC_H } else { CLIP_TEXT_H } * s).collect();
    let gap = 6.0 * s;
    let total: f32 = heights.iter().map(|h| h + gap).sum();
    // the chosen row stays in sight when moved by the keyboard
    let top_of = |i: usize| heights[..i].iter().map(|h| h + gap).sum::<f32>();
    if std::mem::take(&mut st.clip_follow) && !rows.is_empty() {
        let sel = sel.min(rows.len() - 1);
        let (a, b) = (top_of(sel), top_of(sel) + heights[sel]);
        if a < st.clip_scroll {
            st.clip_scroll = a;
        } else if b > st.clip_scroll + list.h {
            st.clip_scroll = b - list.h;
        }
    }
    st.clip_scroll = st.clip_scroll.clamp(0.0, (total - list.h).max(0.0));
    if rows.is_empty() {
        let msg = if q.is_empty() { "Nothing copied yet" } else { "Nothing matches" };
        cv.text(msg, R::new(list.x, list.y + list.h / 2.0 - 30.0 * s, list.w, 24.0 * s), 14.0 * s, 500, Align::Center, t.text2);
        cv.text("What you copy shows here. Pinned items stay.", R::new(list.x, list.y + list.h / 2.0 - 6.0 * s, list.w, 20.0 * s), 12.0 * s, 400, Align::Center, t.text3);
    }
    cv.clip(list);
    let mut y = list.y - st.clip_scroll;
    for (i, (id, pic, line, pinned, rtl)) in rows.iter().enumerate() {
        let r = R::new(list.x, y, list.w, heights[i]);
        y += heights[i] + gap;
        if r.b() < list.y || r.y > list.b() {
            continue;
        }
        let on = i == sel.min(rows.len().saturating_sub(1));
        let hot = hover == Some(Act::Row(i)) || matches!(hover, Some(Act::Pin(x) | Act::Del(x)) if x == *id);
        cv.fill_round(r, 12.0 * s, if on { t.accent.a(if t.dark { 0.2 } else { 0.14 }) } else { t.tile });
        if hot && !on {
            cv.fill_round(r, 12.0 * s, t.hover);
        }
        cv.stroke_round(r, 12.0 * s, if on { t.accent.a(0.55) } else { t.tile_border }, 1.0);
        hits.push((r, Act::Row(i)));
        let btn = 28.0 * s;
        let right = r.r() - 8.0 * s;
        let inner = R::new(r.x + 12.0 * s, r.y + 8.0 * s, right - btn * 2.0 - 8.0 * s - r.x - 12.0 * s, r.h - 16.0 * s);
        match pic {
            Some(th) => {
                if let Some(b) = pic_bmp(cv, bmps, &format!("clip{id}"), th) {
                    let f = fit(th.w, th.h, inner);
                    let round = cv.clip_round(f, 8.0 * s);
                    cv.bitmap(&b, f, 1.0);
                    if round {
                        cv.pop_layer();
                    }
                }
            }
            None => cv.text_wrap_at(line, inner, 12.5 * s, 400, t.text, 2, if *rtl { Align::Right } else { Align::Left }),
        }
        // pin (always shown when pinned), delete on hover
        let pr = R::new(right - btn * 2.0 - 4.0 * s, r.y + 6.0 * s, btn, btn);
        if *pinned || hot || on {
            icon_btn(cv, t, pr, if *pinned { 0xE841 } else { 0xE718 }, Act::Pin(*id), hover, s, if *pinned { t.accent } else { t.text2 }, hits);
        }
        if hot || on {
            icon_btn(cv, t, R::new(right - btn, r.y + 6.0 * s, btn, btn), 0xE74D, Act::Del(*id), hover, s, t.text2, hits);
        }
    }
    cv.unclip();
    // the foot: the keys, and Clear all
    let fy = full.h - foot - 4.0 * s;
    cv.line(pad, fy, full.w - pad, fy, t.line, 1.0);
    cv.text("Enter pastes · Delete removes · Esc closes", R::new(pad + 4.0 * s, fy, full.w * 0.62, foot), 11.5 * s, 400, Align::Left, t.text3);
    let cw = cv.measure("Clear all", 12.5 * s, 600) + 24.0 * s;
    let cr = R::new(full.w - pad - cw, fy + (foot - 28.0 * s) / 2.0, cw, 28.0 * s);
    if hover == Some(Act::Clear) {
        cv.fill_round(cr, 14.0 * s, t.hover);
    }
    cv.text("Clear all", cr, 12.5 * s, 600, Align::Center, t.accent);
    hits.push((cr, Act::Clear));
}

/// The ids of the list as it is shown now.
fn clip_ids(st: &mut State) -> Vec<u64> {
    let q = st.clip_q.clone();
    hist(st).shown(&q).into_iter().map(|c| c.id).collect()
}

/// Paste one item into the window that had the keys: on the clipboard, back to that window, then Ctrl+V once every
/// key of Win+V or Enter is up (an app sees Ctrl+V alone).
fn clip_paste(id: u64) {
    let (body, prev) = ST.with_borrow_mut(|st| (hist(st).get(id).map(|c| c.body.clone()), st.clip_prev));
    close(Kind::Clip);
    let Some(body) = body else { return };
    if !cliphist::write(main_hwnd(), &body) {
        return;
    }
    let h = HWND(prev as *mut _);
    unsafe {
        if !h.0.is_null() && IsWindow(Some(h)).as_bool() {
            let _ = SetForegroundWindow(h);
        }
    }
    ST.with_borrow_mut(|st| st.paste = Some((prev, Instant::now())));
    unsafe {
        SetTimer(Some(main_hwnd()), T_PASTE, 15, None);
    }
}

fn paste_tick() {
    let Some((_, t0)) = ST.with_borrow(|st| st.paste) else {
        unsafe {
            let _ = KillTimer(Some(main_hwnd()), T_PASTE);
        }
        return;
    };
    let held = [VK_LWIN, VK_RWIN, VK_CONTROL, VK_SHIFT, VK_MENU, VK_RETURN, VIRTUAL_KEY(0x56)].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0);
    if held && t0.elapsed() < Duration::from_millis(1500) {
        return;
    }
    unsafe {
        let _ = KillTimer(Some(main_hwnd()), T_PASTE);
    }
    ST.with_borrow_mut(|st| st.paste = None);
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: rtbcore::winkey::OWN_TAG } } };
    let v = VIRTUAL_KEY(0x56);
    let inputs = [key(VK_CONTROL, false), key(v, false), key(v, true), key(VK_CONTROL, true)];
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

fn clip_click(a: Act) {
    match a {
        Act::Row(i) => {
            let id = ST.with_borrow_mut(|st| clip_ids(st).get(i).copied());
            if let Some(id) = id {
                clip_paste(id);
            }
        }
        Act::Pin(id) => {
            ST.with_borrow_mut(|st| {
                hist(st).pin(id);
                cliphist::save_pinned(hist(st));
            });
            paint(Kind::Clip);
        }
        Act::Del(id) => {
            ST.with_borrow_mut(|st| {
                let was = hist(st).get(id).is_some_and(|c| c.pinned);
                hist(st).remove(id);
                if was {
                    cliphist::save_pinned(hist(st));
                }
            });
            paint(Kind::Clip);
        }
        Act::Clear => {
            ST.with_borrow_mut(|st| {
                hist(st).clear();
                st.clip_sel = 0;
            });
            paint(Kind::Clip);
        }
        _ => {}
    }
}

fn clip_keys(vk: VIRTUAL_KEY) -> bool {
    match vk {
        VK_ESCAPE => {
            close(Kind::Clip);
            let prev = ST.with_borrow(|st| st.clip_prev);
            unsafe {
                let _ = SetForegroundWindow(HWND(prev as *mut _));
            }
        }
        VK_DOWN | VK_UP => {
            ST.with_borrow_mut(|st| {
                let n = clip_ids(st).len();
                if n > 0 {
                    st.clip_sel = if vk == VK_DOWN { (st.clip_sel + 1).min(n - 1) } else { st.clip_sel.saturating_sub(1) };
                    st.clip_follow = true;
                }
            });
            paint(Kind::Clip);
        }
        VK_RETURN => {
            let id = ST.with_borrow_mut(|st| {
                let ids = clip_ids(st);
                ids.get(st.clip_sel.min(ids.len().saturating_sub(1))).copied()
            });
            if let Some(id) = id {
                clip_paste(id);
            }
        }
        VK_DELETE => {
            let id = ST.with_borrow_mut(|st| {
                let ids = clip_ids(st);
                ids.get(st.clip_sel.min(ids.len().saturating_sub(1))).copied()
            });
            if let Some(id) = id {
                clip_click(Act::Del(id));
            }
        }
        VK_BACK => {
            ST.with_borrow_mut(|st| {
                st.clip_q.pop();
                st.clip_sel = 0;
            });
            paint(Kind::Clip);
        }
        _ => return false,
    }
    true
}

fn clip_char(c: char) {
    if c.is_control() {
        return;
    }
    ST.with_borrow_mut(|st| {
        if st.clip_q.chars().count() < 80 {
            st.clip_q.push(c);
        }
        st.clip_sel = 0;
        st.clip_scroll = 0.0;
    });
    paint(Kind::Clip);
}

// ---------------------------------------------------------------------------------------------------------------
// the window switcher

/// The windows of the switcher, the last used first.
fn switch_list() -> Vec<(isize, String, String)> {
    with_app(|a| {
        let mut v: Vec<&rtbcore::winlist::WinInfo> = a.m.windows.iter().collect();
        v.sort_by_key(|w| std::cmp::Reverse(w.used));
        v.into_iter()
            .filter(|w| unsafe { IsWindow(Some(HWND(w.hwnd as *mut _))).as_bool() })
            .map(|w| {
                let key = if !w.aumid.is_empty() && w.exe.is_empty() { format!("app:{}", w.aumid) } else if !w.exe.is_empty() { format!("exe:{}", w.exe) } else { format!("hwnd:{}", w.hwnd) };
                (w.hwnd, if w.title.is_empty() { w.exe.rsplit('\\').next().unwrap_or("").to_string() } else { w.title.clone() }, key)
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The windows that fit the typed words (title or program).
fn filtered(sw: &Switch) -> Vec<(isize, String, String)> {
    let q = sw.q.to_lowercase();
    sw.all.iter().filter(|(_, t, k)| q.is_empty() || t.to_lowercase().contains(&q) || k.to_lowercase().rsplit('\\').next().is_some_and(|x| x.contains(&q))).cloned().collect()
}

fn switch_step(d: i32) {
    let fresh = ST.with_borrow_mut(|st| {
        if let Some(sw) = st.sw.as_mut() {
            let n = filtered(sw).len().max(1) as i32;
            sw.sel = ((sw.sel as i32 + d).rem_euclid(n)) as usize;
            return false;
        }
        true
    });
    if fresh {
        let all = switch_list();
        if all.is_empty() {
            rtbcore::winkey::end_switching();
            return;
        }
        // the first press goes to the window used before this one
        let sel = if all.len() > 1 { if d < 0 { all.len() - 1 } else { 1 } } else { 0 };
        ST.with_borrow_mut(|st| st.sw = Some(Switch { all, sel, q: String::new(), shown: false }));
        // a quick Alt+Tab never shows the window at all
        unsafe {
            SetTimer(Some(main_hwnd()), T_SWITCH, 110, None);
        }
    } else if is_open(Kind::Switch) {
        paint(Kind::Switch);
    }
}

fn switch_key(vk: u32, shift: bool) {
    let mut end: Option<bool> = None;
    ST.with_borrow_mut(|st| {
        let Some(sw) = st.sw.as_mut() else { return };
        let n = filtered(sw).len();
        match vk {
            0x25 | 0x26 => sw.sel = if n > 0 { (sw.sel + n - 1) % n } else { 0 },
            0x27 | 0x28 => sw.sel = if n > 0 { (sw.sel + 1) % n } else { 0 },
            0x0D => end = Some(true),
            // 1..9: straight to that window
            0x31..=0x39 => {
                let i = (vk - 0x31) as usize;
                if i < n {
                    sw.sel = i;
                    end = Some(true);
                }
            }
            0x2E => {
                if let Some(&(hw, ..)) = filtered(sw).get(sw.sel) {
                    unsafe {
                        let _ = PostMessageW(Some(HWND(hw as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    sw.all.retain(|w| w.0 != hw);
                    let n = filtered(sw).len();
                    sw.sel = sw.sel.min(n.saturating_sub(1));
                    if sw.all.is_empty() {
                        end = Some(false);
                    }
                }
            }
            0x08 => {
                sw.q.pop();
                sw.sel = 0;
            }
            _ => {
                if let Some(c) = key_char(vk, shift)
                    && !c.is_control()
                {
                    sw.q.push(c);
                    sw.sel = 0;
                }
            }
        }
        // typing shows the window at once
        if !sw.shown && end.is_none() && (vk != 0x09) {
            sw.shown = true;
            unsafe {
                let _ = KillTimer(Some(main_hwnd()), T_SWITCH);
            }
        }
    });
    if let Some(go) = end {
        return switch_end(go);
    }
    if is_open(Kind::Switch) {
        paint(Kind::Switch);
    } else if ST.with_borrow(|st| st.sw.as_ref().is_some_and(|s| s.shown)) {
        open_switch();
    }
}

/// The character a key gives on the keyboard layout of the window in front.
fn key_char(vk: u32, shift: bool) -> Option<char> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, MapVirtualKeyExW, ToUnicodeEx, MAPVK_VK_TO_VSC_EX};
    unsafe {
        let fg = GetForegroundWindow();
        let tid = GetWindowThreadProcessId(fg, None);
        let hkl = GetKeyboardLayout(tid);
        let mut ks = [0u8; 256];
        if shift {
            ks[0x10] = 0x80;
        }
        let sc = MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC_EX, Some(hkl));
        let mut buf = [0u16; 4];
        // flag 4: do not change the keyboard's dead-key state
        let n = ToUnicodeEx(vk, sc, &ks, &mut buf, 4, Some(hkl));
        (n == 1).then(|| char::from_u32(buf[0] as u32)).flatten()
    }
}

/// Where the switcher's cards stand: columns, the card size, the window size.
fn switch_layout(n: usize, mon: &monitors::Monitor) -> (usize, f32, f32, i32, i32) {
    let s = mon.scale();
    let mw = (mon.work.right - mon.work.left) as f32;
    let (cw, ch) = (232.0 * s, 176.0 * s);
    let gap = 12.0 * s;
    let pad = 18.0 * s;
    let head = 40.0 * s;
    let cols = n.clamp(1, (((mw * 0.9) - 2.0 * pad + gap) / (cw + gap)).floor().max(1.0) as usize).min(7);
    let rows = n.div_ceil(cols).clamp(1, 3);
    let w = (2.0 * pad + cols as f32 * cw + (cols - 1) as f32 * gap).round() as i32;
    let h = (2.0 * pad + head + rows as f32 * ch + (rows - 1) as f32 * gap).round() as i32;
    (cols, cw, ch, w, h)
}

fn open_switch() {
    let Some(mon) = front_monitor() else { return };
    let n = ST.with_borrow(|st| st.sw.as_ref().map(|s| filtered(s).len().max(1))).unwrap_or(1);
    let (_, _, _, w, h) = switch_layout(n, &mon);
    let x = (mon.work.left + mon.work.right) / 2 - w / 2;
    let y = (mon.work.top + mon.work.bottom) / 2 - h / 2;
    if make(Kind::Switch, x, y, w, h, mon.scale(), false) {
        paint(Kind::Switch);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_switch(cv: &Canvas, t: &Theme, st: &mut State, bmps: &mut HashMap<String, ID2D1Bitmap>, full: R, s: f32, hover: Option<Act>, hits: &mut Vec<(R, Act)>) -> Vec<(R, isize)> {
    let Some(sw) = st.sw.as_ref() else { return vec![] };
    let list = filtered(sw);
    let mon = front_monitor();
    let (cols, cw, ch, _, _) = mon.as_ref().map(|m| switch_layout(list.len().max(1), m)).unwrap_or((1, 232.0 * s, 176.0 * s, 0, 0));
    let (pad, gap, head) = (18.0 * s, 12.0 * s, 40.0 * s);
    let line = if sw.q.is_empty() { "Type to find a window · 1–9 jumps · Delete closes".to_string() } else { format!("Windows with “{}”", sw.q) };
    cv.text(&line, R::new(pad, pad - 4.0 * s, full.w - 2.0 * pad, head - 8.0 * s), 12.5 * s, if sw.q.is_empty() { 400 } else { 600 }, Align::Center, if sw.q.is_empty() { t.text2 } else { t.text });
    let mut frames = vec![];
    if list.is_empty() {
        cv.text("No window matches", R::new(pad, full.h / 2.0, full.w - 2.0 * pad, 24.0 * s), 14.0 * s, 500, Align::Center, t.text2);
    }
    let max_rows = 3;
    // the rows scroll so the chosen card is in sight
    let first_row = (sw.sel / cols).saturating_sub(max_rows - 1);
    for (i, (hw, title, key)) in list.iter().enumerate() {
        let (row, col) = (i / cols, i % cols);
        if row < first_row || row >= first_row + max_rows {
            continue;
        }
        let r = R::new(pad + col as f32 * (cw + gap), pad + head + (row - first_row) as f32 * (ch + gap), cw, ch);
        let on = i == sw.sel;
        cv.fill_round(r, 14.0 * s, if on { t.accent.a(if t.dark { 0.24 } else { 0.16 }) } else { t.tile });
        if hover == Some(Act::Card(i)) && !on {
            cv.fill_round(r, 14.0 * s, t.hover);
        }
        cv.stroke_round(r, 14.0 * s, if on { t.accent } else { t.tile_border }, if on { 2.0 * s } else { 1.0 });
        hits.push((r, Act::Card(i)));
        // its icon, its number and its title, then the live picture
        let top = R::new(r.x + 10.0 * s, r.y + 8.0 * s, r.w - 20.0 * s, 24.0 * s);
        let mut tx = top.x;
        if i < 9 {
            let nr = R::new(tx, top.y + 3.0 * s, 18.0 * s, 18.0 * s);
            cv.fill_round(nr, 5.0 * s, if on { t.accent } else { t.track });
            cv.text(&(i + 1).to_string(), nr, 11.0 * s, 600, Align::Center, if on { t.on_accent } else { t.text2 });
            tx = nr.r() + 6.0 * s;
        }
        if let Some(b) = icon_bmp(cv, bmps, key, (20.0 * s).round() as u32, t.dark) {
            cv.bitmap(&b, R::new(tx, top.y + 2.0 * s, 20.0 * s, 20.0 * s), 1.0);
            tx += 26.0 * s;
        }
        let close = R::new(top.r() - 22.0 * s, top.y + 1.0 * s, 22.0 * s, 22.0 * s);
        cv.text(title, R::new(tx, top.y, close.x - tx - 4.0 * s, top.h), 12.0 * s, if on { 600 } else { 500 }, Align::Left, t.text);
        if hover == Some(Act::Card(i)) || hover == Some(Act::CardClose(i)) || on {
            icon_btn(cv, t, close, 0xE711, Act::CardClose(i), hover, s, t.text2, hits);
        }
        let area = R::new(r.x + 10.0 * s, top.b() + 6.0 * s, r.w - 20.0 * s, r.b() - top.b() - 16.0 * s);
        let src = HWND(*hw as *mut _);
        let minimized = unsafe { IsIconic(src).as_bool() };
        if minimized {
            // a minimized window has no live picture: its icon, large
            if let Some(b) = icon_bmp(cv, bmps, &format!("{key}#48"), (48.0 * s).round() as u32, t.dark).or_else(|| icon_bmp(cv, bmps, key, (48.0 * s).round() as u32, t.dark)) {
                let side = 48.0 * s;
                cv.bitmap(&b, R::new(area.cx() - side / 2.0, area.cy() - side / 2.0, side, side), 0.85);
            }
        } else {
            frames.push((area, *hw));
        }
    }
    frames
}

fn switch_end(go: bool) {
    unsafe {
        let _ = KillTimer(Some(main_hwnd()), T_SWITCH);
    }
    let target = ST.with_borrow_mut(|st| st.sw.take().and_then(|sw| filtered(&sw).get(sw.sel).map(|w| w.0)));
    close(Kind::Switch);
    if let (true, Some(hw)) = (go, target) {
        let h = HWND(hw as *mut _);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            SwitchToThisWindow(h, true);
        }
    }
}

fn switch_click(a: Act) {
    match a {
        Act::Card(i) => {
            ST.with_borrow_mut(|st| {
                if let Some(sw) = st.sw.as_mut() {
                    sw.sel = i;
                }
            });
            switch_end(true);
        }
        Act::CardClose(i) => {
            ST.with_borrow_mut(|st| {
                if let Some(sw) = st.sw.as_mut() {
                    sw.sel = i;
                }
            });
            switch_key(0x2E, false);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------------------------
// a screenshot that waits on the bar, and its pen

/// Where a screenshot is kept for dragging out: a file of its own in the bar's temporary folder.
fn shot_file() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("Rust Taskbar shots");
    let _ = std::fs::create_dir_all(&dir);
    // older ones go (a day is enough to drag one somewhere)
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d > Duration::from_secs(86_400))) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    dir.join(format!("Screenshot {:04}-{:02}-{:02} {:02}{:02}{:02}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond))
}

fn show_shot(img: Arc<rtbcore::icons::Image>) {
    let file = shot_file();
    let _ = rtbcore::icons::save_png(&img, &file.display().to_string());
    let Some(mon) = front_monitor().or_else(|| monitors::list().into_iter().next()) else { return };
    let s = mon.scale();
    let w = (280.0 * s).round();
    let pic_h = (w - 16.0 * s) * img.h as f32 / img.w.max(1) as f32;
    let h = (pic_h.min(220.0 * s) + 16.0 * s + 40.0 * s).round();
    let a = status_anchor(&mon);
    let x = (a.2 - w as i32).max(mon.work.left + 8);
    let y = a.1.min(mon.work.bottom) - h as i32 - (10.0 * s) as i32;
    ST.with_borrow_mut(|st| st.shot = Some(Shot { img, file, until: Instant::now() + Duration::from_secs(6), saved: false, dragging: false }));
    if make(Kind::Shot, x, y, w as i32, h as i32, s, false) {
        paint(Kind::Shot);
        unsafe {
            SetTimer(Some(main_hwnd()), T_SHOT, 250, None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_shot(cv: &Canvas, t: &Theme, st: &mut State, bmps: &mut HashMap<String, ID2D1Bitmap>, full: R, s: f32, hover: Option<Act>, hits: &mut Vec<(R, Act)>) {
    let Some(sh) = st.shot.as_ref() else { return };
    let pad = 8.0 * s;
    let pic = R::new(pad, pad, full.w - 2.0 * pad, full.h - 2.0 * pad - 40.0 * s);
    let made = bmps.get("shot").cloned().or_else(|| pic_bmp(cv, bmps, "shot", &cliphist::shrink(&sh.img, (full.w * 1.5) as u32)));
    if let Some(b) = made {
        let f = fit(sh.img.w, sh.img.h, pic);
        let round = cv.clip_round(f, 10.0 * s);
        cv.bitmap(&b, f, 1.0);
        if round {
            cv.pop_layer();
        }
        hits.push((f, Act::ShotPic));
    }
    let row = R::new(pad, full.h - pad - 34.0 * s, full.w - 2.0 * pad, 34.0 * s);
    let words = if sh.saved { "Saved to Screenshots" } else if hover == Some(Act::ShotPic) { "Drag it out, or click to draw" } else { "Screenshot copied" };
    cv.text(words, R::new(row.x + 4.0 * s, row.y, row.w - 3.0 * 32.0 * s, row.h), 12.0 * s, 500, Align::Left, t.text2);
    let b = 30.0 * s;
    let mut x = row.r() - b;
    for (gl, act) in [(0xE711, Act::ShotClose), (0xE74E, Act::ShotSave), (0xE70F, Act::ShotEdit)] {
        icon_btn(cv, t, R::new(x, row.y + 2.0 * s, b, b), gl, act, hover, s, t.text, hits);
        x -= b + 2.0 * s;
    }
}

fn shot_tick() {
    let mut repaint_draw = false;
    let draw_waiting = ST.with_borrow_mut(|st| match st.draw.as_mut() {
        Some(d) => match d.said {
            Some((_, at)) if at.elapsed() >= Duration::from_secs(2) => {
                d.said = None;
                repaint_draw = true;
                false
            }
            Some(_) => is_open(Kind::Draw),
            None => false,
        },
        None => false,
    });
    if repaint_draw && is_open(Kind::Draw) {
        paint(Kind::Draw);
    }
    let hovered = ST.with_borrow(|st| st.wins.iter().any(|w| w.kind == Kind::Shot && w.hover.is_some()));
    let shot_done = ST.with_borrow_mut(|st| match st.shot.as_mut() {
        None => true,
        Some(sh) => {
            if hovered || sh.dragging {
                sh.until = sh.until.max(Instant::now() + Duration::from_secs(2));
            }
            Instant::now() >= sh.until
        }
    });
    if shot_done || !is_open(Kind::Shot) {
        close(Kind::Shot);
        ST.with_borrow_mut(|st| {
            st.shot_down = None;
            if st.draw.is_none() {
                st.shot = None;
            }
        });
        if !draw_waiting {
            unsafe {
                let _ = KillTimer(Some(main_hwnd()), T_SHOT);
            }
        }
    }
}

/// The screenshot is carried out as its file (into a chat, a folder, a mail).
fn shot_drag() {
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::UI::Shell::*;
    let Some(f) = ST.with_borrow(|st| st.shot.as_ref().map(|s| s.file.clone())) else { return };
    let w = util::wide(&f.display().to_string());
    unsafe {
        let pidl = ILCreateFromPathW(PCWSTR(w.as_ptr()));
        if pidl.is_null() {
            return;
        }
        let list = [pidl as *const _];
        if let Ok(obj) = SHCreateDataObject::<_, IDataObject>(None, Some(&list), None::<&IDataObject>) {
            let hw = hwnd_of(Kind::Shot);
            ST.with_borrow_mut(|st| st.shot.iter_mut().for_each(|s| s.dragging = true));
            // (a loop of its own until the drop; the timers still run, the window stays)
            let _ = SHDoDragDrop(hw, &obj, None::<&windows::Win32::System::Ole::IDropSource>, windows::Win32::System::Ole::DROPEFFECT_COPY);
            ST.with_borrow_mut(|st| st.shot.iter_mut().for_each(|s| s.dragging = false));
        }
        ILFree(Some(pidl as *const _));
    }
    ST.with_borrow_mut(|st| {
        if let Some(sh) = st.shot.as_mut() {
            sh.until = Instant::now() + Duration::from_secs(2);
        }
    });
}

/// Windows' Screenshots folder (Pictures\Screenshots).
fn screenshots_dir() -> std::path::PathBuf {
    use windows::Win32::UI::Shell::*;
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_CREATE, None) {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
            if !s.is_empty() {
                return std::path::PathBuf::from(s);
            }
        }
    }
    std::env::temp_dir()
}

fn shot_click(a: Act) {
    match a {
        Act::ShotClose => {
            close(Kind::Shot);
            ST.with_borrow_mut(|st| st.shot = None);
        }
        Act::ShotSave => {
            ST.with_borrow_mut(|st| {
                if let Some(sh) = st.shot.as_mut() {
                    let to = screenshots_dir().join(sh.file.file_name().unwrap_or_default());
                    sh.saved = std::fs::copy(&sh.file, &to).is_ok();
                    sh.until = Instant::now() + Duration::from_secs(3);
                }
            });
            paint(Kind::Shot);
        }
        Act::ShotEdit | Act::ShotPic => {
            let img = ST.with_borrow(|st| st.shot.as_ref().map(|s| s.img.clone()));
            close(Kind::Shot);
            if let Some(img) = img {
                open_pen(img);
            }
        }
        _ => {}
    }
}

fn open_pen(img: Arc<rtbcore::icons::Image>) {
    let Some(mon) = front_monitor() else { return };
    let s = mon.scale();
    let (mw, mh) = ((mon.work.right - mon.work.left) as f32, (mon.work.bottom - mon.work.top) as f32);
    let bar = 56.0 * s;
    let pad = 14.0 * s;
    let room = R::new(0.0, 0.0, mw * 0.82 - 2.0 * pad, mh * 0.82 - bar - 2.0 * pad);
    let f = fit(img.w, img.h, room);
    let w = (f.w + 2.0 * pad).max(560.0 * s).round();
    let h = (f.h + bar + 2.0 * pad).round();
    let x = mon.work.left + ((mw - w) / 2.0) as i32;
    let y = mon.work.top + ((mh - h) / 2.0) as i32;
    ST.with_borrow_mut(|st| st.draw = Some(Draw { img, strokes: vec![], ink: 0, width: 1, paper: R::default(), k: 1.0, drawing: false, said: None }));
    if make(Kind::Draw, x, y, w as i32, h as i32, s, true) {
        paint(Kind::Draw);
        if let Some(h) = hwnd_of(Kind::Draw) {
            force_foreground(h);
        }
    }
}

/// A stroke: lines between its points, round at every point.
fn stroke(cv: &Canvas, pts: &[(f32, f32)], c: C, w: f32) {
    if pts.len() == 1 {
        cv.circle(pts[0].0, pts[0].1, w / 2.0, c, true, 0.0);
        return;
    }
    cv.polyline(pts, c, w);
    for p in pts {
        cv.circle(p.0, p.1, w / 2.0, c, true, 0.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pen(cv: &Canvas, t: &Theme, st: &mut State, bmps: &mut HashMap<String, ID2D1Bitmap>, full: R, s: f32, hover: Option<Act>, hits: &mut Vec<(R, Act)>) {
    let Some(d) = st.draw.as_mut() else { return };
    let pad = 14.0 * s;
    let bar = 56.0 * s;
    // the tools: colours, widths, then undo, copy, save, close
    let mut x = pad;
    let cy = pad + 18.0 * s;
    for (i, c) in INKS.iter().enumerate() {
        let r = R::new(x, cy - 15.0 * s, 30.0 * s, 30.0 * s);
        if hover == Some(Act::Ink(i)) {
            cv.fill_round(r, 15.0 * s, t.hover);
        }
        cv.circle(r.cx(), r.cy(), 9.0 * s, rgb(*c), true, 0.0);
        cv.circle(r.cx(), r.cy(), 9.0 * s, t.line, false, 1.0);
        if d.ink == i {
            cv.circle(r.cx(), r.cy(), 13.0 * s, t.accent, false, 2.0 * s);
        }
        hits.push((r, Act::Ink(i)));
        x += 34.0 * s;
    }
    x += 10.0 * s;
    for (i, w) in WIDTHS.iter().enumerate() {
        let r = R::new(x, cy - 15.0 * s, 30.0 * s, 30.0 * s);
        if hover == Some(Act::Width(i)) || d.width == i {
            cv.fill_round(r, 15.0 * s, if d.width == i { t.accent.a(0.2) } else { t.hover });
        }
        cv.circle(r.cx(), r.cy(), (w * 0.5 * s).max(1.5 * s), t.text, true, 0.0);
        hits.push((r, Act::Width(i)));
        x += 34.0 * s;
    }
    let b = 34.0 * s;
    let mut rx = full.w - pad - b;
    for (gl, act) in [(0xE711, Act::Close), (0xE74E, Act::Save), (0xE8C8, Act::Copy), (0xE7A7, Act::Undo)] {
        icon_btn(cv, t, R::new(rx, cy - b / 2.0, b, b), gl, act, hover, s, t.text, hits);
        rx -= b + 4.0 * s;
    }
    if let Some((words, at)) = d.said
        && at.elapsed() < Duration::from_secs(2)
    {
        cv.text(words, R::new(x + 10.0 * s, cy - 12.0 * s, rx - x - 10.0 * s, 24.0 * s), 12.5 * s, 600, Align::Center, t.accent);
    }
    // the picture, and what was drawn on it
    let room = R::new(pad, bar, full.w - 2.0 * pad, full.h - bar - pad);
    let f = fit(d.img.w, d.img.h, room);
    d.paper = f;
    d.k = f.w / d.img.w.max(1) as f32;
    if let Some(bmp) = pic_bmp(cv, bmps, "pen", &d.img) {
        let round = cv.clip_round(f, 8.0 * s);
        cv.bitmap(&bmp, f, 1.0);
        cv.clip(f);
        for (ink, w, pts) in &d.strokes {
            let p: Vec<(f32, f32)> = pts.iter().map(|(x, y)| (f.x + x * d.k, f.y + y * d.k)).collect();
            stroke(cv, &p, rgb(INKS[*ink]), WIDTHS[*w] * s);
        }
        cv.unclip();
        if round {
            cv.pop_layer();
        }
    }
    hits.push((f, Act::Paper));
}

/// The picture with its strokes at its own size, as pixels.
fn pen_result(d: &Draw, dev: &'static Dev) -> Option<rtbcore::icons::Image> {
    let cv = Canvas::new(dev).ok()?;
    let off = Offscreen::new(&cv, d.img.w, d.img.h).ok()?;
    let bmp = cv.make_bitmap(d.img.w, d.img.h, &d.img.px)?;
    unsafe {
        cv.dc.BeginDraw();
        cv.clear(C(0.0, 0.0, 0.0, 0.0));
    }
    let r = R::new(0.0, 0.0, d.img.w as f32, d.img.h as f32);
    cv.bitmap(&bmp, r, 1.0);
    // the strokes were as wide on the screen as they look: as wide in the picture
    let k = 1.0 / d.k.max(0.01);
    let s = monitors::list().into_iter().find(|m| m.primary).map(|m| m.scale()).unwrap_or(1.0);
    for (ink, w, pts) in &d.strokes {
        stroke(&cv, pts, rgb(INKS[*ink]), WIDTHS[*w] * s * k);
    }
    unsafe {
        cv.dc.EndDraw(None, None).ok()?;
    }
    let px = off.read(&cv).ok()?;
    Some(rtbcore::icons::Image { w: d.img.w, h: d.img.h, px })
}

fn pen_click(a: Act) {
    match a {
        Act::Ink(i) => ST.with_borrow_mut(|st| st.draw.iter_mut().for_each(|d| d.ink = i)),
        Act::Width(i) => ST.with_borrow_mut(|st| st.draw.iter_mut().for_each(|d| d.width = i)),
        Act::Undo => ST.with_borrow_mut(|st| {
            st.draw.iter_mut().for_each(|d| {
                d.strokes.pop();
            })
        }),
        Act::Copy | Act::Save => {
            let Some(dev) = with_app(|a| a.dev) else { return };
            let img = ST.with_borrow(|st| st.draw.as_ref().and_then(|d| pen_result(d, dev)));
            let Some(img) = img else { return };
            let said = if a == Act::Copy {
                let ok = cliphist::write(main_hwnd(), &Body::Pic(Arc::new(img.clone()), Arc::new(cliphist::shrink(&img, cliphist::THUMB))));
                if ok { "Copied" } else { "Could not copy" }
            } else {
                let to = screenshots_dir().join(shot_file().file_name().unwrap_or_default());
                if rtbcore::icons::save_png(&img, &to.display().to_string()).is_ok() { "Saved to Screenshots" } else { "Could not save" }
            };
            ST.with_borrow_mut(|st| st.draw.iter_mut().for_each(|d| d.said = Some((said, Instant::now()))));
            unsafe {
                // the words go away by themselves
                SetTimer(Some(main_hwnd()), T_SHOT, 250, None);
            }
        }
        Act::Close => {
            close(Kind::Draw);
            ST.with_borrow_mut(|st| {
                st.draw = None;
                st.shot = None;
            });
            return;
        }
        _ => return,
    }
    paint(Kind::Draw);
}

fn pen_at(x: f32, y: f32) -> Option<(f32, f32)> {
    ST.with_borrow(|st| st.draw.as_ref().filter(|d| d.paper.has(x, y)).map(|d| ((x - d.paper.x) / d.k, (y - d.paper.y) / d.k)))
}

// ---------------------------------------------------------------------------------------------------------------
// a login code from a notification

/// The worker: every 3 s, the notifications that came since the last look; a code in one goes to the bar.
fn codes_worker() {
    let _com = util::Com::init();
    let mut since = rtbcore::notifs::ticks_now();
    loop {
        std::thread::sleep(Duration::from_secs(3));
        if !CODES_ON.load(Ordering::SeqCst) {
            since = rtbcore::notifs::ticks_now();
            continue;
        }
        let Some(list) = rtbcore::notifs::since(since) else { continue };
        let mut found = vec![];
        for n in &list {
            since = since.max(n.time);
            if let Some(code) = rtbcore::otp::find_code(&n.lines.join("\n")) {
                found.push((code, n.app.clone()));
            }
        }
        if !found.is_empty() {
            if let Ok(mut g) = CODES.lock() {
                g.extend(found);
            }
            unsafe {
                let _ = PostMessageW(Some(main_hwnd()), WM_POPS, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn show_code(code: String, app: String) {
    let Some(mon) = monitors::list().into_iter().find(|m| m.primary) else { return };
    let s = mon.scale();
    let (w, h) = ((300.0 * s).round() as i32, (68.0 * s).round() as i32);
    let a = status_anchor(&mon);
    let x = (a.2 - w).max(mon.work.left + 8);
    let y = a.1.min(mon.work.bottom) - h - (10.0 * s) as i32;
    ST.with_borrow_mut(|st| st.code = Some(Code { code, app, until: Instant::now() + Duration::from_secs(60), copied: None }));
    if make(Kind::Code, x, y, w, h, s, false) {
        paint(Kind::Code);
        unsafe {
            SetTimer(Some(main_hwnd()), T_CODE, 500, None);
        }
    }
}

fn draw_code(cv: &Canvas, t: &Theme, st: &mut State, full: R, s: f32, hover: Option<Act>, hits: &mut Vec<(R, Act)>) {
    let Some(c) = st.code.as_ref() else { return };
    if hover == Some(Act::CodeCopy) {
        cv.fill_round(full.inset(3.0 * s, 3.0 * s), 15.0 * s, t.hover);
    }
    let chip = R::new(12.0 * s, (full.h - 40.0 * s) / 2.0, 40.0 * s, 40.0 * s);
    cv.fill_round(chip, 12.0 * s, t.accent.a(if t.dark { 0.24 } else { 0.16 }));
    cv.glyph(if c.copied.is_some() { 0xE73E } else { 0xE8D7 }, chip, 16.0 * s, t.accent);
    let tx = chip.r() + 12.0 * s;
    // the code, spaced for reading
    let shown: String = c.code.chars().collect::<Vec<_>>().chunks(3).map(|g| g.iter().collect::<String>()).collect::<Vec<_>>().join(" ");
    cv.text(&shown, R::new(tx, full.y + 10.0 * s, full.w - tx - 44.0 * s, 26.0 * s), 19.0 * s, 600, Align::Left, t.text);
    let line = if c.copied.is_some() { "Copied, paste it where it is asked".to_string() } else if c.app.is_empty() { "Login code · click to copy".into() } else { format!("{} · click to copy", c.app) };
    cv.text(&line, R::new(tx, full.y + 36.0 * s, full.w - tx - 44.0 * s, 20.0 * s), 11.5 * s, 400, Align::Left, t.text2);
    cv.glyph(0xE8C8, R::new(full.r() - 40.0 * s, full.y, 30.0 * s, full.h), 14.0 * s, t.text2);
    hits.push((full, Act::CodeCopy));
}

fn code_tick() {
    let done = ST.with_borrow(|st| st.code.as_ref().is_none_or(|c| Instant::now() >= c.until || c.copied.is_some_and(|t| t.elapsed() > Duration::from_millis(1600))));
    if done {
        unsafe {
            let _ = KillTimer(Some(main_hwnd()), T_CODE);
        }
        close(Kind::Code);
        ST.with_borrow_mut(|st| st.code = None);
    }
}

fn code_click() {
    let code = ST.with_borrow(|st| st.code.as_ref().map(|c| c.code.clone()));
    if let Some(code) = code {
        cliphist::write(main_hwnd(), &Body::Text(code));
        ST.with_borrow_mut(|st| st.code.iter_mut().for_each(|c| c.copied = Some(Instant::now())));
        paint(Kind::Code);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// a window carried by its preview (Smooth: drag a preview, the window goes there, also to another screen)

/// The button went down on a window's preview.
pub(super) fn carry_arm(hw: isize) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    ST.with_borrow_mut(|st| st.carry = Some(Carry { hw, start: (pt.x, pt.y), moving: false, was_max: false, grab: (0, 0), mon0: 0 }));
}

/// The button came up before the preview moved: a plain click.
pub(super) fn carry_disarm() {
    ST.with_borrow_mut(|st| {
        if st.carry.as_ref().is_some_and(|c| !c.moving) {
            st.carry = None;
        }
    });
}

/// The pointer moved with the button down on a preview. True: the window is carried now (the preview closes, the
/// window follows the pointer until the button comes up).
pub(super) fn carry_check() -> bool {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let start = ST.with_borrow_mut(|st| {
        let c = st.carry.as_mut()?;
        if c.moving {
            return None;
        }
        let far = (pt.x - c.start.0).abs().max((pt.y - c.start.1).abs()) > 10;
        far.then(|| {
            c.moving = true;
            c.hw
        })
    });
    let Some(hw) = start else { return false };
    let h = HWND(hw as *mut _);
    unsafe {
        let was_max = IsZoomed(h).as_bool();
        let mon0 = windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST).0 as isize;
        if was_max || IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let (w, hh) = (r.right - r.left, r.bottom - r.top);
        // the pointer holds the window by the middle of its title
        let grab = (w / 2, (hh / 2).min(18));
        let _ = SetWindowPos(h, Some(HWND_TOP), pt.x - grab.0, pt.y - grab.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = SetForegroundWindow(h);
        ST.with_borrow_mut(|st| {
            if let Some(c) = st.carry.as_mut() {
                c.was_max = was_max;
                c.grab = grab;
                c.mon0 = mon0;
            }
        });
        SetTimer(Some(main_hwnd()), T_WINDRAG, 15, None);
    }
    true
}

fn carry_tick() {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    let down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
    let Some((hw, grab, was_max, mon0)) = ST.with_borrow(|st| st.carry.as_ref().filter(|c| c.moving).map(|c| (c.hw, c.grab, c.was_max, c.mon0))) else {
        unsafe {
            let _ = KillTimer(Some(main_hwnd()), T_WINDRAG);
        }
        return;
    };
    let h = HWND(hw as *mut _);
    unsafe {
        if down {
            let _ = SetWindowPos(h, None, pt.x - grab.0, pt.y - grab.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            return;
        }
        let _ = KillTimer(Some(main_hwnd()), T_WINDRAG);
        // let go at a screen's top edge, or a maximized window on another screen: maximized there
        let hm = windows::Win32::Graphics::Gdi::MonitorFromPoint(pt, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST);
        let top = monitors::info(hm).map(|m| m.rect.top).unwrap_or(i32::MIN);
        if pt.y <= top + 2 || (was_max && hm.0 as isize != mon0) {
            let _ = ShowWindow(h, SW_MAXIMIZE);
        }
    }
    ST.with_borrow_mut(|st| st.carry = None);
}

// ---------------------------------------------------------------------------------------------------------------
// the windows' own messages

fn kind_of(h: HWND) -> Option<Kind> {
    ST.try_with(|st| st.try_borrow().ok().and_then(|st| st.wins.iter().find(|w| w.surf.hwnd == h).map(|w| w.kind))).ok().flatten()
}

fn hit_at(h: HWND, lp: LPARAM) -> Option<Act> {
    let (x, y) = lparam_xy(lp);
    ST.with_borrow(|st| st.wins.iter().find(|w| w.surf.hwnd == h).and_then(|w| w.hits.iter().rev().find(|(r, _)| r.has(x, y)).map(|(_, a)| *a)))
}

fn set_hover(kind: Kind, a: Option<Act>) -> bool {
    ST.with_borrow_mut(|st| {
        let Some(w) = st.wins.iter_mut().find(|w| w.kind == kind) else { return false };
        let changed = w.hover != a;
        w.hover = a;
        changed
    })
}

fn set_pressed(kind: Kind, a: Option<Act>) {
    ST.with_borrow_mut(|st| {
        if let Some(w) = st.wins.iter_mut().find(|w| w.kind == kind) {
            w.pressed = a;
        }
    });
}

fn click(kind: Kind, a: Act) {
    match kind {
        Kind::Clip => clip_click(a),
        Kind::Switch => switch_click(a),
        Kind::Shot => shot_click(a),
        Kind::Code => code_click(),
        Kind::Draw => pen_click(a),
    }
}

unsafe extern "system" fn pop_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(kind) = kind_of(h) else { return unsafe { DefWindowProcW(h, m, wp, lp) } };
    match m {
        WM_MOUSEACTIVATE if !matches!(kind, Kind::Clip | Kind::Draw) => return LRESULT(MA_NOACTIVATE as isize),
        WM_ACTIVATE if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE && kind == Kind::Clip => {
            // the list closes when another window takes the keys
            let born = ST.with_borrow(|st| st.wins.iter().find(|w| w.kind == kind).map(|w| w.born.elapsed()));
            if born.is_some_and(|b| b > Duration::from_millis(150)) {
                unsafe {
                    let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            close(kind);
            if kind == Kind::Draw {
                ST.with_borrow_mut(|st| {
                    st.draw = None;
                    st.shot = None;
                });
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            let (x, y) = lparam_xy(lp);
            // the pen draws; a screenshot pressed and moved goes out as its file
            if kind == Kind::Draw && ST.with_borrow(|st| st.draw.as_ref().is_some_and(|d| d.drawing)) {
                if let Some(p) = pen_at(x, y) {
                    ST.with_borrow_mut(|st| {
                        if let Some(s) = st.draw.as_mut().and_then(|d| d.strokes.last_mut()) {
                            s.2.push(p);
                        }
                    });
                    paint(kind);
                }
                return LRESULT(0);
            }
            if kind == Kind::Shot && ST.with_borrow(|st| st.wins.iter().any(|w| w.kind == kind && w.pressed == Some(Act::ShotPic))) && wp.0 & 1 == 1 {
                let far = ST.with_borrow(|st| st.shot_down.is_some_and(|(dx, dy)| (x - dx).hypot(y - dy) >= 6.0));
                if far {
                    set_pressed(kind, None);
                    ST.with_borrow_mut(|st| st.shot_down = None);
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    shot_drag();
                }
                return LRESULT(0);
            }
            let a = hit_at(h, lp);
            if set_hover(kind, a) {
                paint(kind);
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            if set_hover(kind, None) {
                paint(kind);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let a = hit_at(h, lp);
            if kind == Kind::Draw && a == Some(Act::Paper) {
                let (x, y) = lparam_xy(lp);
                if let Some(p) = pen_at(x, y) {
                    ST.with_borrow_mut(|st| {
                        if let Some(d) = st.draw.as_mut() {
                            d.drawing = true;
                            d.strokes.push((d.ink, d.width, vec![p]));
                        }
                    });
                    unsafe {
                        SetCapture(h);
                    }
                    paint(kind);
                }
                return LRESULT(0);
            }
            set_pressed(kind, a);
            if kind == Kind::Shot {
                let (x, y) = lparam_xy(lp);
                ST.with_borrow_mut(|st| st.shot_down = (a == Some(Act::ShotPic)).then_some((x, y)));
            }
            unsafe {
                SetCapture(h);
            }
            paint(kind);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            if kind == Kind::Shot {
                ST.with_borrow_mut(|st| st.shot_down = None);
            }
            if kind == Kind::Draw && ST.with_borrow_mut(|st| st.draw.as_mut().map(|d| std::mem::take(&mut d.drawing)).unwrap_or(false)) {
                return LRESULT(0);
            }
            let pressed = ST.with_borrow(|st| st.wins.iter().find(|w| w.kind == kind).and_then(|w| w.pressed));
            set_pressed(kind, None);
            let a = hit_at(h, lp);
            match (pressed, a) {
                (Some(p), Some(a)) if p == a => click(kind, a),
                _ => paint(kind),
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL if kind == Kind::Clip => {
            let d = (wp.0 >> 16) as i16 as f32 / 120.0;
            let s = ST.with_borrow(|st| st.wins.iter().find(|w| w.kind == kind).map(|w| w.s)).unwrap_or(1.0);
            ST.with_borrow_mut(|st| st.clip_scroll = (st.clip_scroll - d * 60.0 * s).max(0.0));
            paint(kind);
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = VIRTUAL_KEY(wp.0 as u16);
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            match kind {
                Kind::Clip if clip_keys(vk) => return LRESULT(0),
                Kind::Draw => {
                    let act = match vk {
                        VK_ESCAPE => Some(Act::Close),
                        _ if ctrl && vk.0 == 0x5A => Some(Act::Undo),
                        _ if ctrl && vk.0 == 0x43 => Some(Act::Copy),
                        _ if ctrl && vk.0 == 0x53 => Some(Act::Save),
                        _ => None,
                    };
                    if let Some(a) = act {
                        pen_click(a);
                        return LRESULT(0);
                    }
                }
                _ => {}
            }
        }
        WM_CHAR if kind == Kind::Clip => {
            if let Some(c) = char::from_u32(wp.0 as u32) {
                clip_char(c);
            }
            return LRESULT(0);
        }
        WM_SETCURSOR if kind == Kind::Draw => {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(h, &mut pt);
            }
            if pen_at(pt.x as f32, pt.y as f32).is_some() {
                unsafe {
                    SetCursor(LoadCursorW(None, IDC_CROSS).ok());
                }
                return LRESULT(1);
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_fit_whole() {
        let f = fit(1920, 1080, R::new(0.0, 0.0, 400.0, 400.0));
        assert_eq!((f.w, f.h), (400.0, 225.0));
        assert_eq!(f.y, 88.0);
        let f = fit(100, 400, R::new(10.0, 10.0, 200.0, 200.0));
        assert_eq!((f.w, f.h, f.x), (50.0, 200.0, 85.0));
    }
}
