//! Layout and drawing of the bar islands, the menus and the quick panel. Coordinates are physical pixels
//! local to one monitor; `s` is the monitor scale (1.0 at 96 DPI).
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1Image};

pub const ISL_H: f32 = 54.0;
/// the full-width bar's height (Windows' own is 48; Sajjad 2026-11-29: 70 was much too tall)
pub const FULL_H: f32 = 48.0;
pub const EDGE: f32 = 8.0;
pub const RAD: f32 = 18.0;
pub const TILE: f32 = 44.0;
pub const ICON: f32 = 28.0;
/// Dock magnification (like macOS): the tile under the pointer grows to this size, its neighbours less, over
/// this many tiles on each side
pub const MAG_MAX: f32 = 1.7;
pub const MAG_SPAN: f32 = 3.0;
/// room above the apps island for the grown icons
pub const MAG_ROOM: f32 = 34.0;
/// the folded status island's handle: a hover strip at the screen's right edge
pub const HANDLE_W: f32 = 10.0;
/// the language pop: its width, and its times (grow, stay, go back)
pub const LANG_POP_W: f32 = 58.0;
pub const LANG_POP_S: (f32, f32, f32) = (0.2, 1.1, 0.3);

/// How far the language pop is out (0 = in the handle .. 1 = full); 0 when there is none.
pub fn lang_pop_k(m: &Model) -> f32 {
    let Some(t0) = m.lang_pop else { return 0.0 };
    let t = t0.elapsed().as_secs_f32();
    let (a, b, c) = LANG_POP_S;
    let e = |k: f32| 1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(3);
    if t < a {
        e(t / a)
    } else if t < a + b {
        1.0
    } else if t < a + b + c {
        1.0 - e((t - a - b) / c)
    } else {
        0.0
    }
}

/// What moves on the bar right now: the magnifier (the pointer along the apps island, strength 0..1) and each island's slide (1 out ..
/// 0 slid away into its screen edge, where only a thin handle stays).
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub mag: Option<(f32, f32)>,
    /// LEFT, APPS, STATUS
    pub fold: [f32; 3],
}

impl Default for Motion {
    fn default() -> Self {
        Motion { mag: None, fold: [1.0; 3] }
    }
}

/// Below this an island has slid away: only its handle is there.
pub const FOLDED: f32 = 0.04;
/// the apps island's handle at the bottom edge: thin, so a maximized app keeps almost all of its last row
pub const HANDLE_B: f32 = 6.0;

/// The island a bar item belongs to (activities belong to none: they stay where they are).
pub fn hit_island(h: &Hit) -> Option<usize> {
    match h {
        Hit::Workspace(_) | Hit::WsAdd | Hit::Desk(_) | Hit::DeskAdd => Some(LEFT),
        Hit::Start | Hit::Search | Hit::Dock(_) | Hit::DockOverflow => Some(APPS),
        Hit::Tray | Hit::TrayPinned(_) | Hit::Meter | Hit::Lang | Hit::Quick | Hit::Clock | Hit::Sign(_) | Hit::Notifs | Hit::ShowDesktop | Hit::QSettings => Some(STATUS),
        _ => None,
    }
}

// Segoe Fluent Icons
pub mod g {
    pub const SEARCH: u32 = 0xE721;
    pub const CHEVRON_UP: u32 = 0xE70E;
    pub const CHEVRON_RIGHT: u32 = 0xE76C;
    pub const SHIELD: u32 = 0xEA18;
    pub const WIFI: [u32; 4] = [0xE872, 0xE873, 0xE874, 0xE701];
    pub const ETHERNET: u32 = 0xE839;
    pub const GLOBE: u32 = 0xE774;
    pub const VOL: [u32; 4] = [0xE992, 0xE993, 0xE994, 0xE995];
    pub const MUTE: u32 = 0xE74F;
    pub const BLUETOOTH: u32 = 0xE702;
    pub const SUN: u32 = 0xE706;
    pub const MOON: u32 = 0xE708;
    pub const COLOR: u32 = 0xE790;
    pub const VPN: u32 = 0xE705;
    pub const POWER: u32 = 0xE7E8;
    pub const SETTINGS: u32 = 0xE713;
    pub const PLAY: u32 = 0xE768;
    pub const PAUSE: u32 = 0xE769;
    pub const NEXT: u32 = 0xE893;
    pub const PREV: u32 = 0xE892;
    pub const LOCK: u32 = 0xE72E;
    pub const RESTART: u32 = 0xE777;
    pub const SIGNOUT: u32 = 0xE748;
    pub const SLEEP: u32 = 0xE708;
    pub const DOC: u32 = 0xE8A5;
    pub const FOLDER: u32 = 0xE8B7;
    pub const OPEN_EXT: u32 = 0xE8A7;
    pub const APPS: u32 = 0xE71D;
    pub const CHECK: u32 = 0xE73E;
    pub const ERROR: u32 = 0xE783;
    pub const ADD: u32 = 0xE710;
    pub const PIN: u32 = 0xE718;
    pub const UNPIN: u32 = 0xE77A;
    pub const ADMIN: u32 = 0xE7EF;
    pub const CLOSE: u32 = 0xE8BB;
    pub const DELETE: u32 = 0xE74D;
    /// Segoe Fluent Icons "Sparkle" (three stars; checked in a rendering of the font, 2026-11-28)
    pub const SPARKLE: u32 = 0xF4A5;
    /// a bold arrow up (send)
    pub const SEND_UP: u32 = 0xF0AD;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Start,
    Search,
    Dock(usize),
    /// apps overflow button when dock items do not fit inside the apps island
    DockOverflow,
    Tray,
    /// pinned tray icon i (index into Model::tray) shown right next to the chevron on the status island
    TrayPinned(usize),
    Meter,
    Lang,
    Quick,
    Clock,
    /// a small sign on the status island (signs.rs: USB drive, restart, printer)
    Sign(u8),
    /// the number of unread notifications by the clock
    Notifs,
    /// thin Show Desktop strip at the end of the status island
    ShowDesktop,
    Activity(usize),
    /// a row of the in-page menu
    // quick panel
    QTile(usize),
    /// a Quick Settings tile page's dot
    QDot(usize),
    QSlider(usize),
    /// click on the master speaker icon to mute/unmute
    QMute,
    /// click on the microphone mute icon
    QMicMute,
    /// 3-way power mode selector (0 efficiency, 1 balanced, 2 performance)
    QPowerMode(u8),
    QMedia(usize),
    /// click/drag on the media card timeline bar to seek
    QMediaSeek,
    /// switch active media player (-1 prev, +1 next)
    QMediaSwitch(i8),
    QSettings,
    /// background: picture (0) or slideshow (1); a recent picture; a recent slideshow folder; slideshow interval (ms); pick a file or folder; next picture; fit
    QBgMode(u8),
    QBgThumb(usize),
    QBgFolder(usize),
    QBgInterval(u32),
    QBgPick,
    QBgNext,
    /// the background row of the quick panel: opens the Background page
    QBgOpen,
    /// a fit chip on the Background page (Windows' position code)
    QBgFitTo(u8),
    /// AI wallpaper: the Background page's row (opens the AI page); on that page the prompt field, Create, Set,
    /// Try again, the error line (opens Settings)
    QAiOpen,
    QAiField,
    QAiCreate,
    QAiSet,
    QAiAgain,
    QAiError,
    /// Quick Settings: a tile's page arrow, the sound page arrow; on a page: back, the radio switch, row i,
    /// button k of row i, "connect automatically", text field (0 key, 1 network name), the settings link, an
    /// app's mute in the mixer, "turn on Location services"
    QMore(usize),
    QSoundMore,
    QBack,
    QPageToggle,
    QRow(usize),
    QBtn(usize, u8),
    QCheck,
    QField(u8),
    QLink,
    QMixMute(usize),
    QLocation,
    /// settings page: a text field (0 the Gemini key) / clear it
    SetField(u8),
    SetClear(u8),
    Workspace(usize),
    WsAdd,
    /// a Windows virtual desktop (left island "Desktops"), and its "+"
    Desk(usize),
    DeskAdd,
    /// the calendar page: month back / on, a day of the grid, back to today, a footer link
    CalPrev,
    CalNext,
    CalDay(u8),
    CalToday,
    CalLink(u8),
    /// toggle Do Not Disturb directly from the Calendar page
    CalDnd,
    /// right-click menu row
    Menu(usize),
    /// settings page: (option, value)
    SetOpt(u8, u8),
    /// the Settings window: a section in its list / a button on a page (0 reset island positions, 1 sign in with
    /// DeepSeek, 2 sign in with Mistral, 3 sign out)
    SetNav(u8),
    /// preview thumbnail k: open / close
    Thumb(usize),
    ThumbClose(usize),
}

/// A piece of the bar that is painted alone. What moves is moved by the compositor, piece by piece (motion.rs); the
/// glass, its shadow and the hover plate are made there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// the line of an island that slid away
    Handle(usize),
    /// everything of an item that is no app tile
    Item(Hit),
    /// the line after Start and Search (0), after the pinned apps (1)
    Line(usize),
    /// dock item i: what is as wide as its tile / what stays as it is while the tile grows / its icon / the badge on
    /// it / the whole labeled tile
    Plate(usize),
    Marks(usize),
    Icon(usize),
    Badge(usize),
    Labeled(usize),
    /// the app carried along the bar, and the mark where a carried app lands
    Carry,
    Drop,
    Act(usize),
    /// the keyboard's focus ring
    Focus,
}

impl Part {
    /// The dock item it belongs to.
    fn dock(self) -> Option<usize> {
        match self {
            Part::Plate(i) | Part::Marks(i) | Part::Icon(i) | Part::Badge(i) | Part::Labeled(i) => Some(i),
            _ => None,
        }
    }
    /// The island it lies on (activities and the focus ring: none).
    fn island(self) -> Option<usize> {
        match self {
            Part::Handle(k) => Some(k),
            Part::Item(h) => hit_island(&h),
            Part::Act(_) | Part::Focus => None,
            _ => Some(APPS),
        }
    }
}

/// Where everything on one monitor's bar is.
#[derive(Clone, Debug, Default)]
pub struct BarLayout {
    /// the workspace switcher (far left)
    pub ws_isl: R,
    pub apps_isl: R,
    pub status_isl: R,
    pub acts: Vec<R>,
    pub tile: f32,
    pub hits: Vec<(R, Hit)>,
    pub divider_x: Option<f32>,
    /// the line after Start and Search
    pub lead_divider_x: Option<f32>,
    /// magnifier: the scale of each dock tile (empty when off), and whether it is showing
    pub mag: Vec<f32>,
    pub mag_on: bool,
    /// the apps island with no magnification (the place its window is made for)
    pub apps_rest: R,
    /// an island (LEFT, APPS, STATUS) has slid away: its rectangle is the thin handle at its screen edge
    pub handle: [bool; 3],
    /// the status island is away, showing only a new keyboard language for a moment
    pub lang_pop: bool,
    /// each island out, where it stays (pages open from here, and the pointer keeps it out inside it)
    pub rest: [R; 3],
    /// the bar items where they are with every island out
    pub rest_hits: Vec<(R, Hit)>,
    /// the strip's size: a sliding island's window ends at the screen's left, right and bottom edges (the
    /// next monitor never shows it); (0, 0) = no limit
    pub bounds: (f32, f32),
    /// one bar across the screen: the islands meet with square ends and no edge lines between them
    pub flat: bool,
    /// the screen edge each island (LEFT, APPS, STATUS) touches; at the left and right ones it stands upright
    pub edge: [Edge; 3],
    /// first dock index hidden behind the overflow button (None when all dock apps fit on the bar)
    pub overflow_start: Option<usize>,
    /// the icon's size as a part of its tile (the icon sizes in Settings; 0: the usual one)
    pub icon_k: f32,
    /// how far each island goes when it slides away, and the handle it leaves at its wall
    pub far: [(f32, f32); 3],
    pub wall: [R; 3],
}

impl BarLayout {
    /// An app icon's size on a tile of this layout.
    pub fn icon(&self) -> f32 {
        self.tile * if self.icon_k > 0.0 { self.icon_k } else { ICON / TILE }
    }
    /// The part of `r` on this monitor (an island sliding away goes over the edge).
    pub fn on_screen(&self, r: R) -> R {
        if self.bounds.0 <= 0.0 || r.w <= 0.0 {
            return r;
        }
        let (x0, y0, x1, y1) = (r.x.max(0.0), r.y.max(0.0), r.r().min(self.bounds.0), r.b().min(self.bounds.1));
        // all of it past the edge (a moment before it becomes its handle): one pixel at the edge keeps its
        // window, so no other island's window changes places in that frame
        if x1 <= x0 || y1 <= y0 { R::new(x0.min(self.bounds.0 - 1.0), y0.min(self.bounds.1 - 1.0), 1.0, 1.0) } else { R::new(x0, y0, x1 - x0, y1 - y0) }
    }
    /// Every island window: (its rectangle on the screen, its glass plate as drawn (None: a handle draws no
    /// glass), which island it is (None: an activity)).
    fn parts(&self, s: f32) -> Vec<(R, Option<(R, f32)>, Option<usize>)> {
        let rad = if self.flat { 0.0 } else { RAD * s };
        let fit = |r: R, rad: f32| (r, rad.min(r.w / 2.0).min(r.h / 2.0));
        let mut v = vec![];
        for (k, r) in [self.ws_isl, self.apps_isl, self.status_isl].into_iter().enumerate() {
            v.push((self.on_screen(r), if self.handle[k] { None } else { Some(fit(r, rad)) }, Some(k)));
        }
        v.extend(self.acts.iter().map(|r| (self.on_screen(*r), Some((*r, (r.h / 2.0).min(r.w / 2.0))), None)));
        v.retain(|p| p.0.w > 0.0);
        v
    }
    /// Island `k` (LEFT, APPS, STATUS) where it is now: out, sliding, or its handle.
    pub fn isl(&self, k: usize) -> R {
        match k {
            LEFT => self.ws_isl,
            APPS => self.apps_isl,
            _ => self.status_isl,
        }
    }
    pub fn islands(&self) -> Vec<R> {
        self.parts(1.0).into_iter().map(|p| p.0).collect()
    }
    /// Which of `islands` is the apps island.
    pub fn apps_index(&self) -> Option<usize> {
        self.parts(1.0).iter().position(|p| p.2 == Some(APPS))
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().find(|(r, _)| r.has(x, y)).map(|(_, h)| *h)
    }
    /// The glass plate of each island, in the order of `islands`: its rectangle and corner radius exactly as
    /// `draw_bar` draws it (None: the island shows no glass, a handle). The blur behind an island and its
    /// shadow take their shape from here. A sliding island's plate goes on past the screen edge.
    pub fn plates(&self, s: f32) -> Vec<Option<(R, f32)>> {
        self.parts(s).into_iter().map(|p| p.1).collect()
    }
    /// Where the bar item is with its island out (pages open there, never at a sliding island).
    pub fn rest_hit(&self, want: Hit) -> Option<R> {
        self.rest_hits.iter().find(|(_, h)| *h == want).map(|(r, _)| *r)
    }
    /// The pointer's place along island `k` (x in a row, y when it stands upright).
    pub fn along(&self, k: usize, x: f32, y: f32) -> f32 {
        if self.edge[k].vertical() { y } else { x }
    }
    /// The apps island grown by `along` at its ends and by `cross` at its sides (a drop near it still lands).
    pub fn apps_zone(&self, along: f32, cross: f32) -> R {
        if self.edge[APPS].vertical() { self.apps_isl.inset(-cross, -along) } else { self.apps_isl.inset(-along, -cross) }
    }
    /// Has the point left the apps island by more than `d` away from its wall (a pin let go there unpins)?
    pub fn off_apps(&self, x: f32, y: f32, d: f32) -> bool {
        let a = self.apps_isl;
        match self.edge[APPS] {
            Edge::Bottom => y < a.y - d,
            Edge::Top => y > a.b() + d,
            Edge::Left => x > a.r() + d,
            Edge::Right => x < a.x - d,
        }
    }
    /// Where an app let go at (x, y) lands among the bar's pinned tiles `pinned` (their rectangles, in order): the
    /// place it takes, and the drop mark's place along the island.
    pub fn pin_slot(&self, pinned: &[R], x: f32, y: f32, s: f32) -> (usize, f32) {
        let av = self.edge[APPS].vertical();
        let p = if av { y } else { x };
        let start = |r: &R| if av { r.y } else { r.x };
        let mid = |r: &R| if av { r.cy() } else { r.cx() };
        let end = |r: &R| if av { r.b() } else { r.r() };
        let at = pinned.iter().filter(|r| mid(r) < p).count();
        let mark = match (pinned.get(at), pinned.last()) {
            (Some(r), _) => start(r),
            (None, Some(r)) => end(r),
            (None, None) => self.hits.iter().find(|(_, hit)| *hit == Hit::Search).map(|(r, _)| end(r) + 6.5 * s).unwrap_or(start(&self.apps_isl) + 8.0 * s),
        };
        (at, mark)
    }
    /// A grown app icon of the magnifier: tile `r` of dock item `i` (its side at the island's wall stays put).
    pub fn mag_icon(&self, r: R, i: usize, s: f32) -> R {
        let icon = self.icon().round();
        let size = (icon * self.mag.get(i).copied().unwrap_or(1.0)).round();
        let rest = icon_rect(r, self.edge[APPS], icon, s);
        let (ox, oy) = self.edge[APPS].out();
        let (cx, cy) = (rest.cx() + ox * (size - icon) / 2.0, rest.cy() + oy * (size - icon) / 2.0);
        R::new(cx - size / 2.0, cy - size / 2.0, size, size)
    }
    /// The apps island's window while the magnifier may work: the island at rest, room for it to lengthen by its
    /// whole growth either way (near a screen end it grows only inward), and room for the icons to grow away from
    /// its wall. Made once: nothing about it changes while the magnifier works.
    pub fn mag_window(&self, s: f32) -> R {
        let (reach, room, a) = (2.0 * mag_reach(self.tile), (MAG_ROOM * s).ceil(), self.apps_rest);
        let r = match self.edge[APPS] {
            Edge::Bottom => R::new(a.x - reach, a.y - room, a.w + 2.0 * reach, a.h + room),
            Edge::Top => R::new(a.x - reach, a.y, a.w + 2.0 * reach, a.h + room),
            Edge::Left => R::new(a.x, a.y - reach, a.w + room, a.h + 2.0 * reach),
            Edge::Right => R::new(a.x - room, a.y - reach, a.w + room, a.h + 2.0 * reach),
        };
        R::new(r.x.floor(), r.y.floor(), r.w.ceil(), r.h.ceil())
    }
}

/// How far each end of the apps island can move out when the magnifier is at full strength. The tiles' growth
/// follows a raised cosine over MAG_SPAN tiles on each side; such windows, one tile apart, always add up to
/// MAG_SPAN, so all tiles together never grow by more than (MAG_MAX - 1) * MAG_SPAN tiles.
pub fn mag_reach(tile: f32) -> f32 {
    ((MAG_MAX - 1.0) * MAG_SPAN * tile / 2.0).ceil() + 2.0
}

/// The growth of one tile whose centre is `d` away from the pointer (in units of MAG_SPAN tiles), at strength k.
fn mag_scale(d: f32, k: f32) -> f32 {
    if d < 1.0 { 1.0 + (MAG_MAX - 1.0) * k * ((std::f32::consts::PI * d).cos() + 1.0) / 2.0 } else { 1.0 }
}

/// The clock's two lines as the settings say. At first: 24-hour, Persian digits, the Persian date as year/month/day
/// in numbers (the calendar page has the names) (Sajjad 2026-11-28).
fn clock_lines(m: &Model, narrow: bool) -> (String, String) {
    m.cfg.more.clock_lines(&m.clock, narrow)
}

/// The clock's cell keeps its width while the seconds run: every digit counts as a wide one.
fn wide_digits(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_digit() { '0' } else if ('۰'..='۹').contains(&c) { '۳' } else { c }).collect()
}

pub fn layout_bar(cv: &Canvas, m: &Model, dock: &[DockItem], w: f32, h: f32, s: f32, mo: &Motion) -> BarLayout {
    let mut lay = BarLayout { bounds: (w, h), ..Default::default() };
    // the full bar: Windows' height, flush with the top or bottom edge; islands float EDGE above it
    let full = m.cfg.full;
    let top_bar = full && m.cfg.full_top;
    let sm = crate::baropts::size_metrics(m.cfg.icon_size);
    let ih = (if full { sm.full_h } else { sm.isl_h }) * s;
    let y = if full { if top_bar { 0.0 } else { h - ih } } else { h - EDGE * s - ih };
    let e = EDGE * s;
    let pad = 5.0 * s;
    let hw = (HANDLE_W * s).round();
    // a moved island is always out (it never slides to an edge); it touches its screen edge, and at the left or
    // right edge it stands upright (Sajjad 2026-11-30)
    let moved = |k: usize| if full { None } else { m.cfg.isl_pos[k] };
    let edges = if top_bar {
        [Edge::Top; 3]
    } else {
        [LEFT, APPS, STATUS].map(|k| moved(k).map(|p| p.0).unwrap_or(Edge::Bottom))
    };
    lay.edge = edges;
    let vert = |k: usize| edges[k].vertical();
    let fold = [0, 1, 2].map(|k| if moved(k).is_some() && !m.cfg.auto_hide { 1.0 } else { mo.fold[k].clamp(0.0, 1.0) });
    // where a moved island of this size goes: against its edge, its centre at the saved part of that edge, whole
    // on the screen
    let place = |r: R, k: usize| -> R {
        let Some((ed, at)) = moved(k) else { return r };
        if ed.vertical() {
            let y = (at * h - r.h / 2.0).clamp(e, (h - e - r.h).max(e)).round();
            let x = if ed == Edge::Left { e } else { w - e - r.w };
            R::new(x.round(), y, r.w, r.h)
        } else {
            let x = (at * w - r.w / 2.0).clamp(e, (w - e - r.w).max(e)).round();
            let y = if ed == Edge::Top { e } else { h - e - r.h };
            R::new(x, y.round(), r.w, r.h)
        }
    };
    // the items of island k laid out from (0, 0) go to where the island is
    let to_island = |hits: &mut Vec<(R, Hit)>, from: usize, at: R| {
        for (r, _) in hits.iter_mut().skip(from) {
            *r = R::new(r.x + at.x, r.y + at.y, r.w, r.h);
        }
    };
    // status island width from its parts
    let (l1, l2) = clock_lines(m, false);
    let l1 = if m.cfg.more.clock_secs { wide_digits(&l1) } else { l1 };
    let dnd_w = if crate::signs::dnd_shown(m) { 20.0 * s } else { 0.0 };
    let signs = crate::signs::shown(m);
    let sign_cell = (crate::signs::CELL * s).round();
    let unread_w = if crate::signs::unread(m) > 0 { (crate::signs::CELL * s).round() } else { 0.0 };
    let clock_w = cv.measure(&l1, 12.5 * s, 600).max(cv.measure(&l2, 11.0 * s, 400)) + 22.0 * s + dnd_w;
    let meter_w = meter_width(m, s);
    let tray_w = 34.0 * s;
    let pinned_tray = m.pinned_tray_indices();
    let tray_pin_cell = (26.0 * s).round();
    let tray_pins_w = pinned_tray.len() as f32 * tray_pin_cell;
    let lang_w = 40.0 * s;
    // no settings gear in the island any more (Sajjad 2026-12-01): the taskbar settings open from Start's footer
    // gear and from the bar's right-click menu
    let gear_w = 0.0;
    // the network and the sound (a VPN or proxy is a small shield on the network icon, no cell of its own)
    let cluster_w = (16.0 * 2.0 + 12.0 * 3.0) * s + if m.status.battery.present { 52.0 * s } else { 0.0 } + 16.0 * s;
    let desk_w = if m.cfg.show_desktop { (crate::showdesk::STRIP_W * s).round() } else { 0.0 };
    let sep_n = 3.0 + if meter_w > 0.0 { 1.0 } else { 0.0 } + if desk_w > 0.0 { 0.5 } else { 0.0 };
    let seps = sep_n * 7.0 * s;
    // whole pixels everywhere on the bar (sharp text and icons)
    let status_full = (pad * 2.0 + tray_w + tray_pins_w + signs.len() as f32 * sign_cell + meter_w + lang_w + cluster_w + clock_w + unread_w + desk_w + gear_w + seps).round();
    let open = if vert(STATUS) {
        // upright: the same cells top to bottom, each as tall as it needs
        let cells = status_cells_v(m, s);
        let gap = 5.0 * s;
        let total = (pad * 2.0 + cells.iter().map(|c| c.1).sum::<f32>() + gap * (cells.len() as f32 - 1.0)).round();
        let open = place(R::new(0.0, 0.0, ih, total), STATUS);
        let mut cy = open.y + pad;
        for (hh, ch) in cells {
            lay.hits.push((R::new(open.x + 4.0 * s, cy.round(), ih - 8.0 * s, ch), hh));
            cy += ch + gap;
        }
        open
    } else {
        let open = place(R::new(w - e - status_full, y, status_full, ih), STATUS);
        let sy = open.y;
        // the status items, with the island out
        let mut x = open.x + pad;
        let cell = |x: f32, cw: f32| R::new(x, sy + 4.0 * s, cw, ih - 8.0 * s);
        lay.hits.push((cell(x, tray_w), Hit::Tray));
        x += tray_w;
        for idx in &pinned_tray {
            lay.hits.push((cell(x, tray_pin_cell), Hit::TrayPinned(*idx)));
            x += tray_pin_cell;
        }
        for k in &signs {
            lay.hits.push((cell(x, sign_cell), Hit::Sign(*k)));
            x += sign_cell;
        }
        x += 7.0 * s;
        if meter_w > 0.0 {
            lay.hits.push((cell(x, meter_w), Hit::Meter));
            x += meter_w + 7.0 * s;
        }
        lay.hits.push((cell(x, lang_w), Hit::Lang));
        x += lang_w + 7.0 * s;
        lay.hits.push((cell(x, cluster_w), Hit::Quick));
        x += cluster_w + 7.0 * s;
        lay.hits.push((cell(x, clock_w), Hit::Clock));
        x += clock_w;
        if unread_w > 0.0 {
            lay.hits.push((cell(x, unread_w), Hit::Notifs));
            x += unread_w;
        }
        if desk_w > 0.0 {
            let dx = x + 3.5 * s;
            let dw = if full { (w - dx).max(desk_w) } else { (open.r() - pad - dx).max(desk_w) };
            lay.hits.push((R::new(dx, if full { sy } else { sy + 4.0 * s }, dw, if full { ih } else { ih - 8.0 * s }), Hit::ShowDesktop));
        }
        let _ = (x, gear_w);
        open
    };
    let sy = open.y;

    // the left island: workspaces (names), Windows' desktops (numbers), or nothing; the current one on a plate,
    // a plus at the end. Just turned off, it slides away with what it held
    let left = if m.cfg.left < 2 { Some(m.cfg.left) } else if fold[LEFT] > FOLDED { Some(m.cfg.left_was.min(1)) } else { None };
    let mut ws_open = R::default();
    if let Some(content) = left {
        let from = lay.hits.len();
        let names: Vec<String> = if content == 0 { m.ws.list.iter().map(|x| x.name.clone()).collect() } else { m.vdesks.clone() };
        let item = |i: usize| if content == 0 { Hit::Workspace(i) } else { Hit::Desk(i) };
        let add = if content == 0 { Hit::WsAdd } else { Hit::DeskAdd };
        if vert(LEFT) {
            // upright: one row each, as wide as the island
            let (cw, ch) = (ih - 12.0 * s, (30.0 * s).round());
            let mut wy = pad + 2.0 * s;
            for i in 0..names.len() {
                lay.hits.push((R::new(6.0 * s, wy, cw, ch), item(i)));
                wy += ch + 2.0 * s;
            }
            lay.hits.push((R::new(6.0 * s, wy, cw, ch), add));
            wy += ch + pad + 2.0 * s;
            ws_open = R::new(0.0, 0.0, ih, wy.round());
        } else {
            let mut wx = pad;
            for (i, n) in names.iter().enumerate() {
                let ww = if content == 0 { (cv.measure(n, 13.0 * s, 600) + 24.0 * s).round() } else { (cv.measure(n, 13.0 * s, 600) + 22.0 * s).round().max(34.0 * s) };
                lay.hits.push((R::new(wx, 9.0 * s, ww, ih - 18.0 * s), item(i)));
                wx += ww + 2.0 * s;
            }
            lay.hits.push((R::new(wx, 9.0 * s, 32.0 * s, ih - 18.0 * s), add));
            wx += 32.0 * s + pad;
            ws_open = R::new(0.0, 0.0, wx, ih);
        }
        // its usual place at the left end of the bottom row, or where it was dragged
        let to = if moved(LEFT).is_some() { place(ws_open, LEFT) } else { R::new(e, y, ws_open.w, ih) };
        to_island(&mut lay.hits, from, to);
        ws_open = to;
    }

    // activities go left of the status island; the apps island keeps clear of where the status island and
    // they are when out (so it never changes while an island slides)
    let acts: Vec<f32> = m.activities.iter().take(3).map(|a| (cv.measure(&activity_label(a), 12.0 * s, 600) + 44.0 * s).min(220.0 * s).round()).collect();
    let acts_w: f32 = acts.iter().map(|pw| pw + 8.0 * s).sum();
    // a moved island leaves the row: it limits the apps island no more
    let right_limit = if moved(STATUS).is_some() { w - e } else { open.x - 8.0 * s } - acts_w;
    let left_limit = if m.cfg.left < 2 && moved(LEFT).is_none() { ws_open.r() } else { 0.0 };

    // ONE centre island (Sajjad): [Start][Search icon] | pinned apps | open apps;
    // tiles never shrink under a readable size and never leave their island (overflow goes behind one button)
    let av = vert(APPS);
    let pinned = dock.iter().filter(|d| d.pinned).count();
    let span = if av { h } else { w };
    let tile_base = if full { (ih - 8.0 * s).min(sm.tile * s) } else { sm.tile * s };
    let (min_p, max_p) = if moved(APPS).is_some() {
        (e, (span - e).max(e))
    } else if full {
        let min_x = if left_limit > 0.0 { left_limit + 4.0 * s } else { 4.0 * s };
        let max_x = right_limit.min(open.x - 4.0 * s).max(min_x);
        (min_x, max_x)
    } else {
        let min_x = if left_limit > 0.0 { left_limit + 8.0 * s } else { e };
        let max_x = right_limit.max(min_x);
        (min_x, max_x)
    };
    let use_labels = m.cfg.never_combine && !av;
    let has_label: Vec<bool> = dock.iter().map(|d| use_labels && !d.windows.is_empty()).collect();
    let (fit, label_w) = if use_labels && has_label.iter().any(|&b| b) {
        crate::overflow::fit_dock_labeled(
            &has_label,
            pinned,
            tile_base,
            crate::baropts::LABEL_W * s,
            crate::baropts::MIN_LABEL_W * s,
            pad,
            s,
            min_p,
            max_p,
            span,
            m.cfg.apps_left,
            moved(APPS).is_some(),
        )
    } else {
        (
            crate::overflow::fit_dock_min(
                dock.len(),
                pinned,
                tile_base,
                sm.min_tile * s,
                pad,
                s,
                min_p,
                max_p,
                span,
                m.cfg.apps_left,
                moved(APPS).is_some(),
            ),
            tile_base,
        )
    };
    let tile = fit.tile;
    let vis_n = fit.visible;
    let has_div = fit.has_div;
    lay.overflow_start = fit.overflow.then_some(vis_n);
    lay.apps_isl = if moved(APPS).is_some() {
        place(if av { R::new(0.0, 0.0, ih, fit.isl_len) } else { R::new(0.0, y, fit.isl_len, ih) }, APPS)
    } else {
        R::new(fit.isl_start, y, fit.isl_len, ih)
    };
    lay.tile = tile;
    lay.icon_k = sm.icon / sm.tile;
    lay.apps_rest = lay.apps_isl;
    // where along the island a rectangle starts, and how long it is
    let a0 = |r: R| if av { r.y } else { r.x };
    let alen = |r: R| if av { r.h } else { r.w };
    // magnifier (macOS Dock): tiles near the pointer grow (a cosine falloff over MAG_SPAN tiles on each side);
    // disabled while overflowed or in never-combine labeled mode
    let mut scales = vec![1.0f32; vis_n];
    if let Some((px, k)) = mo.mag.filter(|(_, k)| *k > 0.001 && fold[APPS] >= 0.999 && !fit.overflow && !use_labels) {
        let mut cx = a0(lay.apps_isl) + pad + 2.0 * tile + if vis_n > 0 { 13.0 * s } else { 0.0 };
        for (i, sc) in scales.iter_mut().enumerate() {
            if has_div && i == pinned {
                cx += 13.0 * s;
            }
            *sc = mag_scale((px - (cx + tile / 2.0)).abs() / (MAG_SPAN * tile), k);
            cx += tile;
        }
        let extra: f32 = scales.iter().map(|v| (v - 1.0) * tile).sum();
        let grow_before = if m.cfg.apps_left && moved(APPS).is_none() { 0.0 } else { extra / 2.0 };
        let len = (alen(lay.apps_isl) + extra).round();
        let start = (a0(lay.apps_isl) - grow_before).round().clamp(e.min(a0(lay.apps_isl)), (span - e - len).max(e.min(a0(lay.apps_isl))));
        let r = lay.apps_isl;
        lay.apps_isl = if av { R::new(r.x, start, r.w, len) } else { R::new(start, r.y, len, r.h) };
        lay.mag_on = extra > 0.0;
    }
    let cross = (ih - tile) / 2.0;
    let isl = lay.apps_isl;
    let tile_at = |t: f32, len: f32| if av { R::new(isl.x + cross, t, tile, len) } else { R::new(t, isl.y + cross, len, tile) };
    let mut t = a0(isl) + pad;
    lay.hits.push((tile_at(t, tile), Hit::Start));
    t += tile;
    lay.hits.push((tile_at(t, tile), Hit::Search));
    t += tile;
    if vis_n > 0 || fit.overflow {
        lay.lead_divider_x = Some(t + 6.5 * s);
        t += 13.0 * s;
    }
    for i in 0..vis_n {
        if has_div && i == pinned {
            lay.divider_x = Some(t + 6.5 * s);
            t += 13.0 * s;
        }
        if has_label[i] {
            lay.hits.push((tile_at(t, label_w), Hit::Dock(i)));
            t += label_w + 3.0 * s;
        } else {
            let tw = tile * scales[i];
            lay.hits.push((tile_at(t, tw), Hit::Dock(i)));
            t += tw;
        }
    }
    if fit.overflow {
        lay.hits.push((tile_at(t, tile), Hit::DockOverflow));
    }
    lay.mag = scales;
    lay.rest = [ws_open, lay.apps_rest, open];
    lay.rest_hits = lay.hits.clone();

    // each island slides into its own screen edge: the left one to the left, the apps island down, the status
    // island to the right. Away, a thin handle at that edge stays; the pointer there brings the island back
    let mut far = [(-(ws_open.r() + 2.0 * s), 0.0), (0.0, if top_bar { -(ih + 2.0 * s) } else { h - y + 2.0 * s }), (w - open.x + 2.0 * s, 0.0)];
    // an island the user put at another edge goes away into that edge, and its handle stays there
    let hb = (HANDLE_B * s).round();
    let mut own_handle = [None; 3];
    for (k, at) in [(LEFT, ws_open), (APPS, lay.apps_rest), (STATUS, open)] {
        let Some((ed, _)) = moved(k) else { continue };
        (far[k], own_handle[k]) = match ed {
            Edge::Bottom => ((0.0, h - at.y + 2.0 * s), Some(R::new(at.x, h - hb, at.w, hb))),
            Edge::Top => ((0.0, -(at.b() + 2.0 * s)), Some(R::new(at.x, 0.0, at.w, hb))),
            Edge::Left => ((-(at.r() + 2.0 * s), 0.0), Some(R::new(0.0, at.y, hw, at.h))),
            Edge::Right => ((w - at.x + 2.0 * s, 0.0), Some(R::new(w - hw, at.y, hw, at.h))),
        };
    }
    let shift = [LEFT, APPS, STATUS].map(|k| (((1.0 - fold[k]) * far[k].0).round(), ((1.0 - fold[k]) * far[k].1).round()));
    lay.far = far;
    lay.wall = [
        own_handle[LEFT].unwrap_or(R::new(0.0, y, hw, if top_bar { ih } else { h - y })),
        own_handle[APPS].unwrap_or(R::new(lay.apps_rest.x, if top_bar { 0.0 } else { h - hb }, lay.apps_rest.w, hb)),
        own_handle[STATUS].unwrap_or(R::new(w - hw, sy, hw, if top_bar { ih } else { h - sy })),
    ];
    lay.handle = [m.cfg.left < 2 && fold[LEFT] < FOLDED, fold[APPS] < FOLDED, fold[STATUS] < FOLDED];
    let mv = |r: R, k: usize| R::new(r.x + shift[k].0, r.y + shift[k].1, r.w, r.h);
    // the left island (gone once it slid away after None was chosen)
    lay.ws_isl = if left.is_none() || (m.cfg.left == 2 && fold[LEFT] < FOLDED) {
        R::default()
    } else if lay.handle[LEFT] {
        lay.wall[LEFT]
    } else {
        mv(ws_open, LEFT)
    };
    // the apps island
    if lay.handle[APPS] {
        lay.apps_isl = lay.wall[APPS];
        lay.apps_rest = lay.apps_isl;
        lay.lead_divider_x = None;
        lay.divider_x = None;
        lay.mag_on = false;
    } else {
        lay.apps_isl = mv(lay.apps_isl, APPS);
        lay.apps_rest = mv(lay.apps_rest, APPS);
    }
    // the status island; away, a new keyboard language shows in a small island for a moment: it grows from
    // the corner, stays, and goes back into the handle (Sajjad 2026-11-28)
    let handle = lay.wall[STATUS];
    let pk = lang_pop_k(m);
    lay.status_isl = if lay.handle[STATUS] && pk > 0.0 {
        lay.handle[STATUS] = false;
        lay.lang_pop = true;
        let pill = match moved(STATUS).map(|p| p.0) {
            None => R::new(w - EDGE * s - LANG_POP_W * s, sy, LANG_POP_W * s, ih),
            Some(ed) if ed.vertical() => R::new(open.x, (open.cy() - LANG_POP_W * s / 2.0).round(), ih, LANG_POP_W * s),
            Some(_) => R::new((open.cx() - LANG_POP_W * s / 2.0).round(), sy, LANG_POP_W * s, ih),
        };
        let l = |a: f32, b: f32| a + (b - a) * pk;
        R::new(l(handle.x, pill.x).round(), l(handle.y, pill.y).round(), l(handle.w, pill.w).round(), l(handle.h, pill.h).round())
    } else if lay.handle[STATUS] {
        handle
    } else {
        mv(open, STATUS)
    };
    // the items go with their island; an island away has none (the language pop holds only the language)
    let handles = lay.handle;
    let (gone_left, pop) = (lay.ws_isl.w <= 0.0, lay.lang_pop);
    lay.hits.retain_mut(|(r, hh)| match hit_island(hh) {
        Some(k) if handles[k] || (k == LEFT && gone_left) || (k == STATUS && pop) => false,
        Some(k) => {
            *r = R::new(r.x + shift[k].0, r.y + shift[k].1, r.w, r.h);
            true
        }
        None => true,
    });
    if lay.lang_pop {
        let si = lay.status_isl;
        lay.hits.push((R::new(si.x + 4.0 * s, si.y + 4.0 * s, (si.w - 8.0 * s).max(0.0), si.h - 8.0 * s), Hit::Lang));
    }

    // one bar across the screen (Sajjad 2026-11-29, like Windows): each island out reaches to its neighbour and
    // to the screen's edges, from its top line down to the bottom; the items stay where they are
    if full {
        lay.flat = true;
        let top = y;
        let bh = if top_bar { ih } else { h - top };
        let b1 = if lay.ws_isl.w > 0.0 && !lay.handle[LEFT] { ws_open.r() } else { 0.0 };
        let b2 = open.x;
        if lay.ws_isl.w > 0.0 && !lay.handle[LEFT] {
            lay.ws_isl = mv(R::new(0.0, top, b1, bh), LEFT);
        }
        if !lay.handle[APPS] {
            let span = R::new(b1, top, (b2 - b1).max(0.0), bh);
            lay.apps_isl = mv(span, APPS);
            // the band never grows: the magnifier's icons grow out of it upward
            lay.apps_rest = lay.apps_isl;
        }
        if !lay.handle[STATUS] && !lay.lang_pop {
            lay.status_isl = mv(R::new(b2, top, w - b2, bh), STATUS);
        }
    }

    // live activities: pills left of the status island where it is now (its row); with the status island upright
    // at a side they stay in the bottom row, clear of it
    let (mut ax, ay) = match moved(STATUS) {
        Some((Edge::Right, _)) => (w - e - ih - 8.0 * s, y),
        Some((Edge::Left, _)) => (w - e, y),
        Some(_) => (lay.status_isl.x - 8.0 * s, lay.status_isl.y),
        None => (lay.status_isl.x - 8.0 * s, y),
    };
    for (i, pw) in acts.iter().enumerate() {
        let r = R::new(ax - pw, ay + 6.0 * s, *pw, ih - 12.0 * s);
        lay.acts.push(r);
        lay.hits.push((r, Hit::Activity(i)));
        ax = r.x - 8.0 * s;
    }
    lay
}

/// The status island's cells standing upright, top to bottom: (item, height).
fn status_cells_v(m: &Model, s: f32) -> Vec<(Hit, f32)> {
    let mut v = vec![(Hit::Tray, 28.0 * s)];
    for idx in m.pinned_tray_indices() {
        v.push((Hit::TrayPinned(idx), 26.0 * s));
    }
    v.extend(crate::signs::shown(m).into_iter().map(|k| (Hit::Sign(k), crate::signs::CELL * s)));
    let stats = [m.cfg.meter_cpu, m.cfg.meter_ram, m.cfg.meter_gpu].iter().filter(|b| **b).count() as f32;
    if m.cfg.meter || stats > 0.0 {
        v.push((Hit::Meter, if m.cfg.meter { 32.0 * s } else { 0.0 } + stats * 34.0 * s));
    }
    v.push((Hit::Lang, 30.0 * s));
    v.push((Hit::Quick, (26.0 * 2.0 + if m.status.battery.present { 32.0 } else { 0.0 } + 6.0) * s));
    // the time, and under it the month and day (the year is on the calendar page)
    v.push((Hit::Clock, 40.0 * s));
    if crate::signs::unread(m) > 0 {
        v.push((Hit::Notifs, 22.0 * s));
    }
    if m.cfg.show_desktop {
        v.push((Hit::ShowDesktop, (crate::showdesk::STRIP_W * s).round()));
    }
    v.into_iter().map(|(h, ch)| (h, ch.round())).collect()
}

/// "۱۴۰۵/۰۹/۰۷" -> "۰۹/۰۷": the short date of an upright clock.
fn month_day(jalali: &str) -> String {
    let parts: Vec<&str> = jalali.split('/').collect();
    if parts.len() == 3 { format!("{}/{}", parts[1], parts[2]) } else { jalali.to_string() }
}

/// A net speed in few letters ("1.2 MB/s" -> "1.2M"), for the upright status island.
fn rate_short(bps: f64) -> String {
    let r = rtbcore::meter::rate(bps);
    let mut it = r.split_whitespace();
    match (it.next(), it.next()) {
        (Some(v), Some(u)) => format!("{v}{}", u.chars().next().unwrap_or('K')),
        _ => r,
    }
}

/// A short mark at the wall side of `r` (the side its island touches), `along` from the middle along the island:
/// `len` long, `th` thick, `inset` from the edge (an open app's dot, the accent pill of the app in front).
pub fn wall_mark(r: R, edge: Edge, along: f32, len: f32, th: f32, inset: f32) -> R {
    match edge {
        Edge::Bottom => R::new(r.cx() + along - len / 2.0, r.b() - inset - th / 2.0, len, th),
        Edge::Top => R::new(r.cx() + along - len / 2.0, r.y + inset - th / 2.0, len, th),
        Edge::Left => R::new(r.x + inset - th / 2.0, r.cy() + along - len / 2.0, th, len),
        Edge::Right => R::new(r.r() - inset - th / 2.0, r.cy() + along - len / 2.0, th, len),
    }
}

/// Where a page, menu, tooltip or preview of `pw` x `ph` opens from `anchor` (a bar item or island) on an island
/// at `edge`: beside it toward the middle of the screen, `gap` away, whole on the w x h screen. Pages of the
/// status island (`right`) line up with its right end in a row at the top or bottom.
#[allow(clippy::too_many_arguments)]
pub fn pop_place(anchor: R, pw: f32, ph: f32, w: f32, h: f32, gap: f32, edge: Edge, right: bool, s: f32) -> (f32, f32) {
    let m = 8.0 * s;
    let fit_x = |x: f32| x.clamp(m, (w - pw - m).max(m)).round();
    let fit_y = |y: f32| y.clamp(m, (h - ph - m).max(m)).round();
    let row_x = if right { anchor.r() - pw } else { anchor.cx() - pw / 2.0 };
    match edge {
        Edge::Left => ((anchor.r() + gap).min(w - pw - m).round(), fit_y(anchor.cy() - ph / 2.0)),
        Edge::Right => ((anchor.x - gap - pw).max(m).round(), fit_y(anchor.cy() - ph / 2.0)),
        // at the top: under it; at the bottom: above it, or under it when there is no room above
        Edge::Top => (fit_x(row_x), fit_y(anchor.b() + gap)),
        Edge::Bottom => (fit_x(row_x), if anchor.y - gap - ph < m { anchor.b() + gap } else { anchor.y - gap - ph }.round()),
    }
}

/// A page of an island that touches a screen wall lines up with the island's outer end on that wall (Sajjad
/// 2026-11-30: the calendar stopped short of the right wall): the same right end as the island at the right wall,
/// the same left end at the left; for an upright island the same top or bottom. `isl`: the island (a zero rect: no
/// rule), (x, y) the page's place from `pop_place`.
#[allow(clippy::too_many_arguments)]
pub fn to_wall(x: f32, y: f32, pw: f32, ph: f32, isl: R, w: f32, h: f32, edge: Edge, s: f32) -> (f32, f32) {
    if isl.w <= 0.0 || isl.h <= 0.0 {
        return (x, y);
    }
    let near = 24.0 * s;
    // a bar flush with the wall (the full-width bar): its pages keep a small margin (round glass at the very edge)
    let m = 8.0 * s;
    let (l, t, r, b) = (if isl.x < 1.0 { m } else { isl.x }, if isl.y < 1.0 { m } else { isl.y }, if isl.r() > w - 1.0 { w - m } else { isl.r() }, if isl.b() > h - 1.0 { h - m } else { isl.b() });
    if edge.vertical() {
        let y = if isl.b() >= h - near { b - ph } else if isl.y <= near { t } else { y };
        (x, y.max(0.0).round())
    } else {
        let x = if isl.r() >= w - near { r - pw } else if isl.x <= near { l } else { x };
        (x.max(0.0).round(), y)
    }
}

pub fn activity_label(a: &rtbcore::progress::Activity) -> String {
    use rtbcore::progress::State;
    match a.state {
        State::Running => match a.value {
            Some(v) => format!("{} {}%", a.name, (v * 100.0).round() as u32),
            None => a.name.clone(),
        },
        State::Done => format!("{} done", a.name),
        State::Failed => format!("{} failed", a.name),
    }
}

/// An app icon of `px` in its tile `r` on an island at `edge`: in the middle, 2 px away from the wall (the open
/// marks sit at the wall side).
pub(crate) fn icon_rect(r: R, edge: Edge, px: f32, s: f32) -> R {
    let (ox, oy) = edge.out();
    R::new(r.cx() - px / 2.0 + ox * 2.0 * s, r.cy() - px / 2.0 + oy * 2.0 * s, px, px).snap()
}

/// A pinned folder's icon: smaller and higher, room for its name below.
pub(crate) fn folder_icon(ir: R, s: f32) -> R {
    let k = 0.78;
    let w = (ir.w * k).round();
    R::new((ir.cx() - w / 2.0).round(), (ir.y - 3.0 * s).round(), w, w)
}

/// A pinned folder's name, small, under its icon (one line, cut at the tile's width).
fn folder_label(cv: &Canvas, t: &Theme, name: &str, r: R, ir: R, s: f32) {
    cv.text_mixed(name, R::new(r.x - 3.0 * s, ir.b() + 0.5 * s, r.w + 6.0 * s, 12.0 * s), 9.0 * s, 500, Align::Center, t.text2);
}

/// The magnifier window above the apps island: the app icons at their grown sizes, standing on the same base
/// line as the small ones (they grow upward, like the macOS Dock). `lay` is in strip coordinates.
pub fn draw_mag(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, dock: &[DockItem], lay: &BarLayout, s: f32) {
    let icon_px = lay.icon().round();
    // one sharp bitmap at the biggest size, drawn smaller for the others
    let big = (icon_px * MAG_MAX).round() as u32;
    // the icons grow away from the island's wall: their side at the wall stays where it is at rest
    let (ox, oy) = lay.edge[APPS].out();
    // a rectangle of `rest` grown to `size`, its wall side kept
    let grown = |rest: R, size: f32| {
        let (cx, cy) = (rest.cx() + ox * (size - rest.w) / 2.0, rest.cy() + oy * (size - rest.h) / 2.0);
        R::new((cx - size / 2.0).round(), (cy - size / 2.0).round(), size, size)
    };
    for (r, h) in &lay.hits {
        let Hit::Dock(i) = *h else { continue };
        let Some(d) = dock.get(i) else { continue };
        let on = |p: Part| m.part.is_none_or(|x| x == p);
        let (on_icon, on_badge) = (on(Part::Icon(i)), on(Part::Badge(i)));
        let sc = lay.mag.get(i).copied().unwrap_or(1.0);
        let size = (icon_px * sc).round();
        // the icon at rest: 2 px off the tile's middle away from the wall (the open marks are at the wall)
        let rest = icon_rect(*r, lay.edge[APPS], icon_px, s);
        // a pinned folder: smaller, its name under it; it grows from where it is at rest
        let ir = if d.folder {
            let f = folder_icon(rest, s);
            if m.part.is_none() {
                folder_label(cv, t, &d.name, *r, f, s);
            }
            grown(f, (size * 0.78).round())
        } else {
            grown(rest, size)
        };
        // an icon out of the magnifier's reach keeps its own 1:1 picture: it looks exactly as it does at rest
        // (drawn smaller from the big picture it changed a little each time the magnifier came and went)
        let req_px = if size == icon_px { icon_px as u32 } else { big };
        let live_key = m.dock_icon_key(d);
        let bmp = icons.get(cv, m, &live_key, req_px).or_else(|| if live_key != d.icon { icons.get(cv, m, &d.icon, req_px) } else { None });
        match bmp {
            _ if !on_icon => {}
            Some(b) => icon_on_glass(cv, t, &b, ir, s, (ir.w / (ICON * s)).max(1.0)),
            None => {
                cv.fill_round(ir, 7.0 * s * sc, t.tile);
                cv.text(&d.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(), ir, 13.0 * s * sc, 600, Align::Center, t.text);
            }
        }
        if let Some(wb) = m.dock_badge(d).filter(|_| on_badge).cloned() {
            draw_overlay_badge(cv, t, m, icons, &wb, ir, s * sc.min(1.3));
        }
    }
}

/// Draw a 16 px notification-area tray icon crisp on whole pixels (shared between pinned status-island icons
/// and the tray overflow popup).
pub fn draw_tray_icon_bitmap(cv: &Canvas, m: &Model, icons: &mut IconCache, ic: &rtbcore::tray::TrayIcon, r: R, isz: f32, press_k: f32) {
    let key = format!("trayicon:{}:{}:{}", ic.owner, ic.uid, ic.rev);
    let k = format!("{}|{}|{key}", isz as u32, m.dark() as u8);
    if !icons.0.contains_key(&k) {
        let prefix = format!("|trayicon:{}:{}:", ic.owner, ic.uid);
        icons.0.retain(|ek, _| !ek.contains(&prefix));
        let light = !m.dark();
        let own = (ic.icon != 0)
            .then(|| rtbcore::icons::hicon_to_image(windows::Win32::UI::WindowsAndMessaging::HICON(ic.icon as *mut _), isz as u32))
            .flatten()
            .filter(|img| img.px.chunks_exact(4).any(|p| p[3] > 8));
        let img = own.map(|img| if light { img.for_light_bar() } else { img }).or_else(|| (!ic.exe.is_empty()).then(|| rtbcore::icons::file_icon(&ic.exe, isz as u32)).flatten());
        let b = img.and_then(|img| cv.make_bitmap(img.w, img.h, &img.px));
        icons.0.insert(k.clone(), b);
    }
    if let Some(Some(b)) = icons.0.get(&k) {
        let w = if press_k > 0.001 { isz * (1.0 - 0.12 * press_k) } else { isz };
        // the place of the icon that is carried just now: the icon itself is under the pointer
        let a = if m.tray_carry.as_ref().is_some_and(|k| *k == ic.stable_key()) { 0.35 } else { 1.0 };
        cv.bitmap(b, R::new((r.cx() - w / 2.0).round(), (r.cy() - w / 2.0).round(), w, w), a);
    }
}

/// How long an app's call pulses (whole periods, so it ends at the steady tint) and one period.
pub const CALL_S: f32 = 8.0;
const CALL_PERIOD: f32 = 1.6;

/// The tint of an app that asks for attention: a slow pulse for a few seconds after the newest call, then steady
/// until Windows ends it (nothing is painted again and again while it waits).
pub fn attention_alpha(m: &mut Model) -> f32 {
    let Some(e) = m.calls.values().map(|t| t.elapsed().as_secs_f32()).fold(None, |a: Option<f32>, b| Some(a.map_or(b, |a| a.min(b)))) else { return 0.20 };
    if e >= CALL_S || CALM.load(std::sync::atomic::Ordering::Relaxed) {
        return 0.20;
    }
    m.fxb.keep(0.1);
    0.20 + 0.18 * (0.5 - 0.5 * (std::f32::consts::TAU * e / CALL_PERIOD).cos())
}

/// Telegram supplies a tiny raster badge and a native window title with a
/// count. Only use an unambiguous numeric title on the matching executable.
/// Never infer counts from chat names, tray hints or another window.
pub(crate) fn telegram_count(w: &rtbcore::winlist::WinInfo) -> Option<u32> {
    let exe = std::path::Path::new(&w.exe).file_name()?.to_str()?;
    if !exe.eq_ignore_ascii_case("Telegram.exe") {
        return None;
    }
    let digits = w.title.trim().strip_prefix("Telegram (")?.strip_suffix(')')?;
    if !digits.bytes().all(|x| x.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|n| *n > 0)
}

fn count_text(n: u32) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=99999 => format!("{}K", n / 1000),
        100000..=999999 => "99K+".into(),
        _ => "1M+".into(),
    }
}

/// Draw an ITaskbarList3 overlay icon badge in the lower-right corner of `ir`.
pub(crate) fn draw_overlay_badge(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, wb: &rtbcore::tray::WinBadge, ir: R, s: f32) {
    if wb.overlay_icon == 0 && wb.overlay_rgba.is_none() {
        return;
    }
    // Only replace a real red unread overlay. Muted badges and unknown
    // artwork remain as delivered by the app. DirectWrite draws at final DPI.
    if let Some(n) = m.windows.iter().find(|w| w.hwnd == wb.hwnd).and_then(telegram_count) {
        let red = wb.overlay_rgba.as_ref().is_some_and(|img| img.px.chunks_exact(4).any(|p| {
            p[3] >= 200 && p[2] > 160 && p[1] < 120 && p[0] < 140
        }));
        if red {
            let text = count_text(n);
            let size = (10.5 * s).round().min(ir.w * 0.40).max(8.0);
            let h = (size * 1.35).round();
            let w = (cv.measure(&text, size, 700) + 5.0 * s).ceil().max(h);
            let r = R::new(ir.r() + 5.0 * s - w, ir.b() + 3.0 * s - h, w, h).snap();
            cv.fill_round(r.inset(-s, -s), h / 2.0 + s, t.solid.a(0.92));
            cv.fill_round(r, h / 2.0, C::hex(0xD42636));
            cv.text(&text, r, size, 700, Align::Center, C::hex(0xFFFFFF));
            return;
        }
    }
    // Most overlays are 16px artwork. Preserve that grid at 100% and
    // give the count more room on a magnified tile without covering the logo.
    let bsz = (16.0 * s).round().clamp(12.0, (ir.w * 0.60).round().max(12.0));
    let br = R::new((ir.r() - bsz + 2.0 * s).round(), (ir.b() - bsz + 2.0 * s).round(), bsz, bsz);
    if let Some(img) = wb.overlay_rgba.as_ref() {
        let k = format!("overlay_rgba:{}:{}", wb.hwnd, wb.overlay_rev);
        if !icons.0.contains_key(&k) {
            let prefix = format!("overlay_rgba:{}:", wb.hwnd);
            icons.0.retain(|ek, _| !ek.starts_with(&prefix));
            let b = cv.make_bitmap(img.w, img.h, &img.px);
            icons.0.insert(k.clone(), b);
        }
        if let Some(Some(b)) = icons.0.get(&k) {
            cv.circle(br.cx(), br.cy(), bsz / 2.0 + 1.0, t.solid.a(0.65), true, 0.0);
            cv.bitmap(b, br, 1.0);
        }
        return;
    }
    let key = format!("overlay:{}:{}", wb.overlay_icon, wb.overlay_rev);
    if let Some(b) = icons.get(cv, m, &key, bsz as u32) {
        cv.circle(br.cx(), br.cy(), bsz / 2.0 + 1.0, t.solid.a(0.65), true, 0.0);
        cv.bitmap(&b, br, 1.0);
    }
}

/// Draw an ITaskbarList3 progress indicator inside dock tile `r`.
pub(crate) fn draw_dock_progress(cv: &Canvas, t: &Theme, wb: &rtbcore::tray::WinBadge, r: R, s: f32) {
    use rtbcore::tray::{TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_PAUSED};
    if wb.progress_state == TBPF_NOPROGRESS {
        return;
    }
    let col = if wb.progress_state & TBPF_ERROR != 0 {
        t.danger
    } else if wb.progress_state & TBPF_PAUSED != 0 {
        t.warn
    } else {
        t.ok
    };
    let frac = if wb.progress_state & TBPF_INDETERMINATE != 0 { 0.55 } else { wb.progress_val.clamp(0.06, 1.0) };
    // soft translucent progress wash across the tile + crisp bar near the bottom edge
    if cv.clip_round(r, 13.0 * s) {
        cv.fill(R::new(r.x, r.y, r.w * frac, r.h), col.a(0.16));
        cv.pop_layer();
    }
    let bw = (r.w - 10.0 * s).max(8.0);
    let bh = (3.0 * s).round().max(2.0);
    let track = R::new((r.cx() - bw / 2.0).round(), (r.b() - bh - 1.5 * s).round(), bw, bh);
    cv.fill_round(track, bh / 2.0, t.track);
    cv.fill_round(R::new(track.x, track.y, (track.w * frac).max(bh), bh), bh / 2.0, col);
}

/// An island's glass; in the full bar a flat band: no corners, and its edge only on the side toward the screen.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bar_glass(cv: &Canvas, t: &Theme, lay: &BarLayout, r: R, rad: f32, s: f32, backdrop: Option<&ID2D1Image>, blur: bool) {
    if !lay.flat {
        // (a picture of the whole screen: live, the islands' shadows are in a window of their own)
        if backdrop.is_some() {
            cv.soft_shadow(r, rad, ISL_SHADOW * s, &shades(&t.under_isl, s));
        }
        glass(cv, t, r, rad, s, backdrop, false, blur);
        return;
    }
    if let Some(img) = backdrop.filter(|_| blur) {
        cv.clip(r);
        cv.draw_image(img);
        cv.unclip();
    }
    cv.fill(r, if blur { t.glass } else { t.solid });
    cv.fill_round_vgrad_stops(r, 0.0, &inner_light(t));
    if t.liquid && blur {
        liquid_rim(cv, t, r, 0.0, s);
    }
    if lay.edge[APPS] == Edge::Top {
        cv.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), if t.dark { t.edge[1] } else { t.edge[2] });
    } else {
        cv.fill(R::new(r.x, r.y, r.w, 1.0), t.edge[0]);
    }
}

/// The soft light inside the glass, from its top edge to nothing at 45 % of its height, and the soft dark at its foot.
fn inner_light(t: &Theme) -> [(f32, C); 5] {
    [(0.0, t.sheen), (0.2, t.sheen.a(t.sheen.3 * 0.36)), (0.45, t.sheen.a(0.0)), (0.6, t.sink.a(0.0)), (1.0, t.sink)]
}

/// One clean piece of glass: the blurred screen behind it, its tint, a soft light inside from above, and an edge of
/// one pixel inside the shape that catches the light. Nothing is drawn outside it: its shadow is `soft_shadow`.
pub fn glass(cv: &Canvas, t: &Theme, r: R, rad: f32, _s: f32, backdrop: Option<&ID2D1Image>, strong: bool, blur: bool) {
    // Transparency Off: a solid surface, nothing of the screen behind
    if let Some(img) = backdrop.filter(|_| blur) {
        if cv.clip_round(r, rad) {
            cv.draw_image(img);
            cv.pop_layer();
        }
    }
    cv.fill_round(r, rad, if !blur { t.solid } else if strong { t.glass_strong } else { t.glass });
    cv.fill_round_vgrad_stops(r, rad, &inner_light(t));
    let [top, mid, low] = t.edge;
    cv.stroke_round_vgrad_stops(r, rad, &[(0.0, top), (0.5, mid), (1.0, low)], 1.0);
    if t.liquid && blur {
        liquid_rim(cv, t, r, rad, _s);
    }
}

/// Liquid Glass: the glass is thick. Light comes in at its top edge and pools under it as a soft bright band, and it
/// leaves again at the foot, where the rim lights up a second time; a second rim one pixel inside makes the edge
/// read as a rounded thickness, not a line. All of it runs along the shape, so a plate that is stretched sideways
/// (the compositor's pieces) keeps it.
pub fn liquid_rim(cv: &Canvas, t: &Theme, r: R, rad: f32, s: f32) {
    if r.w < 4.0 || r.h < 4.0 {
        return;
    }
    let clear = C(1.0, 1.0, 1.0, 0.0);
    let [top, _, low] = t.edge;
    // the inner rim
    let i = r.inset(1.0, 1.0);
    cv.stroke_round_vgrad_stops(i, (rad - 1.0).max(0.0), &[(0.0, top.a(top.3 * 0.42)), (0.16, clear), (0.8, clear), (1.0, low.a(low.3 * 0.7))], 1.0);
    // the band of light under the top edge
    let band_h = (r.h * 0.46).min(30.0 * s).max(3.0);
    let band = R::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, band_h);
    cv.fill_round_vgrad_stops(band, (rad - 1.0).max(0.0), &[(0.0, t.sheen.a(t.sheen.3 * 1.25)), (0.55, t.sheen.a(t.sheen.3 * 0.3)), (1.0, clear)]);
    // the light that leaves at the foot
    let foot_h = (r.h * 0.22).min(12.0 * s).max(2.0);
    let foot = R::new(r.x + 1.0, r.b() - 1.0 - foot_h, r.w - 2.0, foot_h);
    cv.fill_round_vgrad_stops(foot, (rad - 1.0).max(0.0), &[(0.0, clear), (1.0, low.a(low.3 * 0.32))]);
}

/// How far the shadow of a floating glass goes (its window is as much bigger on each side), and of an island.
pub const FLOAT_SHADOW: f32 = 34.0;
pub const ISL_SHADOW: f32 = 28.0;

/// A shadow's layers at the screen's scale.
pub fn shades(l: &[Shade; 2], s: f32) -> [Shade; 2] {
    l.map(|(dy, blur, a)| (dy * s, blur * s, a))
}

/// An app's icon on glass, standing on a soft shadow of its own shape. `k`: how much bigger than at rest it is.
pub fn icon_on_glass(cv: &Canvas, t: &Theme, b: &ID2D1Bitmap, r: R, s: f32, k: f32) {
    for (dy, blur, a) in shades(&t.under_icon, s * k) {
        cv.bitmap_shadow(b, r, blur, dy, a);
    }
    cv.bitmap(b, r, 1.0);
}

/// The glass of a window that floats above other windows (a panel, a menu): the same, on a soft shadow.
pub fn float_glass(cv: &Canvas, t: &Theme, r: R, rad: f32, s: f32, backdrop: Option<&ID2D1Image>, blur: bool) {
    cv.soft_shadow(r, rad, FLOAT_SHADOW * s, &shades(&t.under_page, s));
    glass(cv, t, r, rad, s, backdrop, true, blur);
}

/// Bitmaps for icons, per canvas.
pub struct IconCache(pub HashMap<String, Option<ID2D1Bitmap>>);

impl IconCache {
    pub fn get(&mut self, cv: &Canvas, m: &mut Model, key: &str, size: u32) -> Option<ID2D1Bitmap> {
        let k = format!("{size}|{key}");
        if let Some(b) = self.0.get(&k) {
            return b.clone();
        }
        let b = m.icon(key, size).and_then(|img| cv.make_bitmap(img.w, img.h, &img.px));
        // When async icon loading is active, don't permanently cache None before the worker replies
        if b.is_some() || (!key.starts_with("thumb:") && m.icon_req_tx.is_none()) {
            self.0.insert(k, b.clone());
        }
        b
    }
}

impl IconCache {
}

fn start_logo(cv: &Canvas, t: &Theme, c: R, s: f32) {
    // whole pixels: on halves all four edges are grey
    let q = (10.5 * s).round();
    let gap = (2.0 * s).round();
    let x0 = (c.cx() - q - gap / 2.0).round();
    let y0 = (c.cy() - q - gap / 2.0).round();
    let alphas = [1.0, 0.75, 0.75, 0.55];
    for i in 0..4 {
        let (dx, dy) = ((i % 2) as f32, (i / 2) as f32);
        cv.fill_round(R::new(x0 + dx * (q + gap), y0 + dy * (q + gap), q, q), 3.0 * s, t.accent.a(alphas[i]));
    }
}

fn battery_shape(cv: &Canvas, t: &Theme, x: f32, cy: f32, s: f32, pct: u32, charging: bool) {
    let (bw, bh) = (20.0 * s, 10.0 * s);
    let r = R::new(x, cy - bh / 2.0, bw, bh);
    cv.stroke_round(r, 2.5 * s, t.text.a(0.85), 1.2 * s);
    cv.fill_round(R::new(r.r() + 0.5 * s, cy - 2.5 * s, 2.0 * s, 5.0 * s), 1.0 * s, t.text.a(0.85));
    let col = if charging { t.ok } else if pct < 10 { t.danger } else if pct < 20 { t.warn } else { t.text };
    let fw = (bw - 4.0 * s) * (pct.min(100) as f32 / 100.0);
    cv.fill_round(R::new(x + 2.0 * s, cy - bh / 2.0 + 2.0 * s, fw.max(1.0), bh - 4.0 * s), 1.0 * s, col);
}

/// An island slid away: a short soft line in its handle at the screen edge says it is there.
fn handle_line(cv: &Canvas, t: &Theme, lay: &BarLayout, k: usize, s: f32) {
    let (r, rest) = (match k {
        LEFT => lay.ws_isl,
        APPS => lay.apps_isl,
        _ => lay.status_isl,
    }, lay.rest[k]);
    let c = t.text2.a(0.55);
    let (len, th) = (30.0 * s, 3.0 * s);
    // at the wall the handle lies on: left, right, or the top or bottom edge
    if r.h > r.w {
        let x = if r.x <= 1.0 { r.x + 3.0 * s } else { r.r() - 6.0 * s };
        cv.fill_round(R::new(x, rest.cy() - len / 2.0, th, len), th / 2.0, c);
    } else {
        let y = if lay.edge[k] == Edge::Top { r.y + 1.5 * s } else { r.b() - th - 1.5 * s };
        cv.fill_round(R::new(rest.cx() - 24.0 * s, y, 48.0 * s, th), th / 2.0, c);
    }
}

/// Draw one monitor's bar. `hover`: the hit under the pointer.
pub fn draw_bar(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, dock: &[DockItem], lay: &BarLayout, s: f32, backdrop: Option<&ID2D1Image>, hover: Option<Hit>) {
    let blur = m.cfg.blur;
    let rad = RAD * s;
    let hov = |h: Hit| hover == Some(h);
    // each island's window draws only its own island (all three were drawn, clipped, into every window)
    let only = m.draw_only;
    // one piece alone (motion.rs)
    let part = m.part;
    let on = |p: Part| part.is_none_or(|x| x == p);
    let on_isl = |k: usize| part.is_none_or(|x| x.island() == Some(k));
    let want = |r: R| only.is_none_or(|c| c.x < r.r() + 40.0 * s && r.x - 40.0 * s < c.r() && c.y < r.b() + 40.0 * s && r.y - 40.0 * s < c.b());
    let (left_on, apps_on, status_on) = (want(lay.ws_isl) && on_isl(LEFT), want(lay.apps_isl) && on_isl(APPS), want(lay.status_isl) && on_isl(STATUS));
    if left_on {
    // the left island (workspaces or desktops)
    if lay.handle[LEFT] {
        handle_line(cv, t, lay, LEFT, s);
    } else if lay.ws_isl.w > 0.0 && part.is_none() {
        bar_glass(cv, t, lay, lay.ws_isl, rad, s, backdrop, blur);
    }
    for (r, h) in lay.hits.iter().filter(|x| on(Part::Item(x.1))) {
        match *h {
            Hit::Desk(i) => {
                let cur = i == m.vdesk_cur;
                if cur {
                    cv.fill_round(*r, 11.0 * s, t.tile.mix(t.hover, 0.5));
                    cv.stroke_round(*r, 11.0 * s, t.tile_border, 1.0);
                } else if hov(*h) {
                    cv.fill_round(*r, 11.0 * s, t.hover);
                }
                let name = m.vdesks.get(i).cloned().unwrap_or_default();
                cv.text_mixed(&name, *r, 13.0 * s, if cur { 600 } else { 500 }, Align::Center, if cur { t.text } else { t.text2 });
            }
            Hit::DeskAdd => {
                if hov(*h) {
                    cv.fill_round(*r, 11.0 * s, t.hover);
                }
                cv.glyph(g::ADD, *r, 12.0 * s, t.text2);
            }
            Hit::Workspace(i) => {
                let cur = i == m.ws.cur;
                if cur {
                    cv.fill_round(*r, 11.0 * s, t.tile.mix(t.hover, 0.5));
                    cv.stroke_round(*r, 11.0 * s, t.tile_border, 1.0);
                } else if hov(*h) {
                    cv.fill_round(*r, 11.0 * s, t.hover);
                }
                let name = m.ws.list.get(i).map(|w| w.name.clone()).unwrap_or_default();
                cv.text(&name, *r, 13.0 * s, if cur { 600 } else { 500 }, Align::Center, if cur { t.text } else { t.text2 });
            }
            Hit::WsAdd => {
                if hov(*h) {
                    cv.fill_round(*r, 11.0 * s, t.hover);
                }
                cv.glyph(g::ADD, *r, 12.0 * s, t.text2);
            }
            _ => {}
        }
    }
    }
    if apps_on {
    // the centre island: Start, the search icon, then the apps (away: its handle at the bottom edge)
    let apps_out = !lay.handle[APPS];
    if !apps_out {
        handle_line(cv, t, lay, APPS, s);
    } else if part.is_none() {
        bar_glass(cv, t, lay, lay.apps_isl, rad, s, backdrop, blur);
    }
    // motion: the hover plate glides from tile to tile
    if let Some(gr) = m.hover_glide.filter(|_| apps_out && part.is_none()) {
        cv.fill_round(gr, 13.0 * s, t.hover);
    }
    for (r, h) in lay.hits.iter().filter(|x| on(Part::Item(x.1))) {
        match h {
            Hit::Start | Hit::Search => {
                // its page open: the plate and the accent pill an app in front has (fading in and out)
                let on = m.fxb.get(&format!("pg:{}:{}", if *h == Hit::Start { "start" } else { "search" }, m.bar_i), if m.page_on == Some(*h) { 1.0 } else { 0.0 }, 0.16);
                if on > 0.001 {
                    cv.fill_round(*r, 13.0 * s, t.accent_soft.a(t.accent_soft.3 * 0.8 * on));
                    let mw = 16.0 * s * on;
                    cv.fill_round(wall_mark(*r, lay.edge[APPS], 0.0, mw, 3.0 * s, 4.0 * s), 1.5 * s, t.accent.a(on));
                } else if hov(*h) {
                    cv.fill_round(*r, 13.0 * s, t.hover);
                }
                if *h == Hit::Start {
                    start_logo(cv, t, *r, s);
                } else {
                    cv.glyph_px(g::SEARCH, *r, 20.0 * s * (lay.tile / (TILE * s)), t.text);
                }
            }
            Hit::DockOverflow => {
                if let Some(start) = lay.overflow_start {
                    crate::overflow::draw_overflow_button(cv, t, m, dock, start, *r, lay.edge[APPS], s, hov(*h));
                }
            }
            _ => {}
        }
    }
    let av = lay.edge[APPS].vertical();
    let ai = lay.apps_isl;
    for (n, d) in [lay.lead_divider_x, lay.divider_x].into_iter().enumerate() {
        let Some(d) = d.filter(|_| on(Part::Line(n))) else { continue };
        if av {
            cv.line(ai.x + 14.0 * s, d, ai.r() - 14.0 * s, d, t.line, 1.0);
        } else {
            cv.line(d, ai.y + 14.0 * s, d, ai.b() - 14.0 * s, t.line, 1.0);
        }
    }
    let icon_px = lay.icon().round() as u32;
    let carried = m.ddrag.clone();
    for (r0, h) in &lay.hits {
        let Hit::Dock(i) = *h else { continue };
        if part.is_some_and(|p| p.dock() != Some(i)) {
            continue;
        }
        let d = &dock[i];
        // tiles slide to a new place (a drag, a window that opened or closed); the magnifier moves them itself
        let key = format!("dk:{}:{}", m.bar_i, d.key);
        // (eased relative to the island: an island that glides carries its tiles at once; along it, upright too)
        let (p0, base) = if av { (r0.y, ai.y) } else { (r0.x, ai.x) };
        let p = if part.is_some() {
            p0
        } else if lay.mag_on {
            m.fxb.snap(&key, p0 - base);
            p0
        } else {
            base + m.fxb.get(&key, p0 - base, 0.16)
        };
        let rr = if av { R::new(r0.x, p, r0.w, r0.h) } else { R::new(p, r0.y, r0.w, r0.h) };
        let r = &rr;
        // the carried app is drawn at the pointer (below)
        if carried.as_ref().is_some_and(|c| d.app_id.as_deref() == Some(c.0.as_str()) || (!d.pinned && d.key == c.0)) {
            continue;
        }
        // "Never combine" labeled window pill
        if !av && m.cfg.never_combine && !d.windows.is_empty() && r.w > lay.tile * 1.35 {
            crate::baropts::draw_labeled_tile(cv, t, m, icons, d, *r, lay.edge[APPS], icon_px, s, hov(*h));
            continue;
        }
        let plate = on(Part::Plate(i));
        if d.active && plate {
            cv.fill_round(*r, 13.0 * s, t.accent_soft.a(t.accent_soft.3 * 0.8));
        } else if !d.active && hov(*h) && m.hover_glide.is_none() && part.is_none() {
            cv.fill_round(*r, 13.0 * s, t.hover);
        }
        if d.attention && plate {
            cv.fill_round(*r, 13.0 * s, t.warn.a(attention_alpha(m)));
        }
        if plate && m.dnd_hover_dock == Some((m.bar_i, i)) {
            cv.fill_round(*r, 13.0 * s, t.accent.a(0.18));
            cv.stroke_round(*r, 13.0 * s, t.accent.a(0.85), 1.5 * s);
        }
        let badge = m.dock_badge(d).cloned();
        if let Some(wb) = badge.as_ref().filter(|_| plate) {
            draw_dock_progress(cv, t, wb, *r, s);
        }
        let ir = icon_rect(*r, lay.edge[APPS], icon_px as f32, s);
        // a pinned folder: a smaller icon with its name under it
        let ir = if d.folder { folder_icon(ir, s) } else { ir };
        let marks = on(Part::Marks(i));
        if d.folder && marks {
            folder_label(cv, t, &d.name, *r, ir, s);
        }
        if !lay.mag_on {
            let (on_icon, on_badge) = (on(Part::Icon(i)), on(Part::Badge(i)));
            let live_key = m.dock_icon_key(d);
            let bmp = icons.get(cv, m, &live_key, icon_px).or_else(|| if live_key != d.icon { icons.get(cv, m, &d.icon, icon_px) } else { None });
            match bmp {
                _ if !on_icon => {}
                Some(b) => icon_on_glass(cv, t, &b, ir, s, 1.0),
                None => {
                    cv.fill_round(ir, 7.0 * s, t.tile);
                    cv.text(&d.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(), ir, 13.0 * s, 600, Align::Center, t.text);
                }
            }
            if let Some(wb) = badge.as_ref().filter(|_| on_badge) {
                draw_overlay_badge(cv, t, m, icons, wb, ir, s);
            }
        }
        // marks at the wall side: dim dot = open, accent pill = in front, warm = asks for attention
        if !d.windows.is_empty() && marks {
            let ed = lay.edge[APPS];
            let (mw, c) = if d.active { (16.0 * s, t.accent) } else if d.attention { (16.0 * s, t.warn) } else { (5.0 * s, t.text3) };
            cv.fill_round(wall_mark(*r, ed, 0.0, mw, 3.0 * s, 4.0 * s), 1.5 * s, c);
            if d.windows.len() > 1 && !d.active {
                cv.fill_round(wall_mark(*r, ed, 5.5 * s, 3.0 * s, 3.0 * s, 4.0 * s), 1.5 * s, c);
                cv.fill_round(wall_mark(*r, ed, -5.5 * s, 3.0 * s, 3.0 * s, 4.0 * s), 1.5 * s, c);
            }
        }
    }
    // the carried app: lifted under the pointer; above the bar it fades and shows a minus (dropped there it unpins)
    // (not while a real drag carries it outside the bar: dnd.rs marks that with a pointer x that is no number)
    if let Some((id, px, off)) = carried.filter(|c| c.1.is_finite() && on(Part::Carry)) {
        let found = lay.hits.iter().find_map(|(r, h)| match h {
            Hit::Dock(i) => dock.get(*i).filter(|d| d.app_id.as_deref() == Some(id.as_str()) || (!d.pinned && d.key == id)).map(|d| (*r, d.clone())),
            _ => None,
        });
        if let Some((r, d)) = found {
            // along the island under the pointer, lifted 2 px off the wall
            let (ox, oy) = lay.edge[APPS].out();
            let rr = if av {
                let cy = within(px, ai.y + r.h / 2.0, ai.b() - r.h / 2.0);
                R::new(r.x + ox * 2.0 * s, cy - r.h / 2.0, r.w, r.h)
            } else {
                let cx = within(px, ai.x + r.w / 2.0, ai.r() - r.w / 2.0);
                R::new(cx - r.w / 2.0, r.y + oy * 2.0 * s, r.w, r.h)
            };
            let a = if off { 0.45 } else { 1.0 };
            cv.fill_round(rr, 13.0 * s, t.hover.a(t.hover.3 * 1.6 * a));
            let ir = icon_rect(rr, lay.edge[APPS], icon_px as f32, s).snap();
            if let Some(b) = icons.get(cv, m, &d.icon, icon_px) {
                cv.bitmap(&b, ir, a);
            }
            if off {
                let c = (ir.r() - 1.0 * s, ir.y + 1.0 * s);
                cv.circle(c.0, c.1, 7.0 * s, t.danger, true, 0.0);
                cv.line(c.0 - 3.5 * s, c.1, c.0 + 3.5 * s, c.1, C(1.0, 1.0, 1.0, 1.0), 1.6 * s);
            }
        }
    }
    // a file or an app carried over the bar: a mark where it lands
    if let Some(x) = m.dock_drop.filter(|_| apps_out && on(Part::Drop)) {
        let base = if av { ai.y } else { ai.x };
        let mx = if part.is_some() { x } else { base + m.fxb.get(&format!("dockdrop:{}", m.bar_i), x - base, 0.12) };
        let h = lay.tile * 0.62;
        let mark = if av { R::new(ai.cx() - h / 2.0, mx - 1.5 * s, h, 3.0 * s) } else { R::new(mx - 1.5 * s, ai.cy() - h / 2.0, 3.0 * s, h) };
        cv.fill_round(mark, 1.5 * s, t.accent);
    }
    }
    // activities
    for (i, r) in lay.acts.iter().enumerate() {
        if !want(*r) || !on(Part::Act(i)) {
            continue;
        }
        let a = &m.activities[i];
        glass(cv, t, *r, r.h / 2.0, s, backdrop, false, blur);
        use rtbcore::progress::State;
        let (fill_c, v) = match a.state {
            State::Running => (t.accent.a(0.30), a.value.unwrap_or(0.0)),
            State::Done => (t.ok.a(0.30), 1.0),
            State::Failed => (t.danger.a(0.30), 1.0),
        };
        if cv.clip_round(*r, r.h / 2.0) {
            cv.fill(R::new(r.x, r.y, r.w * v as f32, r.h), fill_c);
            cv.pop_layer();
        }
        let gl = match a.state {
            State::Done => Some((g::CHECK, t.ok)),
            State::Failed => Some((g::ERROR, t.danger)),
            State::Running => None,
        };
        let cx = r.x + 18.0 * s;
        match gl {
            Some((code, c)) => cv.glyph(code, R::new(cx - 9.0 * s, r.y, 18.0 * s, r.h), 13.0 * s, c),
            None => {
                cv.circle(cx, r.cy(), 7.0 * s, t.track, false, 2.0 * s);
                cv.ring(cx, r.cy(), 7.0 * s, a.value.unwrap_or(0.15) as f32, t.accent, 2.0 * s);
            }
        }
        cv.text(&activity_label(a), R::new(r.x + 32.0 * s, r.y, r.w - 42.0 * s, r.h), 12.0 * s, 600, Align::Left, t.text);
    }
    if !status_on {
        draw_bar_focus(cv, t, m, lay, s);
        return;
    }
    // status island
    let si = lay.status_isl;
    if lay.handle[STATUS] {
        handle_line(cv, t, lay, STATUS, s);
        return;
    }
    if part.is_none() {
        bar_glass(cv, t, lay, si, rad.min(si.w / 2.0), s, backdrop, blur);
    }
    if lay.edge[STATUS].vertical() {
        draw_status_upright(cv, t, m, icons, lay, s, hover);
        draw_bar_focus(cv, t, m, lay, s);
        return;
    }
    // the language pop grows out of the handle: what is outside it is not drawn yet
    let status_clip = lay.lang_pop && cv.clip_round(si, rad.min(si.w / 2.0));
    let sep = |x: f32| {
        if x > si.x + 4.0 * s {
            cv.line(x, si.y + 15.0 * s, x, si.b() - 15.0 * s, t.line, 1.0)
        }
    };
    for (r, h) in lay.hits.iter().filter(|x| on(Part::Item(x.1))) {
        let r = *r;
        if matches!(h, Hit::Tray | Hit::TrayPinned(_) | Hit::Sign(_) | Hit::Notifs | Hit::Meter | Hit::Lang | Hit::Quick | Hit::Clock) && hov(*h) {
            cv.fill_round(r, 12.0 * s, t.hover);
        }
        if *h == Hit::QSettings {
            // its page open: the accent plate and pill Start has (fading in and out)
            let on = m.fxb.get(&format!("pg:gear:{}", m.bar_i), if m.page_on == Some(Hit::QSettings) { 1.0 } else { 0.0 }, 0.16);
            if on > 0.001 {
                cv.fill_round(r, 12.0 * s, t.accent_soft.a(t.accent_soft.3 * 0.8 * on));
                let mw = 12.0 * s * on;
                cv.fill_round(R::new(r.cx() - mw / 2.0, r.b() - 4.0 * s, mw, 2.5 * s), 1.25 * s, t.accent.a(on));
            } else if hov(*h) {
                cv.fill_round(r, 12.0 * s, t.hover);
            }
            cv.glyph_px(g::SETTINGS, r, 16.0 * s, t.text);
            continue;
        }
        match h {
            Hit::Tray => {
                cv.glyph_px(g::CHEVRON_UP, r, 12.0 * s, t.text2);
                if tray_end(m) == *h {
                    sep(r.r() + 3.5 * s);
                }
            }
            Hit::TrayPinned(idx) => {
                if let Some(ic) = m.tray.get(*idx).cloned() {
                    draw_tray_icon_bitmap(cv, m, icons, &ic, r, (16.0 * s).round(), 0.0);
                }
                if tray_end(m) == *h {
                    sep(r.r() + 3.5 * s);
                }
            }
            Hit::Sign(k) => {
                crate::signs::draw(cv, t, m, *k, r, s);
                if tray_end(m) == *h {
                    sep(r.r() + 3.5 * s);
                }
            }
            Hit::Notifs => crate::signs::draw_unread(cv, t, m, r, s),
            Hit::Meter => {
                let mut x = r.x + 8.0 * s;
                let mt = &m.meter;
                if m.cfg.meter {
                    cv.text(&format!("↓ {}", rtbcore::meter::rate(mt.down)), R::new(x, r.cy() - 15.0 * s, NET_W * s, 15.0 * s), 12.0 * s, 500, Align::Left, t.text);
                    cv.text(&format!("↑ {}", rtbcore::meter::rate(mt.up)), R::new(x, r.cy(), NET_W * s, 15.0 * s), 12.0 * s, 500, Align::Left, t.text.a(0.82));
                    x += NET_W * s;
                }
                // each stat: its name, its value and a short bar, so nothing on the bar is a guess
                for (on, name, v, c) in [(m.cfg.meter_cpu, "CPU", Some(mt.cpu), t.accent), (m.cfg.meter_ram, "RAM", Some(mt.ram), t.mem), (m.cfg.meter_gpu, "GPU", mt.gpu, t.warn)] {
                    if !on {
                        continue;
                    }
                    let cw = STAT_W * s;
                    cv.text(name, R::new(x, r.cy() - 15.0 * s, cw, 12.0 * s), 10.0 * s, 600, Align::Left, t.text2);
                    let val = v.map(|v| format!("{:.0}%", v)).unwrap_or_else(|| "–".into());
                    cv.text(&val, R::new(x, r.cy() - 3.0 * s, cw, 13.0 * s), 12.0 * s, 600, Align::Left, t.text);
                    let rb = R::new(x, r.cy() + 11.0 * s, cw - 8.0 * s, 3.0 * s);
                    cv.fill_round(rb, 1.5 * s, t.track);
                    cv.fill_round(R::new(rb.x, rb.y, rb.w * (v.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0), rb.h), 1.5 * s, c);
                    x += cw;
                }
                sep(r.r() + 3.5 * s);
            }
            Hit::Lang => {
                let draw_mark = |mark: &str, dy: f32, a: f32| {
                    let rr = R::new(r.x, r.y + dy, r.w, r.h);
                    if mark == "ENG" {
                        cv.text(mark, rr, 11.0 * s, 600, Align::Center, t.text.a(a));
                    } else {
                        cv.text_mixed(mark, rr, 14.0 * s, 500, Align::Center, t.text.a(a));
                    }
                };
                let mark = if m.status.kb_mark.is_empty() { "ENG".to_string() } else { m.status.kb_mark.clone() };
                // a change: the old mark slides up and fades, the new one rises in (180 ms)
                match &m.kb_anim {
                    Some((old, t0)) if t0.elapsed().as_secs_f32() < 0.18 * crate::model::ANIM => {
                        let k = t0.elapsed().as_secs_f32() / (0.18 * crate::model::ANIM);
                        let e = 1.0 - (1.0 - k).powi(3);
                        let d = 10.0 * s;
                        cv.clip(r);
                        draw_mark(old, -d * e, 1.0 - e);
                        draw_mark(&mark, d * (1.0 - e), e);
                        cv.unclip();
                    }
                    _ => draw_mark(&mark, 0.0, 1.0),
                }
                sep(r.r() + 3.5 * s);
            }
            Hit::Quick => {
                let st = &m.status;
                let mut x = r.x + 10.0 * s;
                let cy = r.cy();
                let gbox = |x: f32| R::new(x, cy - 10.0 * s, 16.0 * s, 20.0 * s);
                let net = if !st.wifi_ssid.is_empty() { g::WIFI[((st.wifi_signal as usize) * 4 / 101).min(3)] } else if st.online { g::ETHERNET } else { g::GLOBE };
                let net_c = if st.online || !st.wifi_ssid.is_empty() { t.text } else { t.text3 };
                // a VPN or the proxy is on: a small shield in the icon's own colour at its lower right corner, the
                // icon cut away under it, like Windows (Sajjad 2026-11-29: not a big green circle)
                let vpn = st.proxy_on || st.vpns.iter().any(|v| v.connected) || st.ras_vpns.iter().any(|v| v.connected);
                let vk = m.fxb.get(&format!("vpnmark:{}", m.bar_i), if vpn { 1.0 } else { 0.0 }, 0.2);
                let gb = gbox(x);
                if vk > 0.01 {
                    let sh = (9.0 * s * (0.7 + 0.3 * vk)).round();
                    let (sx, sy) = ((gb.r() + 2.0 * s - sh).round(), (gb.b() - 2.0 * s - sh).round());
                    // the icon everywhere but the shield's corner (a gap of 1 px round it)
                    let cut = (sx - 1.0 * s, sy - 1.0 * s);
                    cv.clip(R::new(gb.x - 4.0 * s, gb.y - 4.0 * s, cut.0 - (gb.x - 4.0 * s), gb.h + 8.0 * s));
                    cv.glyph_px(net, gb, 16.0 * s, net_c);
                    cv.unclip();
                    cv.clip(R::new(cut.0, gb.y - 4.0 * s, gb.r() + 8.0 * s - cut.0, cut.1 - (gb.y - 4.0 * s)));
                    cv.glyph_px(net, gb, 16.0 * s, net_c);
                    cv.unclip();
                    cv.glyph(g::SHIELD, R::new(sx, sy, sh, sh), sh * 0.95, net_c.a(vk));
                } else {
                    cv.glyph_px(net, gb, 16.0 * s, net_c);
                }
                x += 28.0 * s;
                let vg = if st.muted { g::MUTE } else { g::VOL[((st.volume as usize) * 4 / 101).min(3)] };
                cv.glyph_px(vg, gbox(x), 16.0 * s, t.text);
                x += 28.0 * s;
                if st.battery.present {
                    battery_shape(cv, t, x, cy, s, st.battery.percent, st.battery.charging);
                    cv.text(&format!("{}%", st.battery.percent), R::new(x + 25.0 * s, cy - 9.0 * s, 34.0 * s, 18.0 * s), 12.0 * s, 500, Align::Left, t.text);
                }
                sep(r.r() + 3.5 * s);
            }
            Hit::Clock => {
                let (l1, l2) = clock_lines(m, false);
                let dnd_on = crate::signs::dnd_shown(m);
                let dk = m.fxb.get(&format!("dndbar:{}", m.bar_i), if dnd_on { 1.0 } else { 0.0 }, 0.18);
                let right_pad = 10.0 * s + if dnd_on { 20.0 * s } else { 0.0 };
                cv.text_mixed(&l1, R::new(r.x, r.cy() - 16.0 * s, r.w - right_pad, 16.0 * s), 13.0 * s, 600, Align::Right, t.text);
                // second line: the Persian date, 1405/09/07
                cv.text_mixed(&l2, R::new(r.x, r.cy() + 1.0 * s, r.w - right_pad, 15.0 * s), 12.0 * s, 500, Align::Right, t.text.a(0.82));
                if dk > 0.01 {
                    cv.glyph(0xE708, R::new(r.r() - 24.0 * s, r.cy() - 8.0 * s, 16.0 * s, 16.0 * s), 12.0 * s, t.accent.a(dk));
                }
            }
            Hit::ShowDesktop => {
                crate::showdesk::draw_strip(cv, t, r, false, hov(*h), lay.flat, s);
            }
            _ => {}
        }
    }
    if status_clip {
        cv.pop_layer();
    }
    draw_bar_focus(cv, t, m, lay, s);
}

fn draw_bar_focus(cv: &Canvas, t: &Theme, m: &mut Model, lay: &BarLayout, s: f32) {
    let Some((bi, fh)) = m.bar_focus else { return };
    if bi != m.bar_i || m.part.is_some_and(|p| p != Part::Focus) {
        return;
    }
    let Some((r, _)) = lay.hits.iter().find(|(_, hh)| *hh == fh) else { return };
    if let Some(only) = m.draw_only {
        if !(only.x < r.r() + 4.0 * s && r.x - 4.0 * s < only.r() && only.y < r.b() + 4.0 * s && r.y - 4.0 * s < only.b()) {
            return;
        }
    }
    let key = format!("kbb:{}", m.bar_i);
    if m.bar_focus_snap {
        crate::kbnav::snap_focus_ring(&mut m.fxb, &key, *r);
        m.bar_focus_snap = false;
    }
    crate::kbnav::draw_focus_ring(cv, t, &mut m.fxb, &key, *r, 12.0 * s, s);
}

/// The last item of the status island's tray part (a line comes after it).
fn tray_end(m: &Model) -> Hit {
    crate::signs::shown(m).last().map(|k| Hit::Sign(*k)).or_else(|| m.pinned_tray_indices().last().map(|i| Hit::TrayPinned(*i))).unwrap_or(Hit::Tray)
}

/// The status island standing upright at the left or right screen edge: the same items top to bottom, each
/// short enough for the island's width (the clock in two short lines: the time, then month/day).
fn draw_status_upright(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, lay: &BarLayout, s: f32, hover: Option<Hit>) {
    let si = lay.status_isl;
    let hov = |h: Hit| hover == Some(h);
    // a line across the island between two cells
    let sep = |y: f32| cv.line(si.x + 15.0 * s, y, si.r() - 15.0 * s, y, t.line, 1.0);
    for (r, h) in &lay.hits {
        let r = *r;
        if hit_island(h) != Some(STATUS) || m.part.is_some_and(|p| p != Part::Item(*h)) {
            continue;
        }
        let gap_after = r.b() + 2.5 * s;
        let plate = |on: bool| {
            if on {
                cv.fill_round(r, 12.0 * s, t.hover);
            }
        };
        match h {
            Hit::QSettings => {
                let on = m.fxb.get(&format!("pg:gear:{}", m.bar_i), if m.page_on == Some(Hit::QSettings) { 1.0 } else { 0.0 }, 0.16);
                if on > 0.001 {
                    cv.fill_round(r, 12.0 * s, t.accent_soft.a(t.accent_soft.3 * 0.8 * on));
                    let mw = 12.0 * s * on;
                    cv.fill_round(wall_mark(r, lay.edge[STATUS], 0.0, mw, 2.5 * s, 3.0 * s), 1.25 * s, t.accent.a(on));
                } else {
                    plate(hov(*h));
                }
                cv.glyph_px(g::SETTINGS, r, 16.0 * s, t.text);
            }
            Hit::Tray => {
                plate(hov(*h));
                cv.glyph_px(g::CHEVRON_UP, r, 12.0 * s, t.text2);
                if tray_end(m) == *h {
                    sep(gap_after);
                }
            }
            Hit::TrayPinned(idx) => {
                plate(hov(*h));
                if let Some(ic) = m.tray.get(*idx).cloned() {
                    draw_tray_icon_bitmap(cv, m, icons, &ic, r, (16.0 * s).round(), 0.0);
                }
                if tray_end(m) == *h {
                    sep(gap_after);
                }
            }
            Hit::Sign(k) => {
                plate(hov(*h));
                crate::signs::draw(cv, t, m, *k, r, s);
                if tray_end(m) == *h {
                    sep(gap_after);
                }
            }
            Hit::Notifs => {
                plate(hov(*h));
                crate::signs::draw_unread(cv, t, m, r, s);
            }
            Hit::Meter => {
                plate(hov(*h));
                let mt = &m.meter;
                let mut y = r.y;
                if m.cfg.meter {
                    let line = |dy: f32, txt: String, c: C| cv.text(&txt, R::new(r.x, y + dy, r.w, 14.0 * s), 10.0 * s, 600, Align::Center, c);
                    line(2.0 * s, format!("↓{}", rate_short(mt.down)), t.text);
                    line(16.0 * s, format!("↑{}", rate_short(mt.up)), t.text2);
                    y += 32.0 * s;
                }
                for (on, name, v, c) in [(m.cfg.meter_cpu, "CPU", Some(mt.cpu), t.accent), (m.cfg.meter_ram, "RAM", Some(mt.ram), t.mem), (m.cfg.meter_gpu, "GPU", mt.gpu, t.warn)] {
                    if !on {
                        continue;
                    }
                    let val = v.map(|v| format!("{:.0}%", v)).unwrap_or_else(|| "–".into());
                    cv.text(name, R::new(r.x, y + 1.0 * s, r.w, 11.0 * s), 9.0 * s, 600, Align::Center, t.text2);
                    cv.text(&val, R::new(r.x, y + 11.0 * s, r.w, 13.0 * s), 11.0 * s, 600, Align::Center, t.text);
                    let rb = R::new(r.cx() - 13.0 * s, y + 26.0 * s, 26.0 * s, 3.0 * s);
                    cv.fill_round(rb, 1.5 * s, t.track);
                    cv.fill_round(R::new(rb.x, rb.y, rb.w * (v.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0), rb.h), 1.5 * s, c);
                    y += 34.0 * s;
                }
                sep(gap_after);
            }
            Hit::Lang => {
                plate(hov(*h));
                let mark = if m.status.kb_mark.is_empty() { "ENG".to_string() } else { m.status.kb_mark.clone() };
                if mark == "ENG" {
                    cv.text(&mark, r, 11.0 * s, 600, Align::Center, t.text);
                } else {
                    cv.text_mixed(&mark, r, 14.0 * s, 500, Align::Center, t.text);
                }
                sep(gap_after);
            }
            Hit::Quick => {
                plate(hov(*h));
                let st = &m.status;
                let row = |k: f32| R::new(r.cx() - 8.0 * s, r.y + 3.0 * s + k * 26.0 * s + 3.0 * s, 16.0 * s, 20.0 * s);
                let net = if !st.wifi_ssid.is_empty() { g::WIFI[((st.wifi_signal as usize) * 4 / 101).min(3)] } else if st.online { g::ETHERNET } else { g::GLOBE };
                let net_c = if st.online || !st.wifi_ssid.is_empty() { t.text } else { t.text3 };
                cv.glyph_px(net, row(0.0), 16.0 * s, net_c);
                // a VPN or the proxy: the small shield at the network icon's corner
                if st.proxy_on || st.vpns.iter().any(|v| v.connected) || st.ras_vpns.iter().any(|v| v.connected) {
                    let gb = row(0.0);
                    let sh = (9.0 * s).round();
                    cv.glyph(g::SHIELD, R::new((gb.r() + 4.0 * s - sh).round(), (gb.b() - 1.0 * s - sh).round(), sh, sh), sh * 0.95, net_c);
                }
                let vg = if st.muted { g::MUTE } else { g::VOL[((st.volume as usize) * 4 / 101).min(3)] };
                cv.glyph_px(vg, row(1.0), 16.0 * s, t.text);
                if st.battery.present {
                    let by = r.y + 3.0 * s + 2.0 * 26.0 * s + 3.0 * s;
                    battery_shape(cv, t, r.cx() - 11.0 * s, by + 5.0 * s, s, st.battery.percent, st.battery.charging);
                    cv.text(&format!("{}%", st.battery.percent), R::new(r.x, by + 12.0 * s, r.w, 13.0 * s), 10.0 * s, 500, Align::Center, t.text2);
                }
                sep(gap_after);
            }
            Hit::Clock => {
                plate(hov(*h));
                let (l1, l2) = clock_lines(m, true);
                // Do not disturb: the time in the accent colour (no room for the moon)
                let dk = m.fxb.get(&format!("dndbar:{}", m.bar_i), if crate::signs::dnd_shown(m) { 1.0 } else { 0.0 }, 0.18);
                cv.text_mixed(&l1, R::new(r.x, r.cy() - 16.0 * s, r.w, 16.0 * s), 12.5 * s, 600, Align::Center, t.text.mix(t.accent, dk));
                cv.text_mixed(&month_day(&l2), R::new(r.x, r.cy() + 1.0 * s, r.w, 14.0 * s), 11.0 * s, 400, Align::Center, t.text2);
                if m.cfg.show_desktop {
                    sep(gap_after);
                }
            }
            Hit::ShowDesktop => {
                crate::showdesk::draw_strip(cv, t, r, true, hov(*h), lay.flat, s);
            }
            _ => {}
        }
    }
}

pub const POWER: [(&str, u32, &str); 5] = [("Lock", g::LOCK, "lock"), ("Sleep", g::SLEEP, "sleep"), ("Restart", g::RESTART, "restart"), ("Shut down", g::POWER, "shutdown"), ("Sign out", g::SIGNOUT, "signout")];

/// The inside of a one-line text box (a real EDIT-like box, field.rs) in `view`: the text scrolled so the caret stays in
/// sight, the selection behind it, and the caret while the box has the keys (`caret` = the blink is on). A press, drag
/// or double-click waiting in `ptr` lands on the character under it here, where the text is measured. A secret box
/// shows one bullet per UTF-16 unit, so caret, selection and clicks are the same numbers on the bullets.
#[allow(clippy::too_many_arguments)]
pub fn field_body(cv: &Canvas, t: &Theme, fld: &mut crate::field::Field, ptr: Option<(f32, bool, u8)>, view: R, size: f32, weight: u32, c: C, secret: bool, focused: bool, caret: f32, s: f32) {
    let shown = if secret { fld.masked() } else { fld.text.clone() };
    // Persian text reads right to left: while it fits it sits at the box's right side (the layout is never mirrored)
    let rtl = !secret && is_rtl_text(&shown);
    let start_x = |tw: f32, scroll: f32| if tw <= view.w { if rtl { view.r() - tw } else { view.x } } else { view.x - scroll };
    if let Some((px, shift, kind)) = ptr.filter(|_| focused) {
        let (tw, _) = cv.field_caret(&shown, size, weight, 0, false);
        let (i, lead) = cv.field_index(&shown, size, weight, px - start_x(tw, fld.scroll));
        match kind {
            0 => fld.click(i, shift, lead),
            1 => fld.drag(i, lead),
            _ => {
                fld.click(i, false, lead);
                fld.double_click(false);
            }
        }
    }
    let (tw, cx) = cv.field_caret(&shown, size, weight, fld.caret, fld.lead);
    if focused {
        fld.scroll = if tw <= view.w { 0.0 } else { fld.scroll_for(cx, tw, view.w) };
    }
    let x0 = start_x(tw, fld.scroll);
    let sel = if focused { fld.sel_range() } else { (0, 0) };
    cv.field_text(&shown, x0, view, size, weight, c, sel, t.accent.a(if t.dark { 0.42 } else { 0.30 }));
    if focused && caret > 0.01 {
        let x = within(x0 + cx, view.x - 1.0, view.r() + 1.0).round();
        let h = (size * 1.3).round();
        cv.fill(R::new(x, (view.cy() - h / 2.0).round(), (1.0 * s).round().max(1.0), h), t.accent.a(caret));
    }
}

/// The text of a page's text box `which` in `view`: the box being typed in (caret, selection), or what is stored
/// (`stored`, already masked for a secret), or the dim placeholder.
#[allow(clippy::too_many_arguments)]
pub fn edit_text(cv: &Canvas, t: &Theme, m: &mut Model, which: EditField, view: R, size: f32, stored: &str, placeholder: &str, s: f32) {
    let focused = matches!(&m.edit, Some((f, _)) if *f == which);
    let ptr = if focused { m.fptr.take() } else { None };
    let caret = m.caret_k();
    match m.edit.as_mut() {
        Some((f, fld)) if *f == which => {
            if fld.text.is_empty() {
                cv.text(placeholder, view, size, 400, Align::Left, t.text3);
            }
            field_body(cv, t, fld, ptr, view, size, 400, t.text, which.secret(), true, caret, s);
        }
        _ => {
            if stored.is_empty() {
                cv.text(placeholder, view, size, 400, Align::Left, t.text3);
            } else {
                cv.text(stored, view, size, 400, if is_rtl_text(stored) { Align::Right } else { Align::Left }, t.text);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// quick panel

pub struct Tile {
    /// the page its arrow opens
    pub page: Option<QPage>,
    pub name: &'static str,
    pub glyph: u32,
    pub on: bool,
    pub detail: String,
    pub link: bool,
    pub enabled: bool,
}

pub fn quick_tiles(m: &Model) -> Vec<Tile> {
    let st = &m.status;
    let q = &st.quick;
    let v2 = st.vpns.iter().find(|v| v.id == "v2rayn");
    let onoff = |b: bool| if b { "On".to_string() } else { "Off".to_string() };
    let mut v = vec![
        Tile { page: Some(QPage::Wifi), name: "Wi-Fi", glyph: g::WIFI[3], on: st.wifi_radio == Some(true), detail: if st.wifi_radio == Some(true) { if st.wifi_ssid.is_empty() { "Not connected".into() } else { st.wifi_ssid.clone() } } else { "Off".into() }, link: false, enabled: st.wifi_radio.is_some() },
        Tile { page: Some(QPage::Bt), name: "Bluetooth", glyph: g::BLUETOOTH, on: st.bt_radio == Some(true), detail: onoff(st.bt_radio == Some(true)), link: false, enabled: st.bt_radio.is_some() },
    ];
    if let Some(a) = q.airplane {
        v.push(Tile { page: None, name: "Airplane mode", glyph: 0xE709, on: a, detail: onoff(a), link: false, enabled: true });
    }
    if let Some(e) = q.energy_saver {
        v.push(Tile { page: None, name: "Energy saver", glyph: 0xEBB5, on: e, detail: onoff(e), link: !st.battery.present, enabled: true });
    }
    v.push(Tile { page: Some(QPage::A11y), name: "Accessibility", glyph: 0xE776, on: false, detail: "Magnifier, Narrator…".into(), link: false, enabled: true });
    if let Some(h) = q.hotspot {
        v.push(Tile { page: None, name: "Mobile hotspot", glyph: 0xE704, on: h, detail: onoff(h), link: false, enabled: true });
    }
    v.push(Tile { page: None, name: "Night light", glyph: g::MOON, on: q.night_light == Some(true), detail: q.night_light.map(onoff).unwrap_or_else(|| "Settings".into()), link: q.night_light.is_none(), enabled: true });
    if let Some(dnd) = st.dnd {
        v.push(Tile { page: None, name: "Do not disturb", glyph: 0xE708, on: dnd, detail: onoff(dnd), link: false, enabled: true });
    }
    if !st.ras_vpns.is_empty() {
        let conn = st.ras_vpns.iter().find(|p| p.connected);
        let detail = conn.map(|p| p.name.clone()).unwrap_or_else(|| if st.ras_vpns.len() == 1 { st.ras_vpns[0].name.clone() } else { format!("{} profiles", st.ras_vpns.len()) });
        v.push(Tile { page: Some(QPage::Vpn), name: "VPN", glyph: g::VPN, on: conn.is_some(), detail, link: false, enabled: true });
    }
    v.push(Tile { page: Some(QPage::Project), name: "Project", glyph: 0xEBC6, on: false, detail: match m.qdata.project.as_deref() { Some("duplicate") => "Duplicate".into(), Some("extend") => "Extend".into(), Some("second") => "Second screen".into(), _ => "PC screen only".into() }, link: false, enabled: true });
    v.push(Tile { page: None, name: "Cast", glyph: 0xEC15, on: false, detail: "Wireless display".into(), link: true, enabled: true });
    v.push(Tile { page: None, name: "Dark mode", glyph: g::COLOR, on: st.dark, detail: onoff(st.dark), link: false, enabled: true });
    v.push(Tile { page: None, name: "Proxy", glyph: g::SHIELD, on: st.proxy_on, detail: if st.proxy_on { format!("v2rayN · {}", st.proxy_server) } else { "Off".into() }, link: false, enabled: v2.is_some_and(|v| v.installed_running) || !st.proxy_server.is_empty() });
    // one tile for each VPN app on this PC (Windscribe, OpenVPN, WireGuard, WARP, Proton VPN, NordVPN), on or off
    // as the app itself is (read every few seconds); while one switches it shows it moving (draw_qtile)
    for w in st.vpns.iter().filter(|v| v.id != "v2rayn") {
        let busy = crate::model::vpn_busy(w.name);
        let failed = crate::model::VPN_FAILED.lock().ok().and_then(|f| *f).filter(|f| f.0 == w.name);
        // a failed switch that later went through anyway: the mark goes
        if let Some((_, want)) = failed.filter(|f| busy.is_none() && w.connected == f.1) {
            let _ = want;
            if let Ok(mut f) = crate::model::VPN_FAILED.lock() {
                *f = None;
            }
        }
        let on = busy.map(|b| b.0).unwrap_or(w.connected);
        let detail = match busy {
            Some((true, _)) => "Connecting…".into(),
            Some((false, _)) => "Disconnecting…".into(),
            None if failed.is_some_and(|f| w.connected != f.1) => "Couldn't switch".into(),
            None if w.connected => if w.detail.is_empty() || w.id == "windscribe" { "Connected".into() } else { w.detail.clone() },
            None if !w.can_switch => "Open app".into(),
            None => "Off".into(),
        };
        v.push(Tile { page: None, name: w.name, glyph: g::VPN, on, detail, link: !w.can_switch, enabled: true });
    }
    // the user's order (Sajjad 2026-11-28: tiles moved by dragging, the ones used most on the first page)
    let ord = quick_order(&m.cfg.quick_order);
    v.sort_by_key(|t| ord.iter().position(|n| n == t.name).unwrap_or(usize::MAX));
    v
}

/// Height of the quick panel's background row.
pub const BG_ROW: f32 = 66.0;
pub const FIT_NAMES: [&str; 6] = ["Center", "Tile", "Stretch", "Fit", "Fill", "Span"];

/// The two thumbnail sizes the bar loads (pixels wide): small (rows, recent tiles) and the Background page's preview.
pub fn thumb_px(big: bool, s: f32) -> u32 {
    (if big { (crate::qpages::PAGE_W - 28.0) * s } else { 64.0 * s }).round() as u32
}

/// A wallpaper thumbnail filling `r` (cut to its shape), from one of the two loaded sizes.
fn wall_thumb(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, path: &str, r: R, rad: f32, s: f32) {
    cv.fill_round(r, rad, t.tile);
    if !path.is_empty() {
        let n = thumb_px(r.w > 100.0 * s, s);
        if let Some(b) = icons.get(cv, m, &format!("thumb:{path}"), n) {
            if cv.clip_round(r, rad) {
                // the thumbnail is 16:10: cover the frame, centred
                let (w, h) = if r.w / r.h > 1.6 { (r.w, r.w / 1.6) } else { (r.h * 1.6, r.h) };
                cv.bitmap(&b, R::new(r.cx() - w / 2.0, r.cy() - h / 2.0, w, h), 1.0);
                cv.pop_layer();
            }
        }
    }
    cv.stroke_round(r, rad, t.tile_border, 1.0);
}

/// The quick panel's background row (Sajjad 2026-11-28: one row, the options on their own page): the picture now,
/// what it is, and the way to the Background page.
#[allow(clippy::too_many_arguments)]
fn draw_bg_row(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, ix: f32, iw: f32, y0: f32, hits: &mut Vec<(R, Hit)>, s: f32) -> f32 {
    let bg = m.status.background.clone();
    let r = R::new(ix, (y0 + 6.0 * s).round(), iw, (54.0 * s).round());
    let hk = m.fx.get("qbg", if m.hover == Some(Hit::QBgOpen) || m.pressed == Some(Hit::QBgOpen) { 1.0 } else { 0.0 }, 0.12);
    cv.fill_round(r, 14.0 * s, t.tile);
    if hk > 0.001 {
        cv.fill_round(r, 14.0 * s, t.hover.a(t.hover.3 * hk));
    }
    cv.stroke_round(r, 14.0 * s, t.tile_border, 1.0);
    let th = R::new(r.x + 8.0 * s, r.y + 8.0 * s, (60.0 * s).round(), r.h - 16.0 * s).snap();
    wall_thumb(cv, t, m, icons, &bg.current, th, 8.0 * s, s);
    let tx = th.r() + 12.0 * s;
    let tw = r.r() - tx - 34.0 * s;
    cv.text("Background", R::new(tx, r.y + 9.0 * s, tw, 19.0 * s), 13.0 * s, 600, Align::Left, t.text);
    let detail = if bg.slideshow {
        let f = std::path::Path::new(&bg.folder).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        if f.is_empty() { "Slideshow".to_string() } else { format!("Slideshow · {f}") }
    } else {
        format!("Picture · {}", FIT_NAMES.get(bg.position as usize).copied().unwrap_or("Fill"))
    };
    cv.text_mixed(&detail, R::new(tx, r.y + 28.0 * s, tw, 17.0 * s), 11.5 * s, 400, Align::Left, t.text2);
    cv.glyph(g::CHEVRON_RIGHT, R::new(r.r() - 30.0 * s, r.y, 22.0 * s, r.h), 10.0 * s, t.text2);
    hits.push((r, Hit::QBgOpen));
    y0 + BG_ROW * s
}

/// The fit choices in the page's order: (label, Windows' position code).
const FIT_ORDER: [(&str, u8); 6] = [("Fill", 4), ("Fit", 3), ("Stretch", 2), ("Span", 5), ("Center", 0), ("Tile", 1)];

const BG_INTERVALS: [(&str, u32); 6] = [
    ("1m", 60_000), ("10m", 600_000), ("30m", 1_800_000),
    ("1h", 3_600_000), ("6h", 21_600_000), ("1d", 86_400_000),
];

fn bg_interval_index(ms: u32) -> Option<usize> {
    // Allow 5% drift without labelling a custom interval as a preset.
    BG_INTERVALS.iter().position(|&(_, preset)| ms.abs_diff(preset) <= preset / 20)
}

const BG_MODE_H: f32 = 30.0;
const BG_BODY_TOP: f32 = 3.0 + BG_MODE_H + 5.0;
const BG_GAP: f32 = 6.0;
const BG_EVERY_H: f32 = 28.0;
const BG_FIT_H: f32 = 30.0;
const BG_FIT_BLOCK: f32 = 20.0 + BG_FIT_H + 4.0;

/// All recent pictures, then Browse and AI, four to a row.
const BG_COLS: usize = 4;

fn bg_cells(pics: &[String]) -> usize {
    pics.len() + 2
}

fn bg_thumb(iw: f32, s: f32) -> (f32, f32) {
    let tw = (iw - (BG_COLS - 1) as f32 * BG_GAP * s) / BG_COLS as f32;
    (tw, (tw * 0.625).round())
}

/// The Slideshow body: a heading row (with Next and Browse), then the recent folders, or one card that asks for one.
const SLIDE_HEAD: f32 = 30.0;
const SLIDE_ROW: f32 = 34.0;
const SLIDE_GAP: f32 = 4.0;
const SLIDE_EMPTY: f32 = 60.0;
/// Segoe Fluent Icons "FolderOpen"
const GLYPH_FOLDER_OPEN: u32 = 0xE838;

/// Snap only when painting so rounding errors do not accumulate across rows.
fn bg_slide_card(i: usize, empty: bool, s: f32) -> (f32, f32) {
    let h = if empty { SLIDE_EMPTY } else { SLIDE_ROW };
    ((SLIDE_HEAD + i as f32 * (h + SLIDE_GAP)) * s, h * s)
}

fn bg_slide_h(n: usize, s: f32) -> f32 {
    let (top, h) = bg_slide_card(n.saturating_sub(1), n == 0, s);
    top + h
}

/// Height of the Picture body: the heading and the grid of recent pictures.
fn bg_pics_h(pics: &[String], iw: f32, s: f32) -> f32 {
    let rows = bg_cells(pics).div_ceil(BG_COLS) as f32;
    22.0 * s + rows * bg_thumb(iw, s).1 + (rows - 1.0) * BG_GAP * s
}

/// Height of the Background page's body (`iw` in pixels).
pub fn bg_page_h(m: &Model, iw: f32, s: f32) -> f32 {
    let body = if m.bg_showing_slideshow() {
        bg_slide_h(m.bg_display_folders().len(), s) + (BG_GAP + BG_EVERY_H) * s
    } else {
        bg_pics_h(&m.cfg.recent_wallpapers(&m.status.background), iw, s)
    };
    (BG_BODY_TOP + BG_GAP + BG_FIT_BLOCK) * s + body
}

/// A folder's name, and the ways to say where it lies from the longest to the shortest ("C:\Users\Me\Pictures",
/// "C:\…\Me\Pictures", "C:\…\Pictures"); none for a drive's root.
fn folder_parts(path: &str) -> (String, Vec<String>) {
    let p = path.trim().trim_end_matches(['\\', '/']);
    let (parent, name) = match p.rfind(['\\', '/']) {
        Some(i) => (&p[..i], &p[i + 1..]),
        None => ("", p),
    };
    let name = if name.is_empty() { path.trim().to_string() } else { name.to_string() };
    let parts: Vec<&str> = parent.split(['\\', '/']).filter(|x| !x.is_empty()).collect();
    let mut v = vec![];
    if !parts.is_empty() {
        v.push(if parts.len() == 1 && !parent.starts_with("\\\\") { format!("{}\\", parts[0]) } else { parent.to_string() });
    }
    for from in 2..parts.len() {
        v.push(format!("{}\\\u{2026}\\{}", parts[0], parts[from..].join("\\")));
    }
    (name, v)
}

/// A small pill button of the Background page (glyph and word): its width for `label`.
fn bg_pill_w(cv: &Canvas, label: &str, s: f32) -> f32 {
    (10.0 * s + 12.0 * s + 6.0 * s + cv.measure(label, 11.5 * s, 600) + 12.0 * s).ceil()
}

#[allow(clippy::too_many_arguments)]
fn bg_pill(cv: &Canvas, t: &Theme, m: &mut Model, r: R, glyph: u32, label: &str, hit: Hit, key: &str, hits: &mut Vec<(R, Hit)>, s: f32) {
    let hk = m.fx.get(key, if m.hover == Some(hit) || m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.12);
    let pk = m.fx.get(&format!("{key}:p"), if m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.08);
    let rr = r.inset(1.0 * s * pk, 0.5 * s * pk);
    let rad = rr.h / 2.0;
    cv.fill_round(rr, rad, t.field);
    if hk > 0.001 {
        cv.fill_round(rr, rad, t.hover.a(t.hover.3 * hk));
    }
    cv.stroke_round(rr, rad, t.field_border.mix(t.accent, 0.35 * hk), 1.0);
    let fg = t.text.mix(t.accent, 0.25 * hk);
    cv.glyph(glyph, R::new(rr.x + 10.0 * s, rr.y, 12.0 * s, rr.h), 11.0 * s, fg);
    cv.text(label, R::new(rr.x + 28.0 * s, rr.y, rr.w - 30.0 * s, rr.h), 11.5 * s, 600, Align::Left, fg);
    hits.push((r, hit));
}

/// The Slideshow body from `y0`: "Recent folders" with Next (while a slideshow runs) and Browse, then up to three
/// folders to use (the running one marked), or one card that opens Windows' folder picker when there is none yet.
#[allow(clippy::too_many_arguments)]
fn draw_slide_body(cv: &Canvas, t: &Theme, m: &mut Model, bg: &rtbcore::settings::Background, folders: &[String], ix: f32, iw: f32, y0: f32, hits: &mut Vec<(R, Hit)>, s: f32) {
    // 1. the heading row: the buttons at its right end
    let ph = (24.0 * s).round();
    let py = (y0 + 1.0 * s).round();
    let w = bg_pill_w(cv, "Browse", s);
    let mut right = ix + iw - w;
    bg_pill(cv, t, m, R::new(right, py, w, ph), GLYPH_FOLDER_OPEN, "Browse", Hit::QBgPick, "bgpick", hits, s);
    if bg.slideshow {
        let w = bg_pill_w(cv, "Next", s);
        right -= w + 6.0 * s;
        bg_pill(cv, t, m, R::new(right, py, w, ph), g::NEXT, "Next", Hit::QBgNext, "bgnext", hits, s);
    }
    bg_head(cv, t, "Recent folders", ix, py + (ph - 20.0 * s) / 2.0, right - ix - 8.0 * s, s);
    let card = |i| {
        let (top, h) = bg_slide_card(i, folders.is_empty(), s);
        R::new(ix, y0 + top, iw, h).snap()
    };
    // 2. nothing used yet: one card asks for a folder
    if folders.is_empty() {
        let r = card(0);
        let hit = Hit::QBgPick;
        let hk = m.fx.get("bgempty", if m.hover == Some(hit) || m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.12);
        let pk = m.fx.get("bgempty:p", if m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.08);
        let rr = r.inset(1.5 * s * pk, 1.0 * s * pk);
        cv.fill_round(rr, 14.0 * s, t.tile);
        cv.fill_round(rr, 14.0 * s, t.accent_soft.a(t.accent_soft.3 * (0.45 + 0.55 * hk)));
        cv.stroke_round(rr, 14.0 * s, t.tile_border.mix(t.accent, 0.3 + 0.4 * hk), 1.0);
        let b = R::new(rr.x + 14.0 * s, rr.cy() - 20.0 * s, 40.0 * s, 40.0 * s).snap();
        cv.fill_round(b, 12.0 * s, t.accent);
        cv.glyph(GLYPH_FOLDER_OPEN, b, 16.0 * s * (1.0 + 0.06 * hk), t.on_accent);
        let tx = b.r() + 12.0 * s;
        let tw = rr.r() - tx - 30.0 * s;
        cv.text("Choose a slideshow folder", R::new(tx, rr.y, tw, rr.h), 13.0 * s, 600, Align::Left, t.text);
        cv.glyph(g::CHEVRON_RIGHT, R::new(rr.r() - 28.0 * s + 2.0 * s * hk, rr.y, 20.0 * s, rr.h), 10.0 * s, t.text2.mix(t.accent, hk));
        hits.push((r, hit));
        return;
    }
    // 3. the folders: the running one tinted with the accent and marked Active
    for (i, f) in folders.iter().enumerate() {
        let r = card(i);
        let hit = Hit::QBgFolder(i);
        let active = bg.slideshow && f.eq_ignore_ascii_case(&bg.folder);
        let hk = m.fx.get(&format!("bgf:{i}"), if m.hover == Some(hit) || m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.12);
        let pk = m.fx.get(&format!("bgf:{i}:p"), if m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.08);
        let ak = m.fx.get(&format!("bgf:{i}:a"), if active { 1.0 } else { 0.0 }, 0.2);
        let rr = r.inset(1.5 * s * pk, 1.0 * s * pk);
        let rad = 9.0 * s;
        cv.fill_round(rr, rad, t.tile);
        cv.fill_round(rr, rad, t.accent_soft.a(t.accent_soft.3 * ak));
        if hk > 0.001 {
            cv.fill_round(rr, rad, t.hover.a(t.hover.3 * hk));
        }
        cv.stroke_round(rr, rad, t.tile_border.mix(t.accent, ak), 1.0 + 0.5 * s * ak);

        let b = R::new(rr.x + 6.0 * s, rr.cy() - 12.0 * s, 24.0 * s, 24.0 * s).snap();
        cv.fill_round(b, 7.0 * s, t.field.mix(t.accent, ak));
        cv.stroke_round(b, 7.0 * s, t.field_border.a(t.field_border.3 * (1.0 - ak)), 1.0);
        cv.glyph(g::FOLDER, b, 12.0 * s, t.text.mix(t.accent, 0.6 * hk).mix(t.on_accent, ak));

        // Reserve the same space throughout the fade so names and paths stay put.
        let aw = (cv.measure("Active", 10.5 * s, 600) + 26.0 * s).ceil();
        let a = R::new(rr.r() - 7.0 * s - aw, rr.cy() - 9.0 * s, aw, 18.0 * s).snap();
        if ak > 0.01 {
            let fg = t.on_accent.a(t.on_accent.3 * ak);
            cv.fill_round(a, a.h / 2.0, t.accent.a(t.accent.3 * ak));
            cv.glyph(g::CHECK, R::new(a.x + 6.0 * s, a.y, 10.0 * s, a.h), 8.0 * s, fg);
            cv.text("Active", R::new(a.x + 18.0 * s, a.y, aw - 19.0 * s, a.h), 10.5 * s, 600, Align::Left, fg);
        }
        let use_k = hk * (1.0 - 5.0 * ak).max(0.0);
        if use_k > 0.01 {
            let fg = t.accent.a(t.accent.3 * use_k);
            cv.text("Use", R::new(a.x, a.y, aw - 14.0 * s, a.h), 11.5 * s, 600, Align::Right, fg);
            cv.glyph(g::CHEVRON_RIGHT, R::new(a.r() - 12.0 * s, a.y, 12.0 * s, a.h), 8.0 * s, fg);
        }
        let tx = b.r() + 8.0 * s;
        let tw = (a.x - 6.0 * s - tx).max(10.0 * s);
        let (name, wheres) = folder_parts(f);
        let sub_size = 10.5 * s;
        let sub = wheres.iter().find(|w| cv.measure(w, sub_size, 400) <= tw).or(wheres.last()).map_or("Drive", String::as_str);
        cv.text_mixed(&name, R::new(tx, rr.cy() - 15.0 * s, tw, 16.0 * s), 12.0 * s, 600, Align::Left, t.text);
        cv.text_mixed(sub, R::new(tx, rr.cy() + s, tw, 14.0 * s), sub_size, 400, Align::Left, t.text3.mix(t.text2, ak));
        hits.push((r, hit));
    }
}

/// A small heading on the Background page.
fn bg_head(cv: &Canvas, t: &Theme, text: &str, ix: f32, y: f32, iw: f32, s: f32) {
    cv.text(text, R::new(ix + 2.0 * s, y, iw, 20.0 * s), 12.0 * s, 600, Align::Left, t.text2);
}

/// Every and Fit share a sliding selection, with separate animation keys.
#[allow(clippy::too_many_arguments)]
fn bg_segments(cv: &Canvas, t: &Theme, m: &mut Model, seg: R, key: &str, options: [(&str, Hit); 6], cur: Option<usize>, hits: &mut Vec<(R, Hit)>, s: f32) {
    cv.fill_round(seg, 11.0 * s, t.tile);
    cv.stroke_round(seg, 11.0 * s, t.tile_border, 1.0);
    let inner = seg.inset(3.0 * s, 3.0 * s);
    let cw = inner.w / options.len() as f32;
    let cell = |k: f32| R::new(inner.x + k * cw, inner.y, cw, inner.h);
    let mk = cur.map(|i| m.fx.get(key, i as f32, 0.22));
    if let Some(k) = mk {
        cv.fill_round(cell(k), 8.0 * s, t.accent);
    }
    for (k, (name, hit)) in options.into_iter().enumerate() {
        let r = cell(k as f32);
        let on = mk.is_some_and(|pos| (k as f32 - pos).abs() < 0.5);
        let hot = !on && (m.hover == Some(hit) || m.pressed == Some(hit));
        let hk = m.fx.get(&format!("{key}:h:{k}"), if hot { 1.0 } else { 0.0 }, 0.12);
        if hk > 0.001 {
            cv.fill_round(r, 8.0 * s, t.hover.a(t.hover.3 * hk));
        }
        cv.text(name, r, 11.5 * s, if on { 600 } else { 500 }, Align::Center, if on { t.on_accent } else { t.text });
        hits.push((r, hit));
    }
}

/// Picture or Slideshow, with Fit at the bottom of the viewport or below the last row.
#[allow(clippy::too_many_arguments)]
pub fn draw_bg_page(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, ix: f32, iw: f32, y: &mut f32, body_vis: f32, hits: &mut Vec<(R, Hit)>, s: f32) {
    let page_top = *y;
    let bg = m.status.background.clone();
    // the tab shown: the one chosen, until Windows itself has switched
    let show_slide = m.bg_showing_slideshow();
    // 1. Picture or Slideshow: the mark slides between the halves
    let seg = R::new(ix, page_top + 3.0 * s, iw, BG_MODE_H * s);
    cv.fill_round(seg, 12.0 * s, t.tile);
    cv.stroke_round(seg, 12.0 * s, t.tile_border, 1.0);
    let half = (seg.w - 6.0 * s) / 2.0;
    let mk = m.fx.get("bgmode", if show_slide { 1.0 } else { 0.0 }, 0.22);
    cv.fill_round(R::new(seg.x + 3.0 * s + half * mk, seg.y + 3.0 * s, half, seg.h - 6.0 * s), 9.0 * s, t.accent);
    for (k, (name, gl)) in [("Picture", 0xEB9Fu32), ("Slideshow", 0xE786u32)].iter().enumerate() {
        let r = R::new(seg.x + 3.0 * s + k as f32 * half, seg.y + 3.0 * s, half, seg.h - 6.0 * s);
        let on = (k as f32 - mk).abs() < 0.5;
        let hk = m.fx.get(&format!("bgm:{k}"), if !on && m.hover == Some(Hit::QBgMode(k as u8)) { 1.0 } else { 0.0 }, 0.12);
        if hk > 0.001 {
            cv.fill_round(r, 9.0 * s, t.hover.a(t.hover.3 * hk));
        }
        let fg = if on { t.on_accent } else { t.text };
        let lw = cv.measure(name, 12.5 * s, 600) + 22.0 * s;
        let lx = r.cx() - lw / 2.0;
        cv.glyph(*gl, R::new(lx, r.y, 16.0 * s, r.h), 12.0 * s, fg);
        cv.text(name, R::new(lx + 22.0 * s, r.y, lw, r.h), 12.5 * s, 600, Align::Left, fg);
        hits.push((r, Hit::QBgMode(k as u8)));
    }
    *y = page_top + BG_BODY_TOP * s;
    // 2. the recent pictures with Browse and the AI box, or the slideshow's recent folders
    if show_slide {
        let folders = m.bg_display_folders();
        draw_slide_body(cv, t, m, &bg, &folders, ix, iw, *y, hits, s);
        *y += bg_slide_h(folders.len(), s) + (BG_GAP + BG_EVERY_H) * s;
    } else {
        let pics_list = m.cfg.recent_wallpapers(&bg);
        bg_head(cv, t, "Recent pictures", ix, *y, iw, s);
        let grid_y = *y + 22.0 * s;
        let (tw, th) = bg_thumb(iw, s);
        let pics = pics_list.len();
        for i in 0..bg_cells(&pics_list) {
            let r = R::new(ix + (i % BG_COLS) as f32 * (tw + BG_GAP * s), grid_y + (i / BG_COLS) as f32 * (th + BG_GAP * s), tw, th).snap();
            let hit = if i < pics { Hit::QBgThumb(i) } else if i == pics { Hit::QBgPick } else { Hit::QAiOpen };
            let hk = m.fx.get(&format!("bgt:{i}"), if m.hover == Some(hit) || m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.12);
            if let Some(p) = pics_list.get(i) {
                let rr = r.inset(-1.5 * s * hk, -1.5 * s * hk);
                wall_thumb(cv, t, m, icons, p, rr, 8.0 * s, s);
                // The current picture moves to the first cell. Follow the file, not its index.
                let active = p.eq_ignore_ascii_case(&bg.current);
                let ak = m.fx.get(&format!("bgpic:{p}"), if active { 1.0 } else { 0.0 }, 0.2);
                if ak > 0.01 {
                    cv.stroke_round(r.inset(-2.0 * s, -2.0 * s), 10.0 * s, t.accent.a(t.accent.3 * ak), (2.0 * s).round());
                }
            } else if i == pics {
                // Browse: Windows' picker
                cv.fill_round(r, 8.0 * s, t.field);
                if hk > 0.001 {
                    cv.fill_round(r, 8.0 * s, t.hover.a(t.hover.3 * hk));
                }
                cv.stroke_round(r, 8.0 * s, t.tile_border, 1.0);
                cv.glyph(g::FOLDER, R::new(r.x, r.y + 2.0 * s, r.w, r.h * 0.55), 13.0 * s, t.text);
                cv.text("Browse", R::new(r.x, r.y + r.h * 0.5, r.w, r.h * 0.42), 10.5 * s, 500, Align::Center, t.text2);
            } else {
                draw_ai_box(cv, t, m, r, hk, s);
            }
            hits.push((r, hit));
        }
        *y += bg_pics_h(&pics_list, iw, s);
    }

    // Keep the selectors together. A fourth picture row pushes Fit down into the scroll area.
    let fit_y = (page_top + body_vis - BG_FIT_BLOCK * s).max(*y + BG_GAP * s);
    if show_slide {
        let label_w = 50.0 * s;
        let every = R::new(ix + label_w, fit_y - (BG_EVERY_H + BG_GAP) * s, iw - label_w, BG_EVERY_H * s);
        bg_head(cv, t, "Every", ix, every.cy() - 10.0 * s, label_w, s);
        let options = BG_INTERVALS.map(|(name, ms)| (name, Hit::QBgInterval(ms)));
        bg_segments(cv, t, m, every, "bgint", options, bg_interval_index(bg.slideshow_tick_ms), hits, s);
    }
    bg_head(cv, t, "Fit", ix, fit_y, iw, s);
    let fit = R::new(ix, fit_y + 20.0 * s, iw, BG_FIT_H * s);
    let cur = FIT_ORDER.iter().position(|&(_, code)| bg.position == code as u32);
    let options = FIT_ORDER.map(|(name, code)| (name, Hit::QBgFitTo(code)));
    bg_segments(cv, t, m, fit, "bgfit", options, cur, hits, s);
    *y = fit_y + BG_FIT_BLOCK * s;
}

/// The small AI box next to Browse: the accent running into a neighbouring hue, a sparkle and "AI"; while a picture is
/// made a short arc turns around the sparkle.
fn draw_ai_box(cv: &Canvas, t: &Theme, m: &mut Model, r: R, hk: f32, s: f32) {
    let pk = m.fx.get("aiopenp", if m.pressed == Some(Hit::QAiOpen) { 1.0 } else { 0.0 }, 0.09);
    let r = r.inset(1.5 * s * pk, 1.0 * s * pk);
    let (l, c, h) = crate::theme::to_oklch(t.accent);
    let other = crate::theme::oklch(l, c.max(0.12), h + 55.0);
    cv.fill_round_vgrad(r, 8.0 * s, t.accent, other, 0.85 + 0.15 * hk);
    let top = R::new(r.x, r.y + 2.0 * s, r.w, r.h * 0.55);
    if let AiState::Working(t0) = m.ai {
        let a = (t0.elapsed().as_secs_f32() / 0.9).fract();
        let rr = 9.0 * s;
        cv.circle(top.cx(), top.cy(), rr, t.on_accent.a(0.3), false, 2.0 * s);
        draw_arc(cv, top.cx(), top.cy(), rr, a, 0.28, t.on_accent, 2.0 * s);
        m.fx.keep(0.1);
    } else {
        cv.glyph(g::SPARKLE, top, 14.0 * s * (1.0 + 0.08 * hk), t.on_accent);
    }
    cv.text("AI", R::new(r.x, r.y + r.h * 0.5, r.w, r.h * 0.42), 10.5 * s, 600, Align::Center, t.on_accent);
}

/// A short arc of a circle: from `start` (0..1 of a turn, from the top, clockwise) over `len` of a turn.
fn draw_arc(cv: &Canvas, cx: f32, cy: f32, r: f32, start: f32, len: f32, c: C, w: f32) {
    let n = 14;
    let pts: Vec<(f32, f32)> = (0..=n)
        .map(|i| {
            let a = (start + len * i as f32 / n as f32) * std::f32::consts::TAU;
            (cx + r * a.sin(), cy - r * a.cos())
        })
        .collect();
    cv.polyline(&pts, c, w);
}

/// Height of the AI page's body (`iw` in pixels): the picture frame and the prompt box.
pub fn ai_page_h(iw: f32, s: f32) -> f32 {
    (iw * 9.0 / 16.0).round() + (8.0 + 12.0 + 44.0 + 10.0) * s
}

/// The AI page ("Create with AI"): a 16:9 frame (the last AI picture, a soft aurora while a new one is made, the new
/// picture fading in with Set as background and Try again) and under it the prompt box with a round send button.
#[allow(clippy::too_many_arguments)]
pub fn draw_ai_page(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, ix: f32, iw: f32, y: &mut f32, hits: &mut Vec<(R, Hit)>, s: f32) {
    *y += 8.0 * s;
    let f = R::new(ix, *y, iw, (iw * 9.0 / 16.0).round()).snap();
    let rad = 14.0 * s;
    let working = matches!(m.ai, AiState::Working(_));
    let done = match &m.ai {
        AiState::Done(p) => Some(p.clone()),
        _ => None,
    };
    let failed = match &m.ai {
        AiState::Failed(e) => Some(e.clone()),
        _ => None,
    };
    // motion: the aurora comes and goes, the new picture rises into place
    let work = m.fx.get("ai:work", if working { 1.0 } else { 0.0 }, 0.45);
    let reveal = m.fx.get("ai:reveal", if done.is_some() { 1.0 } else { 0.0 }, 0.7);
    // 1. what the frame holds under the motion: the last picture, or a calm empty frame
    let base = if done.is_none() && failed.is_none() { m.ai_last.clone() } else { None };
    match &base {
        Some(p) => {
            wall_thumb(cv, t, m, icons, p, f, rad, s);
        }
        None => {
            cv.fill_round(f, rad, t.tile);
            let (l, c, h) = crate::theme::to_oklch(t.accent);
            let tint = crate::theme::oklch(l, c, h + 40.0);
            if cv.clip_round(f, rad) {
                cv.glow(f.x + f.w * 0.28, f.y + f.h * 0.3, f.w * 0.55, f.h * 0.8, t.accent.a(if t.dark { 0.10 } else { 0.08 }));
                cv.glow(f.x + f.w * 0.78, f.y + f.h * 0.75, f.w * 0.5, f.h * 0.75, tint.a(if t.dark { 0.08 } else { 0.07 }));
                cv.pop_layer();
            }
            let gy = if failed.is_some() { f.cy() - 14.0 * s } else { f.cy() };
            cv.glyph(g::SPARKLE, R::new(f.x, gy - 30.0 * s, f.w, 60.0 * s), 40.0 * s, t.text3.a(t.text3.3 * 0.55));
            cv.stroke_round(f, rad, t.tile_border, 1.0);
        }
    }
    // 2. the aurora while the picture is made
    if work > 0.001 {
        if let AiState::Working(t0) = m.ai {
            m.fx.keep(0.1);
            aurora(cv, t, f, rad, t0.elapsed().as_secs_f32(), work, s);
        } else {
            // fading out: frozen where it was
            aurora(cv, t, f, rad, m.fx.peek("ai:t"), work, s);
        }
    }
    if let AiState::Working(t0) = m.ai {
        m.fx.snap("ai:t", t0.elapsed().as_secs_f32());
    }
    // 3. the new picture: fades in and settles from a little larger
    if let Some(p) = &done {
        if reveal > 0.001 && cv.clip_round(f, rad) {
            let layer = cv.push_opacity(f, reveal);
            let k = 1.0 + 0.06 * (1.0 - reveal);
            let big = R::new(f.cx() - f.w * k / 2.0, f.cy() - f.h * k / 2.0, f.w * k, f.h * k);
            wall_thumb(cv, t, m, icons, p, big, 0.0, s);
            // the action bar on a soft shade at the picture's foot
            let shade = R::new(f.x, f.b() - 64.0 * s, f.w, 64.0 * s);
            cv.fill_band(shade, (shade.x, shade.y), (shade.x, shade.b()), &[(0.0, C(0.0, 0.0, 0.0, 0.0)), (1.0, C(0.0, 0.0, 0.0, 0.55))]);
            if layer {
                cv.pop_layer();
            }
            cv.pop_layer();
            cv.stroke_round(f, rad, t.tile_border, 1.0);
            let lift = (8.0 * s * (1.0 - reveal)).round();
            let bh = (32.0 * s).round();
            let by = f.b() - bh - 10.0 * s + lift;
            let w1 = (cv.measure("Set as background", 12.5 * s, 600) + 28.0 * s).round();
            let w2 = (cv.measure("Try again", 12.5 * s, 600) + 28.0 * s).round();
            let b1 = R::new(f.x + 10.0 * s, by, w1, bh).snap();
            let b2 = R::new(b1.r() + 8.0 * s, by, w2, bh).snap();
            photo_button(cv, t, m, b1, "Set as background", true, Hit::QAiSet, reveal, s);
            photo_button(cv, t, m, b2, "Try again", false, Hit::QAiAgain, reveal, s);
            if reveal > 0.5 {
                hits.push((b1, Hit::QAiSet));
                hits.push((b2, Hit::QAiAgain));
            }
        }
    }
    // 4. what went wrong: one short red line under the faint sparkle
    if let Some(e) = &failed {
        let r = R::new(f.x + 16.0 * s, f.cy() + 22.0 * s, f.w - 32.0 * s, 22.0 * s);
        cv.text(e, r, 12.5 * s, 500, Align::Center, t.danger);
        hits.push((r, Hit::QAiError));
    }
    *y = f.b() + 12.0 * s;
    // 5. the prompt box, with the send button at its end
    let fr = R::new(ix, *y, iw, (44.0 * s).round());
    let focused = matches!(m.edit, Some((EditField::AiPrompt, _)));
    let fk = m.fx.get("ai:focus", if focused { 1.0 } else { 0.0 }, 0.15);
    cv.fill_round(fr, fr.h / 2.0, t.field);
    cv.stroke_round(fr, fr.h / 2.0, t.field_border.mix(t.accent.a(0.75), fk), 1.0_f32.max((1.0 + 0.5 * fk) * s).round().max(1.0));
    cv.glyph(g::SPARKLE, R::new(fr.x + 12.0 * s, fr.y, 20.0 * s, fr.h), 14.0 * s, t.accent.mix(t.text3, 1.0 - fk));
    let d = (32.0 * s).round();
    let send = R::new(fr.r() - 6.0 * s - d, fr.cy() - d / 2.0, d, d).snap();
    let view = R::new(fr.x + 40.0 * s, fr.y, send.x - 8.0 * s - (fr.x + 40.0 * s), fr.h);
    let stored = m.ai_prompt.clone();
    edit_text(cv, t, m, EditField::AiPrompt, view, 13.0 * s, &stored, "Describe a wallpaper", s);
    let text_now = match &m.edit {
        Some((EditField::AiPrompt, fld)) => fld.text.clone(),
        _ => stored,
    };
    let ready = !text_now.trim().is_empty() && !working;
    let on = m.fx.get("ai:ready", if ready { 1.0 } else { 0.0 }, 0.18);
    let hov = m.fx.get("ai:send", if ready && (m.hover == Some(Hit::QAiCreate) || m.pressed == Some(Hit::QAiCreate)) { 1.0 } else { 0.0 }, 0.12);
    let press = m.fx.get("ai:sendp", if ready && m.pressed == Some(Hit::QAiCreate) { 1.0 } else { 0.0 }, 0.08);
    let rr = d / 2.0 * (1.0 + 0.06 * hov - 0.08 * press);
    let fill = t.track.mix(t.accent.mix(C::hex(0xFFFFFF), 0.12 * hov), on);
    cv.circle(send.cx(), send.cy(), rr, fill, true, 0.0);
    if let AiState::Working(t0) = m.ai {
        let a = (t0.elapsed().as_secs_f32() / 0.9).fract();
        draw_arc(cv, send.cx(), send.cy(), 8.0 * s, a, 0.3, t.accent, 2.0 * s);
    } else {
        cv.glyph(g::SEND_UP, R::new(send.x, send.y - 2.0 * s * hov, send.w, send.h), 13.0 * s, t.text3.mix(t.on_accent, on));
    }
    hits.push((send, Hit::QAiCreate));
    hits.push((fr, Hit::QAiField));
    *y = fr.b() + 10.0 * s;
}

/// A button laid on a picture (white text on a dark glass, or the accent).
#[allow(clippy::too_many_arguments)]
fn photo_button(cv: &Canvas, t: &Theme, m: &mut Model, r: R, label: &str, primary: bool, hit: Hit, op: f32, s: f32) {
    let hk = m.fx.get(&format!("aib:{label}"), if m.hover == Some(hit) || m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.12);
    let pk = m.fx.get(&format!("aibp:{label}"), if m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.08);
    let r = r.inset(1.5 * s * pk, 1.0 * s * pk);
    let white = C(1.0, 1.0, 1.0, 1.0);
    if primary {
        cv.fill_round(r, r.h / 2.0, t.accent.mix(white, 0.14 * hk).a(op));
        cv.text(label, r, 12.5 * s, 600, Align::Center, t.on_accent.a(op));
    } else {
        cv.fill_round(r, r.h / 2.0, C(0.0, 0.0, 0.0, (0.38 + 0.14 * hk) * op));
        cv.stroke_round(r, r.h / 2.0, white.a(0.28 * op), 1.0);
        cv.text(label, r, 12.5 * s, 600, Align::Center, white.a(op));
    }
}

/// The light while a picture is made: three soft lights of the accent's neighbouring hues drift and breathe over a
/// deep tint, a band of light sweeps across, and the sparkle pulses in the middle. `k` = how much of it shows.
fn aurora(cv: &Canvas, t: &Theme, f: R, rad: f32, time: f32, k: f32, s: f32) {
    if !cv.clip_round(f, rad) {
        return;
    }
    let layer = k < 0.999 && cv.push_opacity(f, k);
    let (l, c, h) = crate::theme::to_oklch(t.accent);
    let c = c.max(0.11);
    let (ll, deep) = if t.dark { (0.70, crate::theme::oklch(0.22, c * 0.55, h)) } else { (0.80, crate::theme::oklch(0.93, c * 0.35, h)) };
    let _ = l;
    cv.fill(f, deep);
    let lights = [(h - 35.0, 0.0f32, 0.31f32, 0.23f32), (h + 45.0, 2.1, 0.23, 0.29), (h + 130.0, 4.2, 0.27, 0.19), (h, 1.0, 0.19, 0.35)];
    for (i, (hue, ph, w1, w2)) in lights.iter().enumerate() {
        let col = crate::theme::oklch(ll, c * 1.1, *hue);
        let cx = f.x + f.w * (0.5 + 0.36 * (time * w1 + ph).sin());
        let cy = f.y + f.h * (0.5 + 0.34 * (time * w2 + ph * 1.3).cos());
        let breathe = 0.5 + 0.5 * (time * 1.3 + i as f32 * 1.7).sin();
        let a = if t.dark { 0.42 + 0.22 * breathe } else { 0.38 + 0.2 * breathe };
        cv.glow(cx, cy, f.w * (0.42 + 0.06 * breathe), f.h * (0.62 + 0.08 * breathe), col.a(a));
    }
    // a band of light sweeps across, slanted
    let sweep = (time / 2.4).fract();
    let bx = f.x - f.w * 0.4 + f.w * 1.8 * sweep;
    let bw = f.w * 0.28;
    let light = if t.dark { 0.20 } else { 0.42 };
    cv.fill_band(f, (bx - bw, f.y), (bx + bw, f.y + f.h * 0.45), &[(0.0, C(1.0, 1.0, 1.0, 0.0)), (0.5, C(1.0, 1.0, 1.0, light)), (1.0, C(1.0, 1.0, 1.0, 0.0))]);
    // the sparkle breathes in the middle
    let p = 0.5 + 0.5 * (time * 2.2).sin();
    let gc = if t.dark { C(1.0, 1.0, 1.0, 0.70 + 0.25 * p) } else { crate::theme::oklch(0.45, c, h).a(0.65 + 0.25 * p) };
    cv.glyph(g::SPARKLE, R::new(f.x, f.cy() - 30.0 * s, f.w, 60.0 * s), (30.0 + 5.0 * p) * s, gc);
    if layer {
        cv.pop_layer();
    }
    cv.pop_layer();
}

/// An on/off switch that moves (Sajjad 2026-11-28: the switches jumped): the knob glides and the track fades between
/// off and on in 180 ms; under the pointer the knob grows a little. `key` names it for the motion.
#[allow(clippy::too_many_arguments)]
pub fn switch_fx(cv: &Canvas, t: &Theme, m: &mut Model, key: &str, r: R, on: bool, hot: bool, s: f32) {
    let k = m.fx.get(&format!("sw:{key}"), if on { 1.0 } else { 0.0 }, 0.18);
    let hk = m.fx.get(&format!("swh:{key}"), if hot { 1.0 } else { 0.0 }, 0.12);
    let rad = r.h / 2.0;
    cv.fill_round(r, rad, t.track.mix(t.accent, k));
    if k < 0.999 {
        cv.stroke_round(r, rad, t.tile_border.a(t.tile_border.3 * (1.0 - k)), 1.0);
    }
    let (x0, x1) = (r.x + rad, r.r() - rad);
    cv.circle(x0 + (x1 - x0) * k, r.cy(), rad - 4.0 * s + 1.0 * s * hk, t.text2.mix(t.on_accent, k), true, 0.0);
}

pub struct QuickLayout {
    pub panel: R,
    pub hits: Vec<(R, Hit)>,
    pub sliders: Vec<R>,
}

/// How long a Quick Settings page takes to slide in.
pub const QPAGE_S: f32 = 0.26 * crate::model::ANIM;

/// How deep a page sits: a deeper one comes in from the right, going back comes in from the left.
fn page_depth(p: QPage) -> u8 {
    match p {
        QPage::None => 0,
        QPage::AiWall => 2,
        _ => 1,
    }
}

/// Quick Settings sizes (Sajjad 2026-11-28: a bit smaller; the tiles on pages of six).
pub const QW: f32 = 336.0;
const QPAD: f32 = 12.0;
const QTILE_H: f32 = 62.0;
const QGAP: f32 = 8.0;
/// the page dots' row under the grid
const QDOTS_H: f32 = 18.0;
const QSLIDER: f32 = 38.0;
/// How long the tile grid takes to turn to another page.
pub const QTURN_S: f32 = 0.25;

fn quick_top_h(m: &Model, s: f32) -> f32 {
    if m.status.battery.present || m.status.mic_muted.is_some() { 30.0 * s } else { 0.0 }
}

/// The tile grid of a quick panel at `panel` holding `n` tiles: one page shown, two rows of three.
pub fn quick_grid_at(m: &Model, panel: R, n: usize, s: f32) -> QGrid {
    let ix = panel.x + QPAD * s;
    let iw = panel.w - 2.0 * QPAD * s;
    let gap = (QGAP * s).round();
    let th = (QTILE_H * s).round();
    let tw = ((iw - 2.0 * gap) / 3.0).floor();
    let gw = 3.0 * tw + 2.0 * gap;
    let rows = n.div_ceil(3).clamp(1, 2);
    let pages = n.div_ceil(QUICK_PER_PAGE).max(1);
    let r = R::new(ix + ((iw - gw) / 2.0).floor(), panel.y + QPAD * s + quick_top_h(m, s), gw, rows as f32 * th + (rows - 1) as f32 * gap);
    let dots = if pages > 1 {
        let (dw, cy) = (16.0 * s, r.b() + 3.0 * s + QDOTS_H * s / 2.0);
        let x0 = r.cx() - dw * pages as f32 / 2.0;
        (0..pages).map(|k| R::new(x0 + k as f32 * dw, cy - 8.0 * s, dw, 16.0 * s)).collect()
    } else {
        vec![]
    };
    QGrid { r, tw, th, gap, rows, pages, n, dots }
}

/// Height of the quick panel's main page (its pages open at this size).
fn quick_h(m: &Model, g: &QGrid, s: f32) -> f32 {
    let sliders = if m.status.brightness.is_some() { 2 } else { 1 };
    let dots = if g.pages > 1 { QDOTS_H * s } else { 0.0 };
    QPAD * s + quick_top_h(m, s) + g.r.h + dots + 10.0 * s + crate::qextra::power_mode_height(m, s) + sliders as f32 * QSLIDER * s + BG_ROW * s + crate::qextra::media_card_height(m, s) + QPAD * s
}

/// Where the quick panel sits and its size: the main page's. Its pages open in the same place at the same size.
pub fn quick_rect(m: &Model, anchor: R, s: f32) -> R {
    let pw = QW * s;
    let g = quick_grid_at(m, R::new(0.0, 0.0, pw, 0.0), quick_tiles(m).len(), s);
    let ph = quick_h(m, &g, s);
    let (w, h) = (if m.scr_w > 0.0 { m.scr_w } else { 1e5 }, if m.scr_h > 0.0 { m.scr_h } else { 1e5 });
    let (px, py) = pop_place(anchor, pw, ph, w, h, 10.0 * s, m.pop_edge, true, s);
    let (px, py) = to_wall(px, py, pw, ph, m.pop_isl, w, h, m.pop_edge, s);
    R::new(px, py, pw, ph)
}

/// One Quick Settings tile in `r0`: hover `hk`, pointer on its page button `mk` (the right 34 x 31 of its top),
/// press `pk`.
#[allow(clippy::too_many_arguments)]
fn draw_qtile(cv: &Canvas, t: &Theme, m: &mut Model, tl: &Tile, r0: R, hk: f32, mk: f32, pk: f32, s: f32) {
    // motion: a switch fades between off and on (200 ms), the pointer lightens a tile (120 ms), a press sinks it
    let onk = m.fx.get(&format!("qon:{}", tl.name), if tl.on { 1.0 } else { 0.0 }, 0.2);
    let r = r0.inset(r0.w * 0.025 * pk, r0.h * 0.04 * pk);
    let rad = 12.0 * s;
    let on_bg = if tl.enabled { t.accent } else { t.accent.a(0.45) };
    let bg = t.tile.mix(on_bg, onk);
    let fg = (if tl.enabled { t.text } else { t.text2 }).mix(t.on_accent, onk);
    let fg2 = t.text3.mix(t.on_accent.a(0.8), onk);
    cv.fill_round(r, rad, bg);
    if hk > 0.001 && tl.enabled {
        cv.fill_round(r, rad, t.hover.a(t.hover.3 * hk));
    }
    if onk < 0.999 {
        cv.stroke_round(r, rad, t.tile_border.a(t.tile_border.3 * (1.0 - onk)), 1.0);
    }
    let gr = R::new(r.x + 9.0 * s, r.y + 7.0 * s, 20.0 * s, 20.0 * s);
    if let Some((connecting, t0)) = crate::model::vpn_busy(tl.name) {
        // switching (Sajjad 2026-11-29: a real motion, not only "Connecting" written under it): the tile breathes
        // toward its new state and a short arc runs round the icon, faster at first
        let el = t0.elapsed().as_secs_f32();
        let breathe = 0.5 - 0.5 * (el * std::f32::consts::TAU / 1.4).cos();
        cv.fill_round(r, rad, (if connecting { t.on_accent } else { t.accent }).a(0.10 * breathe));
        let (cx, cy, rr) = (gr.cx(), gr.cy(), 12.5 * s);
        cv.circle(cx, cy, rr, fg.a(0.16), false, 2.0 * s);
        let a0 = el * std::f32::consts::TAU * 1.15;
        let len = 1.2 + 0.9 * (el * 2.2).sin().abs();
        let pts: Vec<(f32, f32)> = (0..=24).map(|i| {
            let a = a0 + len * i as f32 / 24.0;
            (cx + rr * a.sin(), cy - rr * a.cos())
        }).collect();
        cv.polyline(&pts, fg, 2.0 * s);
        // the pages keep painting while it moves
        m.fx.keep(0.05);
    }
    cv.glyph(tl.glyph, gr, 14.0 * s, fg);
    if tl.link {
        cv.glyph(g::OPEN_EXT, R::new(r.r() - 25.0 * s, r.y + 7.0 * s, 18.0 * s, 18.0 * s), 10.0 * s, fg2);
    }
    if tl.page.is_some() {
        // its page opens from a small button in the corner, so the name has the tile's whole width
        let br = R::new(r.r() - 30.0 * s, r.y + 5.0 * s, 25.0 * s, 22.0 * s);
        cv.fill_round(br, 8.0 * s, fg.a(0.07 + 0.11 * mk));
        cv.glyph(g::CHEVRON_RIGHT, br, 9.5 * s, fg);
    }
    let tw = r.w - 18.0 * s;
    // a long name gets a smaller size first ("Mobile hotspot" at 100 %), then "…"
    let ns = [12.0 * s, 11.0 * s, 10.5 * s].into_iter().find(|z| cv.measure(tl.name, *z, 600) <= tw).unwrap_or(10.5 * s);
    cv.text(tl.name, R::new(r.x + 10.0 * s, r.y + 29.0 * s, tw, 16.0 * s), ns, 600, Align::Left, fg);
    cv.text(&tl.detail, R::new(r.x + 10.0 * s, r.y + 44.0 * s, tw, 14.0 * s), 11.0 * s, 400, Align::Left, fg2);
}

/// A tile above the others (carried, or settling after a drop): a little bigger, with a soft shadow.
fn draw_qtile_lifted(cv: &Canvas, t: &Theme, m: &mut Model, tl: &Tile, r: R, lift: f32, s: f32) {
    let r = r.inset(-r.w * 0.04 * lift, -r.h * 0.04 * lift);
    if lift > 0.01 {
        cv.soft_shadow(r, 12.0 * s, 24.0 * s, &shades(&t.under_isl, s).map(|(dy, b, a)| (dy, b, a * lift)));
    }
    draw_qtile(cv, t, m, tl, r, 0.0, 0.0, 0.0, s);
}

/// The quick panel: the main page or one of its pages, always at the main page's size and place. A page slides in
/// from the side while the one it replaces slides out and fades (Sajjad 2026-11-28: the panel jumped to another
/// size and flashed).
pub fn draw_quick(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, anchor: R, s: f32, backdrop: Option<&ID2D1Image>) -> QuickLayout {
    let panel = quick_rect(m, anchor, s);
    float_glass(cv, t, panel, 20.0 * s, s, backdrop, m.cfg.blur);
    let k = m.qpage_t0.map(|t0| (t0.elapsed().as_secs_f32() / QPAGE_S).min(1.0)).unwrap_or(1.0);
    let e = 1.0 - (1.0 - k).powi(3);
    let (cur, prev) = (m.qpage, m.qpage_prev);
    let dir = if page_depth(cur) >= page_depth(prev) { 1.0 } else { -1.0 };
    let slide = (panel.w * 0.3).round();
    let clipped = cv.clip_round(panel, 20.0 * s);
    if e < 1.0 && prev != cur {
        m.qpage = prev;
        let old = cv.push_shift((-dir * slide * e).round(), 0.0);
        let layer = cv.push_opacity(panel, 1.0 - e);
        let _ = quick_page(cv, t, m, icons, panel, s);
        if layer {
            cv.pop_layer();
        }
        cv.set_transform(old);
        m.qpage = cur;
    }
    let moving = e < 1.0 && prev != cur;
    let dx = if moving { (dir * slide * (1.0 - e)).round() } else { 0.0 };
    let old = cv.push_shift(dx, 0.0);
    let layer = moving && cv.push_opacity(panel, e);
    let mut out = quick_page(cv, t, m, icons, panel, s);
    if layer {
        cv.pop_layer();
    }
    cv.set_transform(old);
    if clipped {
        cv.pop_layer();
    }
    for h in out.hits.iter_mut() {
        h.0.x += dx;
    }
    for r in out.sliders.iter_mut() {
        r.x += dx;
    }
    out.panel = panel;
    out
}

/// One page of the quick panel drawn inside `panel` (no glass: the panel has it).
fn quick_page(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, panel: R, s: f32) -> QuickLayout {
    if m.qpage != QPage::None {
        return crate::qpages::draw_qpage(cv, t, m, icons, panel, s);
    }
    let pw = QW * s;
    let pad = QPAD * s;
    let tiles = quick_tiles(m);

    // the top line holds only the battery (settings moved to the tray popup, power left: Sajjad 2026-11-28)
    let top_h = quick_top_h(m, s);
    let (px, py) = (panel.x, panel.y);
    let mut hits = vec![];
    let ix = px + pad;
    let iw = pw - 2.0 * pad;
    // top line: battery left
    let mut y = py + pad;
    let b = &m.status.battery;
    if b.present {
        battery_shape(cv, t, ix + 2.0 * s, y + 11.0 * s, s, b.percent, b.charging);
        let left = b.seconds_left.map(rtbcore::settings::format_duration).map(|d| format!(" · {d}")).unwrap_or_else(|| if b.on_ac { " · Plugged in".into() } else { String::new() });
        cv.text(&format!("{}%{left}", b.percent), R::new(ix + 30.0 * s, y, iw - 120.0 * s, 22.0 * s), 12.5 * s, 500, Align::Left, t.text);
    }
    if let Some(mic_muted) = m.status.mic_muted {
        let mr = R::new(ix + iw - 74.0 * s, y - 1.0 * s, 74.0 * s, 24.0 * s);
        let mk = m.fx.get("qmic", if m.hover == Some(Hit::QMicMute) || m.pressed == Some(Hit::QMicMute) { 1.0 } else { 0.0 }, 0.12);
        if mic_muted {
            cv.fill_round(mr, 8.0 * s, t.danger.a(0.18 + 0.10 * mk));
        } else if mk > 0.001 {
            cv.fill_round(mr, 8.0 * s, t.hover.a(t.hover.3 * mk));
        }
        let col = if mic_muted { t.danger } else { t.text2 };
        cv.glyph(if mic_muted { 0xEC54 } else { 0xE720 }, R::new(mr.x + 6.0 * s, mr.y, 18.0 * s, mr.h), 12.0 * s, col);
        cv.text(if mic_muted { "Muted" } else { "Mic" }, R::new(mr.x + 26.0 * s, mr.y, mr.w - 30.0 * s, mr.h), 11.5 * s, 500, Align::Left, col);
        hits.push((mr, Hit::QMicMute));
    }
    let _ = y + top_h;
    // the tiles: pages of six that turn up and down (wheel, the dots, or a carried tile held at the edge)
    let n = tiles.len();
    let gd = quick_grid_at(m, panel, n, s);
    m.qtpage = m.qtpage.min(gd.pages - 1);
    let step = gd.r.h + gd.gap;
    let off = m.fx.get("qgrid", m.qtpage as f32, QTURN_S) * step;
    let (tw, th, gap) = (gd.tw, gd.th, gd.gap);
    let slot = |k: usize| -> (f32, f32) {
        let w = k % QUICK_PER_PAGE;
        ((w % 3) as f32 * (tw + gap), (k / QUICK_PER_PAGE) as f32 * step + (w / 3) as f32 * (th + gap))
    };
    // a carried tile leaves its place and the others make room for it where it would land
    let carried = m.qdrag.clone().filter(|d| d.moved);
    let cfrom = carried.as_ref().and_then(|d| tiles.iter().position(|t| t.name == d.name));
    let mut order: Vec<usize> = (0..n).collect();
    if let (Some(d), Some(f)) = (&carried, cfrom) {
        let v = order.remove(f);
        order.insert(d.to.min(n - 1), v);
    }
    if m.qland.as_ref().is_some_and(|(_, t0)| t0.elapsed().as_secs_f32() > 0.3) {
        m.qland = None;
    }
    let lift = m.fx.get("qlift", if carried.is_some() { 1.0 } else { 0.0 }, if carried.is_some() { 0.14 } else { 0.22 });
    let mut on_top: Option<(usize, R)> = None;
    cv.clip(R::new(panel.x, gd.r.y - 1.0, panel.w, gd.r.h + 2.0));
    for (k, &i) in order.iter().enumerate() {
        let tl = &tiles[i];
        let (sx, sy) = slot(k);
        let (kx, ky) = (format!("qtx:{}", tl.name), format!("qty:{}", tl.name));
        if let Some(d) = carried.as_ref().filter(|_| cfrom == Some(i)) {
            // it follows the pointer; dropped, it glides from there to its place
            let cx = within(d.x - d.grab.0, panel.x + 4.0 * s, panel.r() - 4.0 * s - tw);
            let cy = within(d.y - d.grab.1, panel.y + 4.0 * s, panel.b() - 4.0 * s - th);
            m.fx.snap(&kx, cx - gd.r.x);
            m.fx.snap(&ky, cy - gd.r.y + off);
            on_top = Some((i, R::new(cx.round(), cy.round(), tw, th)));
            continue;
        }
        let r = R::new((gd.r.x + m.fx.get(&kx, sx, 0.2)).round(), (gd.r.y + m.fx.get(&ky, sy, 0.2) - off).round(), tw, th);
        // the pointer finds a tile at its place (not where it glides through)
        let place = R::new(gd.r.x + sx, (gd.r.y + sy - off).round(), tw, th);
        if gd.r.has(place.cx(), place.cy()) && carried.is_none() {
            if tl.page.is_some() {
                hits.push((R::new(place.r() - 34.0 * s, place.y, 34.0 * s, 31.0 * s), Hit::QMore(i)));
            }
            hits.push((place, Hit::QTile(i)));
        }
        if m.qland.as_ref().is_some_and(|(nm, _)| nm == tl.name) {
            on_top = Some((i, r));
            continue;
        }
        let here = matches!(m.hover, Some(Hit::QTile(j)) | Some(Hit::QMore(j)) if j == i) && carried.is_none();
        let hk = m.fx.get(&format!("qhv:{}", tl.name), if here { 1.0 } else { 0.0 }, 0.12);
        let mk = m.fx.get(&format!("qmh:{}", tl.name), if m.hover == Some(Hit::QMore(i)) && carried.is_none() { 1.0 } else { 0.0 }, 0.12);
        let pressed = matches!(m.pressed, Some(Hit::QTile(j)) | Some(Hit::QMore(j)) if j == i) && carried.is_none();
        let pk = m.fx.get(&format!("qpr:{}", tl.name), if pressed { 1.0 } else { 0.0 }, 0.08);
        draw_qtile(cv, t, m, tl, r, hk, mk, pk, s);
    }
    cv.unclip();
    // the page dots: the shown one is a longer pill (it stretches as the grid turns)
    for (k, dr) in gd.dots.iter().enumerate() {
        let a = m.fx.get(&format!("qdot:{k}"), if m.qtpage == k { 1.0 } else { 0.0 }, QTURN_S);
        let hv = m.fx.get(&format!("qdh:{k}"), if m.hover == Some(Hit::QDot(k)) { 1.0 } else { 0.0 }, 0.12);
        let (w, h) = ((5.0 + 9.0 * a) * s, 5.0 * s);
        let c = t.text3.a(0.55 + 0.35 * hv).mix(t.accent, a);
        cv.fill_round(R::new(dr.cx() - w / 2.0, dr.cy() - h / 2.0, w, h), h / 2.0, c);
        hits.push((*dr, Hit::QDot(k)));
    }
    if let Some((i, r)) = on_top {
        draw_qtile_lifted(cv, t, m, &tiles[i], r, lift, s);
    }
    y = gd.r.b() + if gd.pages > 1 { QDOTS_H * s } else { 0.0 } + 10.0 * s;
    m.qgrid = gd;
    y = crate::qextra::draw_power_mode_row(cv, t, m, ix, iw, y, &mut hits, s);
    let mut srs = vec![];
    let knob: Vec<f32> = (0..2).map(|k| m.fx.get(&format!("qsl:{k}"), if m.hover == Some(Hit::QSlider(k)) || m.pressed == Some(Hit::QSlider(k)) { 1.0 } else { 0.0 }, 0.12)).collect();
    let sound_k = m.fx.get("qsm", if m.hover == Some(Hit::QSoundMore) { 1.0 } else { 0.0 }, 0.12);
    let mute_k = m.fx.get("qmt", if m.hover == Some(Hit::QMute) || m.pressed == Some(Hit::QMute) { 1.0 } else { 0.0 }, 0.12);
    let mut slider = |y: f32, gl: u32, v: u32, idx: usize, mute_hit: bool, muted: bool| {
        let kr = 9.0 + 2.0 * knob[idx.min(1)];
        let gr = R::new(ix - 2.0 * s, y + 2.0 * s, 28.0 * s, 28.0 * s);
        if mute_hit {
            if mute_k > 0.001 {
                cv.fill_round(gr, 8.0 * s, t.hover.a(t.hover.3 * mute_k));
            }
            hits.push((gr, Hit::QMute));
        }
        cv.glyph(gl, R::new(ix, y, 24.0 * s, 32.0 * s), 15.0 * s, if muted { t.danger } else { t.text });
        let tr = R::new(ix + 36.0 * s, y + 14.0 * s, iw - 104.0 * s, 4.0 * s);
        cv.fill_round(tr, 2.0 * s, t.track);
        let fx = tr.w * (v.min(100) as f32 / 100.0);
        cv.fill_round(R::new(tr.x, tr.y, fx, tr.h), 2.0 * s, t.accent);
        cv.circle(tr.x + fx, tr.cy(), kr * s, if t.dark { crate::gfx::C::hex(0x2A323C) } else { crate::gfx::C::hex(0xF3F6F9) }, true, 0.0);
        cv.circle(tr.x + fx, tr.cy(), kr * s, t.tile_border, false, 1.0);
        cv.circle(tr.x + fx, tr.cy(), (kr - 4.5) * s, t.accent, true, 0.0);
        cv.text(&v.to_string(), R::new(tr.r() + 8.0 * s, y, 36.0 * s, 32.0 * s), 12.5 * s, 500, Align::Right, t.text2);
        let hr = R::new(tr.x - 8.0 * s, y, tr.w + 16.0 * s, 32.0 * s);
        hits.push((hr, Hit::QSlider(idx)));
        srs.push(tr);
    };
    if let Some(bv) = m.status.brightness {
        slider(y, g::SUN, bv, 0, false, false);
        y += QSLIDER * s;
    }
    let vol_glyph = if m.status.muted { g::MUTE } else { g::VOL[3] };
    slider(y, vol_glyph, m.status.volume, 1, true, m.status.muted);
    {
        // output device, mixer: the sound page
        let ar = R::new(ix + iw - 20.0 * s, y, 20.0 * s, 32.0 * s);
        if sound_k > 0.001 {
            cv.fill_round(ar.inset(-4.0 * s, 2.0 * s), 8.0 * s, t.hover.a(t.hover.3 * sound_k));
        }
        cv.glyph(g::CHEVRON_RIGHT, ar, 10.0 * s, t.text2);
        hits.push((ar.inset(-4.0 * s, 0.0), Hit::QSoundMore));
    }
    y += QSLIDER * s;
    y = draw_bg_row(cv, t, m, icons, ix, iw, y, &mut hits, s);
    let (_ny, sr) = crate::qextra::draw_media_card(cv, t, m, icons, ix, iw, y, &mut hits, s);
    m.media_seek_r = sr;
    QuickLayout { panel, hits, sliders: srs }
}

// ---------------------------------------------------------------------------------------------------------------
// right-click menu, settings page, window previews

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAct {
    NewWindow,
    Pin,
    Unpin,
    RunAdmin,
    CloseAll,
    NewWorkspace,
    DeleteWorkspace,
    /// Windows' virtual desktops (left island "Desktops")
    NewDesk,
    CloseDesk,
    TaskView,
    /// switch the input language to this layout (HKL)
    Lang(isize),
    /// open a Windows page or URI
    Uri(&'static str),
    /// start a program (true: as administrator)
    Run(&'static str, bool),
    /// the power menu beside the Start button
    PowerMenu,
    /// lock | sleep | restart | shutdown | signout
    Power(&'static str),
    /// jump list item i of the dock menu's app
    OpenRecent(usize),
    /// full jump list item (section, item) of the dock menu's app
    OpenJump(usize, usize),
    TaskManager,
    ShowDesktop,
    /// take USB drive i out safely
    Eject(usize),
    BarSettings,
    /// a small grey title over a group of rows (not clickable)
    Head,
    /// a thin line between groups (not clickable)
    Sep,
    /// the dock app's program in File Explorer
    Locate,
    /// the dock app starts at sign-in (true: it does now)
    Startup(bool),
    /// the dock app's windows stay above the others (true: they do now)
    OnTop(bool),
    MinAll,
    ShowAll,
    /// close the dock app's windows the polite way (the app may ask to save)
    CloseWins,
    /// a Store app's own settings page
    AppSettings,
    /// pin any program (a portable .exe) picked in Windows' file picker
    PinProgram,
    /// single window preview menu actions
    WinRestore,
    WinMin,
    WinMax,
    WinOnTop(bool),
    WinClose,
}

/// Menus of the bar itself: the language list, the empty bar, the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BarMenu {
    Lang,
    Bar,
    Clock,
    /// right-click on Start: the Win+X list
    Start,
    /// its "Shut down or sign out"
    Power,
    /// right-click on network / volume / battery
    Status,
    /// the USB drives to take out
    Usb,
}

pub fn bar_menu(kind: BarMenu, m: &Model) -> Vec<(String, u32, MenuAct)> {
    match kind {
        BarMenu::Power => POWER.iter().map(|(n, gl, w)| (n.to_string(), *gl, MenuAct::Power(w))).collect(),
        BarMenu::Lang => {
            let mut v: Vec<(String, u32, MenuAct)> = m
                .layouts
                .iter()
                .map(|(hkl, lang, name)| {
                    // the exact layout of the app in front (two layouts of one language both have one mark)
                    let cur = if m.kb_hkl != 0 { *hkl == m.kb_hkl } else { rtbcore::settings::lang_mark(*lang) == m.status.kb_mark };
                    (format!("{name}  ·  {}", rtbcore::settings::lang_mark(*lang)), if cur { g::CHECK } else { 0x20 }, MenuAct::Lang(*hkl))
                })
                .collect();
            v.push(("More keyboard settings".into(), g::SETTINGS, MenuAct::Uri("ms-settings:keyboard")));
            v
        }
        BarMenu::Bar => vec![
            ("Task Manager".into(), 0xE9D9, MenuAct::TaskManager),
            ("Show desktop".into(), 0xE7F4, MenuAct::ShowDesktop),
            ("Pin a program…".into(), g::PIN, MenuAct::PinProgram),
            ("Rust Taskbar settings".into(), g::SETTINGS, MenuAct::BarSettings),
        ],
        // Windows Win+X list (useful system tools)
        BarMenu::Start => vec![
            ("Installed apps".into(), g::APPS, MenuAct::Uri("ms-settings:appsfeatures")),
            ("Power Options".into(), g::POWER, MenuAct::Uri("ms-settings:powersleep")),
            ("Event Viewer".into(), 0xE7BA, MenuAct::Run("eventvwr.msc", false)),
            ("System".into(), 0xE770, MenuAct::Uri("ms-settings:about")),
            ("Device Manager".into(), 0xE772, MenuAct::Run("devmgmt.msc", false)),
            ("Network settings".into(), g::GLOBE, MenuAct::Uri("ms-settings:network")),
            ("Disk Management".into(), 0xEDA2, MenuAct::Run("diskmgmt.msc", false)),
            ("Terminal".into(), 0xE756, MenuAct::Run("wt.exe", false)),
            ("Terminal (Admin)".into(), g::ADMIN, MenuAct::Run("wt.exe", true)),
            ("Task Manager".into(), 0xE9D9, MenuAct::TaskManager),
            ("Settings".into(), g::SETTINGS, MenuAct::Uri("ms-settings:")),
            ("File Explorer".into(), g::FOLDER, MenuAct::Run("explorer.exe", false)),
            ("Run".into(), 0xE7AC, MenuAct::Uri("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}")),
            ("Shut down or sign out".into(), g::POWER, MenuAct::PowerMenu),
        ],
        BarMenu::Status => vec![
            ("Network and internet settings".into(), g::GLOBE, MenuAct::Uri("ms-settings:network")),
            ("Sound settings".into(), g::VOL[3], MenuAct::Uri("ms-settings:sound")),
            ("Volume mixer".into(), g::VOL[2], MenuAct::Uri("ms-settings:apps-volume")),
            ("Power and battery".into(), 0xEBB5, MenuAct::Uri("ms-settings:batterysaver")),
            ("Rust Taskbar settings".into(), g::SETTINGS, MenuAct::BarSettings),
        ],
        BarMenu::Usb => m.usb.iter().enumerate().map(|(i, d)| (format!("Eject {} ({})", d.name, d.drives), 0xF847, MenuAct::Eject(i))).collect(),
        BarMenu::Clock => vec![
            ("Notifications".into(), 0xEA8F, MenuAct::Uri("ms-actioncenter:")),
            ("Adjust date and time".into(), 0xE787, MenuAct::Uri("ms-settings:dateandtime")),
            ("Notification settings".into(), g::SETTINGS, MenuAct::Uri("ms-settings:notifications")),
        ],
    }
}

/// The live meter's parts: internet speed, then one column per stat.
const NET_W: f32 = 70.0;
const STAT_W: f32 = 38.0;

/// The live meter's width (0 = off).
pub fn meter_width(m: &Model, s: f32) -> f32 {
    let n = [m.cfg.meter_cpu, m.cfg.meter_ram, m.cfg.meter_gpu].iter().filter(|b| **b).count() as f32;
    let w = if m.cfg.meter { NET_W } else { 0.0 } + n * STAT_W;
    if w == 0.0 { 0.0 } else { (w + 12.0) * s }
}

/// The rows of a dock item's menu.
pub fn dock_menu(d: &DockItem, m: &Model) -> Vec<(String, u32, MenuAct)> {
    let row = |l: &str, gl: u32, a: MenuAct| (l.to_string(), gl, a);
    let sep = || (String::new(), 0, MenuAct::Sep);
    let mut v = vec![];
    let app = d.app_id.as_ref().and_then(|id| m.apps.iter().find(|a| &a.id == id));
    let running = !d.windows.is_empty();
    let one = d.windows.len() == 1;
    // jump list sections (Pinned, custom categories, Frequent, Recent, Tasks), loaded asynchronously
    if !m.jump_sections.is_empty() {
        let mut shown_total = 0usize;
        for (si, sec) in m.jump_sections.iter().enumerate() {
            if sec.items.is_empty() || shown_total >= 12 {
                continue;
            }
            v.push(row(&sec.title, 0, MenuAct::Head));
            let glyph = if sec.title.eq_ignore_ascii_case("Pinned") {
                g::PIN
            } else if sec.title.eq_ignore_ascii_case("Tasks") {
                0xE7AC
            } else {
                g::DOC
            };
            for (ii, it) in sec.items.iter().enumerate().take(5) {
                if shown_total >= 12 {
                    break;
                }
                v.push((it.title.clone(), glyph, MenuAct::OpenJump(si, ii)));
                shown_total += 1;
            }
        }
        if shown_total > 0 {
            v.push(sep());
        }
    } else if !m.jump.is_empty() {
        v.push(row("Recent", 0, MenuAct::Head));
        for (i, (name, _)) in m.jump.iter().enumerate().take(5) {
            v.push((name.clone(), g::DOC, MenuAct::OpenRecent(i)));
        }
        v.push(sep());
    }
    // the app (no row with only its name: it did nothing anyone needs, Sajjad 2026-11-28)
    if d.app_id.is_some() {
        if running {
            v.push(row("New window", g::ADD, MenuAct::NewWindow));
        }
        // a Store app cannot be run as administrator
        if app.map_or_else(|| d.app_id.as_deref().is_some_and(|id| crate::model::admin_target(id, &[]).is_some()), |a| !a.path.is_empty() || a.desktop) {
            v.push(row("Run as administrator", g::ADMIN, MenuAct::RunAdmin));
        }
        if app.is_some_and(|a| !a.path.is_empty()) {
            v.push(row("Open file location", g::FOLDER, MenuAct::Locate));
        }
        if let Some(on) = m.dmenu.startup {
            v.push(row("Open at sign-in", 0xE7E8, MenuAct::Startup(on)));
        }
        if app.is_some_and(|a| a.packaged) {
            v.push(row("App settings", g::SETTINGS, MenuAct::AppSettings));
        }
        if d.pinned {
            v.push(row("Unpin from the bar", g::UNPIN, MenuAct::Unpin));
        } else {
            v.push(row("Pin to the bar", g::PIN, MenuAct::Pin));
        }
    }
    // its windows
    if running {
        v.push(sep());
        let all_min = d.windows.iter().all(|h| m.windows.iter().find(|w| w.hwnd == *h).is_some_and(|w| w.minimized));
        if all_min {
            v.push(row(if one { "Show window" } else { "Show all windows" }, 0xE923, MenuAct::ShowAll));
        } else {
            v.push(row(if one { "Minimize window" } else { "Minimize all windows" }, 0xE921, MenuAct::MinAll));
        }
        v.push(row("Keep on top", 0xE81E, MenuAct::OnTop(m.dmenu.on_top)));
        v.push(row(if one { "Close window" } else { "Close all windows" }, g::CLOSE, MenuAct::CloseWins));
        // Windows' own name: it ends the app at once (Sajjad 2026-11-28)
        v.push(row("End task", 0xE9D9, MenuAct::CloseAll));
    }
    while matches!(v.last(), Some((_, _, MenuAct::Sep))) {
        v.pop();
    }
    v
}

/// The rows of a workspace's menu.
pub fn ws_menu(m: &Model) -> Vec<(String, u32, MenuAct)> {
    if m.cfg.left == 1 {
        // a Windows desktop: the same things Task View offers
        let mut v = vec![("New desktop".to_string(), g::ADD, MenuAct::NewDesk)];
        if m.vdesks.len() > 1 {
            v.push(("Close desktop (windows move on)".to_string(), g::CLOSE, MenuAct::CloseDesk));
        }
        v.push(("Task view".to_string(), 0xE7C4, MenuAct::TaskView));
        return v;
    }
    let mut v = vec![("New workspace".to_string(), g::ADD, MenuAct::NewWorkspace)];
    if m.ws.list.len() > 1 {
        v.push(("Delete (windows stay)".to_string(), g::DELETE, MenuAct::DeleteWorkspace));
    }
    v
}

/// The tooltip text of a bar item (Windows shows one on every taskbar item).
pub fn tip_text(m: &Model, hit: Hit, dock: &[DockItem]) -> Option<String> {
    let st = &m.status;
    Some(match hit {
        Hit::Start => "Start".into(),
        Hit::Desk(i) => format!("Desktop {}\nRight-click: new, close, Task view", i + 1),
        Hit::DeskAdd => "New desktop".into(),
        Hit::Search => "Search".into(),
        // a folder shows its name under it: no tooltip
        Hit::Dock(d) => dock.get(d).filter(|x| x.windows.is_empty() && !x.folder)?.name.clone(),
        Hit::DockOverflow => "More apps".into(),
        Hit::Lang => {
            let name = m.layouts.iter().find(|(_, l, _)| rtbcore::settings::lang_mark(*l) == st.kb_mark).map(|x| x.2.clone()).unwrap_or_else(|| st.kb_mark.clone());
            format!("{name}\nClick to switch the language")
        }
        Hit::Quick => {
            let net = if !st.wifi_ssid.is_empty() { format!("{} · Connected", st.wifi_ssid) } else if st.online { "Network · Connected".into() } else { "Not connected".into() };
            let mut v = vec![net, format!("Volume: {}%{}", st.volume, if st.muted { " (muted)" } else { "" })];
            if st.battery.present {
                v.push(format!("Battery: {}%{}", st.battery.percent, if st.battery.charging { ", charging" } else if st.battery.on_ac { ", plugged in" } else { "" }));
            }
            v.join("\n")
        }
        Hit::Clock => {
            let mut s = format!("{}\n{}", m.clock.gregorian_long, m.clock.jalali_long);
            if st.dnd == Some(true) {
                s.push_str("\nDo not disturb: On");
            }
            s
        }
        Hit::ShowDesktop => "Show desktop".into(),
        Hit::Sign(k) => crate::signs::tip(m, k),
        Hit::Notifs => {
            let n = crate::signs::unread(m);
            if n == 1 { "1 new notification".into() } else { format!("{n} new notifications") }
        }
        Hit::Meter => "Network, CPU and memory\nClick for Task Manager".into(),
        Hit::Tray if m.sign_say.is_some() => m.sign_say.clone()?,
        Hit::Tray => "Show hidden icons".into(),
        Hit::TrayPinned(idx) => {
            let tip = m.tray.get(idx).map(|ic| ic.tip.trim()).unwrap_or("");
            if tip.is_empty() { "Tray icon".into() } else { tip.into() }
        }
        Hit::QSettings => "Taskbar settings".into(),
        _ => return None,
    })
}

/// A tooltip above `anchor` (the bar item under the pointer).
pub fn draw_tip(cv: &Canvas, t: &Theme, m: &Model, text: &str, anchor: R, w: f32, s: f32) -> R {
    let lines: Vec<&str> = text.lines().collect();
    let tw = lines.iter().map(|l| cv.measure(l, 12.0 * s, 400)).fold(0.0f32, f32::max);
    let (pw, ph) = ((tw + 24.0 * s).round(), (lines.len() as f32 * 18.0 * s + 14.0 * s).round());
    let (px, py) = pop_place(anchor, pw, ph, w, if m.scr_h > 0.0 { m.scr_h } else { 1e5 }, 10.0 * s, m.pop_edge, false, s);
    let r = R::new(px, py, pw, ph);
    glass(cv, t, r, 8.0 * s, s, None, true, m.cfg.blur);
    for (i, l) in lines.iter().enumerate() {
        cv.text_mixed(l, R::new(px + 12.0 * s, py + 7.0 * s + i as f32 * 18.0 * s, pw - 20.0 * s, 18.0 * s), 12.0 * s, if i == 0 { 500 } else { 400 }, Align::Left, if i == 0 { t.text } else { t.text2 });
    }
    r
}

/// A small glass menu rising from `anchor`.
pub fn draw_menu(cv: &Canvas, t: &Theme, m: &Model, rows: &[(String, u32, MenuAct)], anchor: R, w: f32, s: f32, hover: Option<Hit>) -> (R, Vec<(R, Hit)>) {
    // roomy rows (Sajjad 2026-11-28: the menu felt too small); as wide as the longest row needs
    let fs = 14.0 * s;
    let longest = rows.iter().map(|(l, _, _)| cv.measure(l, fs, 500)).fold(0.0f32, f32::max);
    let pw = (264.0 * s).max(longest + 88.0 * s).min(460.0 * s).round();
    let rh = (40.0 * s).round();
    let row_h = |a: &MenuAct| match a {
        MenuAct::Sep => (11.0 * s).round(),
        MenuAct::Head => (30.0 * s).round(),
        _ => rh,
    };
    let pad = 6.0 * s;
    let ph = pad * 2.0 + rows.iter().map(|r| row_h(&r.2)).sum::<f32>().max(rh);
    // beside its button, toward the middle of the screen (above it in the bottom row), never over it
    let (px, py) = pop_place(anchor, pw, ph, w, if m.scr_h > 0.0 { m.scr_h } else { 1e5 }, 12.0 * s, m.pop_edge, false, s);
    let (px, py) = to_wall(px, py, pw, ph, m.pop_isl, w, if m.scr_h > 0.0 { m.scr_h } else { 1e5 }, m.pop_edge, s);
    let panel = R::new(px, py, pw, ph);
    float_glass(cv, t, panel, 16.0 * s, s, None, m.cfg.blur);
    let mut hits = vec![];
    let mut y = py + pad;
    for (i, (label, gl, act)) in rows.iter().enumerate() {
        let r = R::new(px + pad, y, pw - 2.0 * pad, row_h(act));
        y += r.h;
        match act {
            MenuAct::Sep => {
                cv.fill(R::new(r.x + 10.0 * s, r.cy().round(), r.w - 20.0 * s, 1.0_f32.max(s).round()), t.tile_border);
                continue;
            }
            MenuAct::Head => {
                cv.text(label, R::new(r.x + 12.0 * s, r.y + 6.0 * s, r.w - 24.0 * s, r.h - 6.0 * s), 12.0 * s, 600, Align::Left, t.text2);
                continue;
            }
            _ => {}
        }
        if hover == Some(Hit::Menu(i)) {
            cv.fill_round(r, 10.0 * s, t.hover);
        }
        let c = if matches!(act, MenuAct::CloseAll | MenuAct::DeleteWorkspace | MenuAct::WinClose) { t.danger } else { t.text };
        let c = if *gl == g::CHECK { t.accent } else { c };
        cv.glyph(*gl, R::new(r.x + 10.0 * s, r.y, 22.0 * s, r.h), 15.0 * s, c);
        let on = matches!(act, MenuAct::Startup(true) | MenuAct::OnTop(true) | MenuAct::WinOnTop(true));
        cv.text(label, R::new(r.x + 42.0 * s, r.y, r.w - 52.0 * s - if on { 24.0 * s } else { 0.0 }, r.h), fs, 500, Align::Left, c);
        // an on/off row that is on: a check at its end
        if on {
            cv.glyph(g::CHECK, R::new(r.r() - 34.0 * s, r.y, 24.0 * s, r.h), 16.0 * s, t.accent);
        }
        hits.push((r, Hit::Menu(i)));
    }
    (panel, hits)
}

pub const ACCENTS: [u32; 6] = [0x4CC2FF, 0x8C9BFF, 0x5ED0A0, 0xF2B84B, 0xFF7A90, 0xC48BFF];

pub const THUMB_W: f32 = 220.0;
pub const THUMB_H: f32 = 132.0;


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slideshow_intervals_match_presets_and_allow_small_drift() {
        for (i, &(_, ms)) in BG_INTERVALS.iter().enumerate() {
            assert_eq!(bg_interval_index(ms), Some(i));
            assert_eq!(bg_interval_index(ms - 500), Some(i));
            assert_eq!(bg_interval_index(ms + 500), Some(i));
        }
        assert_eq!(bg_interval_index(0), None);
        assert_eq!(bg_interval_index(300_000), None);
    }

    fn background_hits(cv: &Canvas, t: &Theme, m: &mut Model, s: f32) -> Vec<(R, Hit)> {
        let mut icons = IconCache(HashMap::new());
        let iw = (QW - 28.0) * s;
        let mut y = 10.0;
        let mut hits = vec![];
        let visible = 276.0 * s;
        unsafe { cv.dc.BeginDraw() };
        draw_bg_page(cv, t, m, &mut icons, 10.0, iw, &mut y, visible, &mut hits, s);
        unsafe { cv.dc.EndDraw(None, None).unwrap() };
        let bottom = 10.0 + visible.max(bg_page_h(m, iw, s));
        assert_eq!(y, bottom);
        let fit: Vec<_> = hits.iter().filter(|h| matches!(h.1, Hit::QBgFitTo(_))).collect();
        assert_eq!(fit.len(), 6);
        for (r, _) in fit {
            assert_eq!(r.b(), bottom - 7.0 * s);
        }
        hits
    }

    #[test]
    fn slideshow_fits_three_frozen_folders_and_every_preset() {
        let dev = Dev::new().unwrap();
        let cv = Canvas::new(&dev).unwrap();
        let _target = Offscreen::new(&cv, 720, 900).unwrap();
        let mut m = Model::new(Config::default());
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let dirs = [dir.to_owned(), dir.join("src"), dir.join("src/startmenu"), dir.parent().unwrap().to_owned()];
        m.bg_view = Some(true);
        m.status.background.slideshow_tick_ms = 1_800_000;
        for active in [false, true] {
            let t = Theme::new(active, 0x387BDF, 50, 70);
            m.status.background.slideshow = active;
            for n in 0..=4 {
                m.bg_folders = dirs[..n].iter().map(|p| p.display().to_string()).collect();
                let count = n.min(3);
                m.status.background.folder = m.bg_folders[..count].last().cloned().unwrap_or_default();
                for s in [1.0, 1.25, 1.5, 1.75, 2.0] {
                    let full = bg_page_h(&m, (QW - 28.0) * s, s);
                    assert!(full <= 274.0 * s);
                    let controls = BG_BODY_TOP + BG_GAP + BG_EVERY_H + BG_GAP + BG_FIT_BLOCK;
                    assert_eq!(full, bg_slide_h(count, s) + controls * s);
                    let hits = background_hits(&cv, &t, &mut m, s);
                    assert_eq!(hits.iter().any(|h| h.1 == Hit::QBgNext), active);
                    assert_eq!(hits.iter().filter(|h| h.1 == Hit::QBgPick).count(), if n == 0 { 2 } else { 1 });
                    let cards: Vec<_> = hits.iter().filter(|h| matches!(h.1, Hit::QBgFolder(_))).collect();
                    assert_eq!(cards.len(), count);
                    for (i, (r, hit)) in cards.iter().enumerate() {
                        assert_eq!(*hit, Hit::QBgFolder(i));
                        assert!(i == 0 || r.y > cards[i - 1].0.b());
                        assert_eq!(m.fx.peek(&format!("bgf:{i}:a")), if active && i + 1 == count { 1.0 } else { 0.0 });
                    }
                    let last = hits.iter().rev().find(|h| matches!(h.1, Hit::QBgFolder(_) | Hit::QBgPick)).unwrap().0;
                    let every: Vec<_> = hits.iter().filter_map(|&(r, hit)| match hit {
                        Hit::QBgInterval(ms) => Some((r, ms)),
                        _ => None,
                    }).collect();
                    assert_eq!(every.iter().map(|h| h.1).collect::<Vec<_>>(), [60_000, 600_000, 1_800_000, 3_600_000, 21_600_000, 86_400_000]);
                    assert_eq!(m.fx.peek("bgint"), 2.0);
                    assert!(every.windows(2).all(|w| w[0].0.y == w[1].0.y && w[0].0.r() <= w[1].0.x + 0.001));
                    let fit = hits.iter().find(|h| matches!(h.1, Hit::QBgFitTo(_))).unwrap().0;
                    assert!(last.b() < every[0].0.y && every[0].0.b() < fit.y - 20.0 * s);
                }
            }
        }
    }

    #[test]
    fn recent_pictures_fill_three_rows_then_scroll_with_browse_and_ai() {
        let dev = Dev::new().unwrap();
        let cv = Canvas::new(&dev).unwrap();
        let _target = Offscreen::new(&cv, 720, 900).unwrap();
        let t = Theme::new(false, 0x387BDF, 50, 70);
        let mut m = Model::new(Config::default());
        m.bg_view = Some(false);
        // Existing files stand in for saved paths. The async thumbnail loader is off in this test.
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let files: Vec<_> = src.read_dir().unwrap().map(|p| p.unwrap().path()).filter(|p| p.is_file())
            .take(14).map(|p| p.display().to_string()).collect();
        for n in [0, 1, 6, 7, 10, 11, 14] {
            m.cfg.wallpaper_history = files[..n].to_vec();
            m.status.background.current = m.cfg.wallpaper_history.last().cloned().unwrap_or_default();
            for s in [1.0, 1.25, 1.5, 1.75, 2.0] {
                let full = bg_page_h(&m, (QW - 28.0) * s, s);
                assert_eq!(full > 276.0 * s, n > 10);
                let hits = background_hits(&cv, &t, &mut m, s);
                assert!(!hits.iter().any(|h| matches!(h.1, Hit::QBgInterval(_))));
                for (i, path) in files[..n].iter().enumerate() {
                    assert_eq!(m.fx.peek(&format!("bgpic:{path}")), if i + 1 == n { 1.0 } else { 0.0 });
                }
                let cells: Vec<_> = hits.iter().filter(|h| matches!(h.1, Hit::QBgThumb(_) | Hit::QBgPick | Hit::QAiOpen)).collect();
                assert_eq!(cells.len(), n + 2);
                for (i, (r, hit)) in cells.iter().enumerate() {
                    assert_eq!(*hit, if i < n { Hit::QBgThumb(i) } else if i == n { Hit::QBgPick } else { Hit::QAiOpen });
                    assert_eq!(r.y, cells[i / 4 * 4].0.y);
                    assert!(i < 4 || r.y > cells[i - 4].0.b());
                }
                let fit = hits.iter().find(|h| matches!(h.1, Hit::QBgFitTo(_))).unwrap().0;
                assert!(cells.last().unwrap().0.b() < fit.y - 20.0 * s);
            }
        }

        // Exercise the panel's scroll clamp and hit clipping at the end of the fourth row.
        m.qpage = QPage::Background;
        m.qscroll = 1000.0;
        let mut icons = IconCache(HashMap::new());
        let panel = R::new(0.0, 0.0, QW, 276.0 + 110.0);
        m.bg_folders = [src.clone(), src.join("startmenu"), src.parent().unwrap().to_owned()]
            .map(|p| p.display().to_string()).to_vec();
        for slide in [false, true] {
            m.bg_view = Some(slide);
            unsafe { cv.dc.BeginDraw() };
            let page = crate::qpages::draw_qpage(&cv, &t, &mut m, &mut icons, panel, 1.0);
            unsafe { cv.dc.EndDraw(None, None).unwrap() };
            assert_eq!(m.qscroll, if slide { 0.0 } else { bg_page_h(&m, QW - 28.0, 1.0) - 276.0 });
            assert_eq!(page.hits.iter().filter(|h| matches!(h.1, Hit::QBgFitTo(_)) && h.0.h == 24.0).count(), 6);
            assert_eq!(page.hits.iter().any(|h| h.1 == Hit::QBgMode(1)), slide);
        }
    }

    #[test]
    fn a_folder_says_its_name_and_where_it_lies() {
        let (n, w) = folder_parts(r"C:\Users\Me\Pictures\Walls");
        assert_eq!(n, "Walls");
        assert_eq!(w, [r"C:\Users\Me\Pictures", "C:\\\u{2026}\\Me\\Pictures", "C:\\\u{2026}\\Pictures"]);
        let (n, w) = folder_parts(r"D:\Wallpapers\");
        assert_eq!((n.as_str(), w), ("Wallpapers", vec![r"D:\".to_string()]));
        let (n, w) = folder_parts(r"E:\");
        assert_eq!((n.as_str(), w.len()), (r"E:", 0));
        let (n, w) = folder_parts(r"\\nas\share\pics");
        assert_eq!((n.as_str(), w), ("pics", vec![r"\\nas\share".to_string()]));
    }

    #[test]
    fn unread_count_requires_a_numeric_telegram_title() {
        let mut w = rtbcore::winlist::WinInfo { exe: r"C:\Apps\Telegram.exe".into(), title: "Telegram (45670)".into(), ..Default::default() };
        assert_eq!(count_text(telegram_count(&w).unwrap()), "45K");
        assert_eq!(count_text(5), "5");
        for title in ["Telegram", "Telegram (0)", "Chat (42)", "Telegram (45) - Channel", "Telegram (+6)"] {
            w.title = title.into();
            assert_eq!(telegram_count(&w), None);
        }
        w.exe = "Other.exe".into();
        w.title = "Telegram (123)".into();
        assert_eq!(telegram_count(&w), None);
    }

    #[test]
    fn magnifier_never_outgrows_its_window() {
        // any pointer place, any gap between the tile groups: the island's ends stay inside mag_reach
        let tile = 44.0f32;
        for gap in [0.0f32, 13.0, 40.0] {
            for n in 1..=18usize {
                for step in 0..400 {
                    let px = -200.0 + step as f32 * 3.1;
                    let extra: f32 = (0..n).map(|i| {
                        let c = i as f32 * tile + tile / 2.0 + if i >= n / 2 { gap } else { 0.0 };
                        (mag_scale((px - c).abs() / (MAG_SPAN * tile), 1.0) - 1.0) * tile
                    }).sum();
                    assert!(extra / 2.0 + 1.0 <= mag_reach(tile), "n {n} px {px} extra {extra}");
                }
            }
        }
    }
    #[test]
    fn plates_follow_the_islands() {
        let mut l = BarLayout { apps_isl: R::new(700.0, 8.0, 400.0, 54.0), status_isl: R::new(1400.0, 8.0, 500.0, 54.0), ..Default::default() };
        l.acts.push(R::new(1200.0, 14.0, 150.0, 42.0));
        assert_eq!(l.plates(1.0).len(), l.islands().len());
        assert_eq!(l.plates(1.0)[0], Some((l.apps_isl, 18.0)));
        assert_eq!(l.plates(1.0)[2], Some((l.acts[0], 21.0)));
        // the folded handle draws no glass
        l.handle[STATUS] = true;
        assert_eq!(l.plates(1.0)[1], None);
        // a narrow island never gets a radius wider than itself
        l.handle[STATUS] = false;
        l.status_isl.w = 20.0;
        assert_eq!(l.plates(1.0)[1], Some((l.status_isl, 10.0)));
    }
    #[test]
    fn sliding_islands_end_at_the_screen_edge() {
        // a 1600 x 70 strip: the apps island halfway down, the status island halfway out to the right
        let mut l = BarLayout { apps_isl: R::new(600.0, 40.0, 400.0, 54.0), status_isl: R::new(1400.0, 8.0, 500.0, 54.0), bounds: (1600.0, 70.0), ..Default::default() };
        let w = l.islands();
        assert_eq!(w[0], R::new(600.0, 40.0, 400.0, 30.0), "the window ends at the bottom");
        assert_eq!(w[1], R::new(1400.0, 8.0, 200.0, 54.0), "and at the right edge");
        // the glass plate is the whole island (it goes on past the edge, hidden there)
        assert_eq!(l.plates(1.0)[0], Some((l.apps_isl, 18.0)));
        assert_eq!(l.apps_index(), Some(0));
        // the left island slid out of the screen entirely: its window keeps one pixel at the edge (the
        // windows never change places while islands slide)
        l.ws_isl = R::new(-300.0, 8.0, 200.0, 54.0);
        assert_eq!(l.islands()[0], R::new(0.0, 8.0, 1.0, 1.0));
        assert_eq!(l.apps_index(), Some(1));
        // turned off and gone: no window
        l.ws_isl = R::default();
        assert_eq!(l.islands().len(), 2);
        assert_eq!(l.apps_index(), Some(0));
        // its handle at the left edge is a window again
        l.ws_isl = R::new(0.0, 8.0, 12.0, 62.0);
        l.handle[LEFT] = true;
        assert_eq!(l.islands().len(), 3);
        assert_eq!(l.plates(1.0)[0], None);
        assert_eq!(l.apps_index(), Some(1));
        assert_eq!(l.isl(LEFT), l.ws_isl);
    }
    #[test]
    fn every_bar_item_has_its_island() {
        assert_eq!(hit_island(&Hit::Desk(0)), Some(LEFT));
        assert_eq!(hit_island(&Hit::Dock(3)), Some(APPS));
        assert_eq!(hit_island(&Hit::Start), Some(APPS));
        assert_eq!(hit_island(&Hit::QSettings), Some(STATUS));
        assert_eq!(hit_island(&Hit::Activity(0)), None);
    }
    #[test]
    fn activity_labels() {
        let now = std::time::Instant::now();
        let a = rtbcore::progress::Activity { name: "AIVA".into(), value: Some(0.3), detail: String::new(), state: rtbcore::progress::State::Running, error: String::new(), log: String::new(), started: now, updated: now, hovered: false };
        assert_eq!(activity_label(&a), "AIVA 30%");
        let d = rtbcore::progress::Activity { state: rtbcore::progress::State::Done, ..a.clone() };
        assert_eq!(activity_label(&d), "AIVA done");
    }

    /// A bar laid out on a 1920 x 1080 screen at 100 %, with `n` pinned apps (None: no graphics device here).
    fn laid(cfg: Config, n: usize, mag: Option<(f32, f32)>) -> Option<(BarLayout, Vec<DockItem>)> {
        let dev = Dev::new().ok()?;
        let cv = Canvas::new(&dev).ok()?;
        let mut m = Model::new(cfg);
        m.status.battery.present = true;
        let dock: Vec<DockItem> = (0..n).map(|i| DockItem { key: format!("k{i}"), name: format!("App {i}"), pinned: true, app_id: Some(format!("a{i}")), ..Default::default() }).collect();
        let mo = Motion { mag, ..Default::default() };
        Some((layout_bar(&cv, &m, &dock, 1920.0, 1080.0, 1.0, &mo), dock))
    }
    fn inside(outer: R, r: R) -> bool {
        r.x >= outer.x - 0.5 && r.y >= outer.y - 0.5 && r.r() <= outer.r() + 0.5 && r.b() <= outer.b() + 0.5
    }

    #[test]
    fn islands_touch_their_edge_and_stand_upright_at_the_sides() {
        let (w, h) = (1920.0, 1080.0);
        for k in [LEFT, APPS, STATUS] {
            for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                let mut cfg = Config::default();
                cfg.isl_pos[k] = Some((edge, 0.5));
                let Some((l, _)) = laid(cfg, 8, None) else { return };
                let r = l.isl(k);
                assert_eq!(l.edge[k], edge);
                match edge {
                    Edge::Left => assert_eq!(r.x, EDGE),
                    Edge::Right => assert_eq!(r.r(), w - EDGE),
                    Edge::Top => assert_eq!(r.y, EDGE),
                    Edge::Bottom => assert_eq!(r.b(), h - EDGE),
                }
                if edge.vertical() {
                    assert_eq!(r.w, ISL_H, "island {k} at {edge:?}: as wide as the bar is tall");
                    assert!(r.h > r.w, "island {k} at {edge:?} stands upright: {r:?}");
                    assert!((r.cy() - h / 2.0).abs() <= 1.0, "centred on its edge: {r:?}");
                } else {
                    assert!((r.cx() - w / 2.0).abs() <= 1.0, "island {k} centred on its edge: {r:?}");
                }
                // every item of the island is inside it, and upright ones are stacked top to bottom
                let items: Vec<R> = l.hits.iter().filter(|(_, hh)| hit_island(hh) == Some(k)).map(|(r, _)| *r).collect();
                assert!(!items.is_empty());
                assert!(items.iter().all(|it| inside(r, *it)), "island {k} at {edge:?}: {items:?} in {r:?}");
                if edge.vertical() {
                    assert!(items.windows(2).all(|p| p[1].y >= p[0].b() - 0.5), "island {k} at {edge:?} top to bottom: {items:?}");
                }
            }
        }
        // the status island upright: the clock and the network have their own rows; no gear there any more (the
        // bar's settings open from the bar's menu)
        let mut cfg = Config::default();
        cfg.isl_pos[STATUS] = Some((Edge::Right, 0.5));
        let Some((l, _)) = laid(cfg, 3, None) else { return };
        for want in [Hit::Tray, Hit::Lang, Hit::Quick, Hit::Clock] {
            let r = l.hits.iter().find(|(_, hh)| *hh == want).map(|(r, _)| *r).unwrap();
            assert!(r.w >= ISL_H - 10.0 && r.h >= 26.0, "{want:?} {r:?}");
        }
        assert!(!l.hits.iter().any(|(_, hh)| *hh == Hit::QSettings));
        // the usual bottom row is as before: the apps island centred, the status island at the right end
        let Some((l, _)) = laid(Config::default(), 8, None) else { return };
        assert_eq!(l.edge, [Edge::Bottom; 3]);
        assert!((l.apps_isl.cx() - w / 2.0).abs() <= 1.0);
        assert_eq!(l.status_isl.r(), w - EDGE);
        assert_eq!(l.apps_isl.b(), h - EDGE);
    }

    #[test]
    fn the_magnifier_stays_on_the_screen_and_grows_away_from_the_wall() {
        let (w, h) = (1920.0, 1080.0);
        for (edge, at) in [(Edge::Bottom, 0.0), (Edge::Bottom, 1.0), (Edge::Top, 0.0), (Edge::Left, 0.0), (Edge::Left, 1.0), (Edge::Right, 0.5), (Edge::Right, 1.0)] {
            let mut cfg = Config::default();
            cfg.isl_pos[APPS] = Some((edge, at));
            let Some((rest, _)) = laid(cfg.clone(), 10, None) else { return };
            // the pointer on each tile in turn
            for (tr, _) in rest.hits.iter().filter(|(_, hh)| matches!(hh, Hit::Dock(_))) {
                let p = rest.along(APPS, tr.cx(), tr.cy());
                let (l, _) = laid(cfg.clone(), 10, Some((p, 1.0))).unwrap();
                assert!(l.mag_on);
                let a = l.apps_isl;
                assert!(a.x >= EDGE - 0.5 && a.y >= EDGE - 0.5 && a.r() <= w - EDGE + 0.5 && a.b() <= h - EDGE + 0.5, "{edge:?} {at}: the grown island {a:?} leaves the screen");
                // the island's window (made once, at rest) holds the grown island and every grown icon
                let win = rest.mag_window(1.0);
                let win = R::new(win.x.max(0.0), win.y.max(0.0), win.r().min(w) - win.x.max(0.0), win.b().min(h) - win.y.max(0.0));
                assert!(inside(win, a), "{edge:?} {at}: {a:?} outside its window {win:?}");
                for (r, hh) in &l.hits {
                    let Hit::Dock(i) = hh else { continue };
                    let g = l.mag_icon(*r, *i, 1.0);
                    assert!(inside(win, g), "{edge:?} {at}: icon {g:?} outside {win:?}");
                    // its wall side stays where it is at rest
                    let base = icon_rect(*r, edge, (ICON * (l.tile / TILE)).round(), 1.0);
                    match edge {
                        Edge::Bottom => assert!((g.b() - base.b()).abs() < 1.0),
                        Edge::Top => assert!((g.y - base.y).abs() < 1.0),
                        Edge::Left => assert!((g.x - base.x).abs() < 1.0),
                        Edge::Right => assert!((g.r() - base.r()).abs() < 1.0),
                    }
                }
            }
        }
    }

    #[test]
    fn pages_open_beside_their_island() {
        let (w, h, s) = (1920.0, 1080.0, 1.0);
        // upright at the left: to its right, centred on it, whole on the screen
        let a = R::new(8.0, 400.0, 54.0, 300.0);
        assert_eq!(pop_place(a, 300.0, 200.0, w, h, 10.0, Edge::Left, false, s), (72.0, 450.0));
        // at the right, near the bottom: to its left, pushed up onto the screen
        let a = R::new(1858.0, 900.0, 54.0, 170.0);
        assert_eq!(pop_place(a, 300.0, 400.0, w, h, 10.0, Edge::Right, false, s), (1548.0, 672.0));
        // in the bottom row: above it; at the top: under it; the status island's pages line up with its right end
        let a = R::new(1500.0, 1018.0, 400.0, 54.0);
        assert_eq!(pop_place(a, 336.0, 300.0, w, h, 10.0, Edge::Bottom, true, s), (1564.0, 708.0));
        let a = R::new(1500.0, 8.0, 400.0, 54.0);
        assert_eq!(pop_place(a, 336.0, 300.0, w, h, 10.0, Edge::Top, true, s), (1564.0, 72.0));
        // the status island at the right wall: its pages end where it ends (not at the clock 45 px before)
        let isl = R::new(1500.0, 1018.0, 412.0, 54.0);
        assert_eq!(to_wall(1530.0, 700.0, 340.0, 300.0, isl, w, h, Edge::Bottom, s), (1572.0, 700.0));
        // at the left wall the left ends meet; away from the walls nothing changes
        assert_eq!(to_wall(40.0, 700.0, 340.0, 300.0, R::new(8.0, 1018.0, 300.0, 54.0), w, h, Edge::Bottom, s), (8.0, 700.0));
        assert_eq!(to_wall(900.0, 700.0, 340.0, 300.0, R::new(800.0, 1018.0, 300.0, 54.0), w, h, Edge::Bottom, s), (900.0, 700.0));
        // upright at the right wall, at the bottom corner: the page's bottom meets the island's
        assert_eq!(to_wall(1500.0, 500.0, 340.0, 300.0, R::new(1858.0, 760.0, 54.0, 312.0), w, h, Edge::Right, s), (1500.0, 772.0));
        assert_eq!(to_wall(1500.0, 500.0, 340.0, 300.0, R::default(), w, h, Edge::Right, s), (1500.0, 500.0));
        // the full-width bar is flush with the wall: its pages keep 8 px
        assert_eq!(to_wall(1530.0, 700.0, 340.0, 300.0, R::new(1400.0, 1032.0, 520.0, 48.0), w, h, Edge::Bottom, s), (1572.0, 700.0));
        // a menu at the screen's corner never leaves it
        let a = R::new(0.0, 1018.0, 40.0, 40.0);
        assert_eq!(pop_place(a, 200.0, 100.0, w, h, 12.0, Edge::Bottom, false, s).0, 8.0);
        // the open marks sit at the wall side of a tile
        let t = R::new(100.0, 100.0, 44.0, 44.0);
        assert_eq!(wall_mark(t, Edge::Bottom, 0.0, 16.0, 3.0, 4.0), R::new(114.0, 138.5, 16.0, 3.0));
        assert_eq!(wall_mark(t, Edge::Left, 0.0, 16.0, 3.0, 4.0), R::new(102.5, 114.0, 3.0, 16.0));
        assert_eq!(wall_mark(t, Edge::Right, 5.5, 3.0, 3.0, 4.0).x, 138.5);
    }
}
