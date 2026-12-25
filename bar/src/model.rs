//! What the bar shows: settings (bar.json), apps and pins, windows grouped into dock items, status snapshot,
//! clock, meter history, live activities, media, launcher state.
pub use crate::startcfg::*;
use rtbcore::apps::App;
use rtbcore::icons::Image;
use rtbcore::winlist::WinInfo;
use rtbcore::*;
use crate::gfx::R;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};

/// A VPN app connecting or disconnecting now (its own command line runs on a worker): (its tile name, connecting
/// (true) or disconnecting, since when). One switch at a time.
pub static VPN_BUSY: std::sync::Mutex<Option<(&'static str, bool, std::time::Instant)>> = std::sync::Mutex::new(None);
/// The VPN tile whose last switch failed (shown on it until the next click, or until the app gets there anyway).
pub static VPN_FAILED: std::sync::Mutex<Option<(&'static str, bool)>> = std::sync::Mutex::new(None);

/// Is the VPN tile `name` switching now? Some(connecting) while it is, with the time it started.
pub fn vpn_busy(name: &str) -> Option<(bool, std::time::Instant)> {
    VPN_BUSY.lock().ok().and_then(|g| g.filter(|b| b.0 == name).map(|b| (b.1, b.2)))
}

#[derive(Clone, Debug, PartialEq)]
pub enum ThemeMode {
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub theme: ThemeMode,
    /// None = Windows' accent colour
    pub accent: Option<u32>,
    /// the live meter, each part on its own switch (Sajjad 2026-11-28): internet speed, CPU, memory, GPU
    pub meter: bool,
    pub meter_cpu: bool,
    pub meter_ram: bool,
    pub meter_gpu: bool,
    /// launcher in the middle of the screen (default) or rising from the bar
    pub launcher_center: bool,
    pub pins: Vec<String>,
    /// the bar's pins were set once (empty on purpose stays empty; only a first run gets the default pins)
    pub pins_set: bool,
    /// backdrop blur behind the glass: on when `transp` > 0 (kept in step with it)
    pub blur: bool,
    /// Transparency, 0..100 % (slider): 0 is solid (no blur behind), 100 the clearest glass
    pub transp: u8,
    /// Colour strength, 0..100 % (slider): how much the accent colours the glass (0 is grey)
    pub strength: u8,
    /// the left island: 0 workspaces, 1 Windows' virtual desktops, 2 nothing
    pub left: u8,
    /// what the left island held before it was turned off (it comes back with that): 0 or 1
    pub left_was: u8,
    /// what a maximized app does with the bar (Sajjad 2026-12-01: one setting with two modes; it replaced the
    /// per-island auto-hide, the full-width bar's Shown / Auto-hide and "Islands: Hide / Keep shown"):
    /// MAX_FULL = the app takes the whole screen, the bar goes away and comes back at the screen edge;
    /// MAX_RESERVE = maximized windows end above the bar (work area kept free), the strip under the islands is
    /// filled with a blurred copy of the app's colours. With no maximized app the islands float as always.
    pub max_mode: u8,
    /// app icons grow under the pointer (like the macOS Dock)
    pub magnify: bool,
    /// one bar across the whole screen, like Windows' (the islands meet, square ends); else floating islands
    pub full: bool,
    /// the apps (with Start and Search) at the left, like Windows' "Left" alignment; else centred
    pub apps_left: bool,
    /// workspace names, in order
    pub workspaces: Vec<String>,
    /// the Start page's pinned area (0.4.17, Sajjad 2026-12-01: Windows 10 style): named groups, each holding
    /// folders ("folder:<name>") and single apps side by side, in the user's order (None until first set: then the
    /// default groups are made)
    pub start_groups: Option<Vec<(String, Vec<String>)>>,
    /// folders on the Start page: (name, app ids); a folder sits in a group as "folder:<name>"
    pub start_folders: Vec<(String, Vec<String>)>,
    /// each folder's size (catalog::SMALL 1 cell, MEDIUM 2 x 2, LARGE 3 x 3; none saved = small)
    pub folder_size: HashMap<String, u8>,
    /// the one-time "Sort into folders" of an existing profile was done for this layout version (SORT_V)
    pub start_sorted: u32,
    /// the Start page's layout (Sajjad 2026-11-30: «بتونه layout رو تغییر بده»): the right column's sections in the
    /// user's order (SEC_FREQ, SEC_RECENT, SEC_PINNED; empty = the default order), the sections he hid (SEC_FREQ,
    /// SEC_RECENT, SEC_ALL for the All apps column; Frequent and Recently added are hidden at first), the All apps
    /// column at the right
    pub start_order: Vec<String>,
    pub start_hidden: Vec<String>,
    pub home_initialized: bool,
    pub start_all_right: bool,
    /// the way back to DWM's own acrylic (blur over the whole window rectangle, square corners): only set by
    /// hand in bar.json ("old_glass": true) should the backdrop visual ever fail on a PC
    pub old_glass: bool,
    /// the Quick Settings tiles in the user's order (tile names; empty = the default order), six to a page
    pub quick_order: Vec<String>,
    /// tray icons pinned outside the chevron on the status island (by TrayIcon::stable_key())
    pub tray_pins: Vec<String>,
    /// thin Show Desktop strip at the end of the bar (G16)
    pub show_desktop: bool,
    /// always auto-hide the bar even without a maximized app (G14)
    pub auto_hide: bool,
    /// place the full-width bar at the top edge instead of bottom (G14)
    pub full_top: bool,
    /// never combine taskbar buttons (show one labeled button per open window) (G14)
    pub never_combine: bool,
    /// icon size density: 0 = small, 1 = normal (default), 2 = large (G14)
    pub icon_size: u8,
    /// each island (LEFT, APPS, STATUS) where the user dragged it: the screen edge it touches and its centre along
    /// that edge, as a part of the edge's length (None: its usual place in the bottom row). At the left or right
    /// edge it stands upright (Sajjad 2026-11-30). A moved island stays out, also over a maximized app
    pub isl_pos: [Option<(Edge, f32)>; 3],
    /// what the user changed about the Start page (startcfg.rs)
    pub st: StartOpts,
    /// the clock's form, the small signs, an app's call (barmore.rs)
    pub more: crate::barmore::BarMore,
}

/// The screen edge an island touches. At the left and right edges an island stands upright (its items top to
/// bottom), like a dock on that wall.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl Edge {
    pub fn vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
    pub fn name(self) -> &'static str {
        match self {
            Edge::Bottom => "bottom",
            Edge::Top => "top",
            Edge::Left => "left",
            Edge::Right => "right",
        }
    }
    pub fn from_name(s: &str) -> Option<Edge> {
        [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right].into_iter().find(|e| e.name() == s)
    }
    /// The way out of the wall, into the screen: (dx, dy).
    pub fn out(self) -> (f32, f32) {
        match self {
            Edge::Bottom => (0.0, -1.0),
            Edge::Top => (0.0, 1.0),
            Edge::Left => (1.0, 0.0),
            Edge::Right => (-1.0, 0.0),
        }
    }
}

/// Where an island let go at the point (x, y) of a w x h screen goes: the nearest edge, and the point's place
/// along it (a part of its length). Near the middle of an edge it holds the middle (easy to centre again).
pub fn snap_to_edge(x: f32, y: f32, w: f32, h: f32) -> (Edge, f32) {
    let (x, y) = (x.clamp(0.0, w), y.clamp(0.0, h));
    let d = [(Edge::Bottom, h - y), (Edge::Top, y), (Edge::Left, x), (Edge::Right, w - x)];
    let edge = d.iter().copied().fold((Edge::Bottom, f32::MAX), |a, b| if b.1 < a.1 { b } else { a }).0;
    let (at, len) = if edge.vertical() { (y, h) } else { (x, w) };
    let mut k = (at / len.max(1.0)).clamp(0.0, 1.0);
    if ((k - 0.5) * len).abs() < 12.0 {
        k = 0.5;
    }
    (edge, k)
}

/// Maximized apps: the bar makes way (the app takes the whole screen) / the bar keeps its strip free.
pub const MAX_FULL: u8 = 0;
pub const MAX_RESERVE: u8 = 1;

impl Config {
    /// Does the bar keep its strip of the screen free (maximized windows end above it)? "Reserve space".
    pub fn reserves(&self) -> bool {
        !self.auto_hide && self.max_mode == MAX_RESERVE
    }

    /// Does island `k` go away while an app is maximized on its monitor ("Full screen") or in always-auto-hide?
    pub fn gives_way(&self, k: usize) -> bool {
        self.auto_hide || (self.max_mode == MAX_FULL && (self.full || self.isl_pos[k].is_none()))
    }
}

/// The alphabetical list is one click away, with an optional permanent column.
pub fn default_hidden() -> Vec<String> {
    vec![SEC_ALL.to_string()]
}

/// A folder's size as a file keeps it. Files from before 0.4.20 know only small, medium (2 x 2) and large (3 x 3): a
/// topic folder still at the size the app gave it is Automatic now, a large one shows as many apps as it did.
fn size_from_json(f: &Value, old_file: bool) -> Option<(String, u8)> {
    let name = f["name"].as_str()?;
    let n = f["apps"].as_array().map(Vec::len).unwrap_or(0);
    if let Some(c) = f["cols"].as_u64() {
        return Some((name.to_string(), if c == 0 { AUTO } else { (c as u8 - 1).min(SIZE_MAX) }));
    }
    let k = size_of_name(f["size"].as_str()?)?;
    let topic = rtbcore::catalog::topic_order().into_iter().find(|t| t.eq_ignore_ascii_case(name));
    let k = match topic {
        Some(t) if old_file && rtbcore::catalog::default_size(t, n) == k => AUTO,
        _ if k == 2 && n > 6 => 3,
        _ => k,
    };
    Some((name.to_string(), k))
}

impl Default for Config {
    fn default() -> Self {
        Config { theme: ThemeMode::Auto, accent: None, meter: true, meter_cpu: false, meter_ram: false, meter_gpu: false, launcher_center: true, pins: vec![], pins_set: false, blur: true, transp: 70, strength: 50, left: 0, left_was: 0, max_mode: MAX_FULL, magnify: true, full: false, apps_left: false, workspaces: vec!["Main".into()], start_groups: None, start_folders: vec![], folder_size: HashMap::new(), start_sorted: 0, start_order: vec![], start_hidden: default_hidden(), home_initialized: false, start_all_right: false, old_glass: false, quick_order: vec![], tray_pins: vec![], show_desktop: true, auto_hide: false, full_top: false, never_combine: false, icon_size: 1, isl_pos: [None; 3], st: StartOpts::default(), more: Default::default() }
    }
}

fn cfg_path() -> std::path::PathBuf {
    util::data_dir().join("bar.json")
}

impl Config {
    pub fn load() -> (Config, bool) {
        let path = cfg_path();
        // a file held open by another program for a moment (a virus scan at sign-in) is tried again; a broken one
        // falls back to the copy of the last good save. Never the defaults over a file that exists: they would
        // replace the user's pins at the next save (Sajjad 2026-11-29: pins gone after a restart)
        for (i, p) in [path.clone(), path.clone(), path.clone(), path.with_extension("json.bak")].iter().enumerate() {
            if let Some(v) = std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(|v| v.is_object()) {
                if i > 0 {
                    rtbcore::taskbar::log(&format!("settings read on try {} ({})", i + 1, p.display()));
                }
                return (Config::from_json(&v), true);
            }
            if !path.exists() && !path.with_extension("json.bak").exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        (Config::default(), false)
    }

    /// The settings in a bar.json (older files too: what they lack keeps its default).
    pub fn from_json(v: &Value) -> Config {
        let d = Config::default();
        let full = v["bar"].as_str() == Some("full");
        // 0.4.17: one choice for maximized apps. Older files: the full-width bar shown (it kept its strip) or the
        // islands kept over a maximized app ("hide_on_max": false) mean Reserve space; the rest (auto-hide, islands
        // hidden over a maximized app) Full screen. The old per-island "left_vis" / "apps_vis" / "status_vis" /
        // "status_fold" and "full_vis" are read no more (Sajjad 2026-12-01: the new setting replaces them)
        let max_mode = match v["max_mode"].as_str() {
            Some("reserve") => MAX_RESERVE,
            Some(_) => MAX_FULL,
            None if full && v["full_vis"].as_str() == Some("shown") => MAX_RESERVE,
            None if !full && v["hide_on_max"].as_bool() == Some(false) => MAX_RESERVE,
            None => d.max_mode,
        };
        // the pinned area: the groups; a file from before 0.4.17 had one list of pins (and folder entries in it),
        // kept as one group until the one-time sort makes the default groups
        let start_groups = match v["start_groups"].as_array() {
            Some(a) => Some(a.iter().filter_map(|g| Some((g["name"].as_str()?.to_string(), strs(&g["items"])))).collect()),
            None => v["start_pins"].as_array().map(|_| vec![(MY_GROUP.to_string(), strs(&v["start_pins"]))]),
        };
        let folder_size: HashMap<String, u8> = v["start_folders"]
            .as_array()
            .map(|a| a.iter().filter_map(|f| size_from_json(f, !v["start_look"].is_object())).collect())
            .unwrap_or_default();
        let c = Config {
            theme: match v["theme"].as_str() {
                Some("dark") => ThemeMode::Dark,
                Some("light") => ThemeMode::Light,
                _ => ThemeMode::Auto,
            },
            accent: v["accent"].as_str().and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok()),
            meter: v["meter"].as_bool().unwrap_or(d.meter),
            // before 0.4.4 one switch showed network, CPU and memory together
            meter_cpu: v["meter_cpu"].as_bool().or(v["meter"].as_bool()).unwrap_or(d.meter_cpu),
            meter_ram: v["meter_ram"].as_bool().or(v["meter"].as_bool()).unwrap_or(d.meter_ram),
            meter_gpu: v["meter_gpu"].as_bool().unwrap_or(d.meter_gpu),
            launcher_center: v["launcher"].as_str() != Some("bottom"),
            pins: v["pins"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            pins_set: v["pins"].is_array(),
            blur: true,
            // older files had only "blur": off there is Transparency Off
            // 0.4.2 test builds saved steps (transparency 0..3, colour_strength 0..2): they become percentages
            transp: v["transparency_pct"]
                .as_u64()
                .map(|x| x.min(100) as u8)
                .or_else(|| v["transparency"].as_u64().map(|x| [0u8, 33, 66, 100][x.min(3) as usize]))
                .unwrap_or(if v["blur"].as_bool() == Some(false) { 0 } else { d.transp }),
            strength: v["colour_strength_pct"].as_u64().map(|x| x.min(100) as u8).or_else(|| v["colour_strength"].as_u64().map(|x| [0u8, 50, 100][x.min(2) as usize])).unwrap_or(d.strength),
            left: match v["left"].as_str() {
                Some("desktops") => 1,
                Some("none") => 2,
                _ => 0,
            },
            left_was: match (v["left"].as_str(), v["left_last"].as_str()) {
                (Some("desktops"), _) | (_, Some("desktops")) => 1,
                _ => 0,
            },
            max_mode,
            magnify: v["magnify"].as_bool().unwrap_or(d.magnify),
            full,
            apps_left: v["apps"].as_str() == Some("left"),
            workspaces: v["workspaces"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_else(|| vec!["Main".into()]),
            start_groups,
            start_folders: v["start_folders"]
                .as_array()
                .map(|a| a.iter().filter_map(|f| Some((f["name"].as_str()?.to_string(), f["apps"].as_array()?.iter().filter_map(|x| x.as_str().map(String::from)).collect()))).collect())
                .unwrap_or_default(),
            folder_size,
            start_sorted: v["start_sorted"].as_u64().unwrap_or(0) as u32,
            // 0.4.16: the two-column Start page; a file from before has none of this (the default layout). The groups
            // area cannot be hidden; old section keys (folders) are dropped by start_sections
            start_order: strs(&v["start_layout"]["order"]),
            start_hidden: if v["start_layout"]["hidden"].is_array() { strs(&v["start_layout"]["hidden"]).into_iter().filter(|k| (k != SEC_PINNED || v["start_look"].is_object()) && !k.starts_with(FOLDER)).collect() } else { default_hidden() },
            home_initialized: v["start_layout"]["home_initialized"].as_bool().unwrap_or(false),
            start_all_right: v["start_layout"]["all"].as_str() == Some("right"),
            st: StartOpts::from_json(&v["start_look"]),
            old_glass: v["old_glass"].as_bool().unwrap_or(false),
            quick_order: v["quick_tiles"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            tray_pins: v["tray_pins"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            show_desktop: v["show_desktop"].as_bool().unwrap_or(d.show_desktop),
            auto_hide: v["auto_hide"].as_bool().unwrap_or(d.auto_hide),
            full_top: v["full_top"].as_bool().unwrap_or(d.full_top),
            never_combine: v["never_combine"].as_bool().unwrap_or(d.never_combine),
            icon_size: match v["icon_size"].as_str() {
                Some("small") => 0,
                Some("large") => 2,
                _ => d.icon_size,
            },
            more: crate::barmore::BarMore::from_json(&v["more"]),
            isl_pos: [0, 1, 2].map(|k| {
                let p = &v["island_places"][k];
                if let (Some(e), Some(at)) = (p["edge"].as_str().and_then(Edge::from_name), p["at"].as_f64()) {
                    return Some((e, (at as f32).clamp(0.0, 1.0)));
                }
                // round 13 (0.4.14) kept the centre anywhere on the screen as [x, y]: it goes to its nearest edge
                let (x, y) = (p[0].as_f64()? as f32, p[1].as_f64()? as f32);
                ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then(|| snap_to_edge(x * 1920.0, y * 1080.0, 1920.0, 1080.0))
            }),
        };
        let mut c = c;
        c.blur = c.transp > 0;
        // before the islands were dragged, the status island could be set to the top right ("status": "top-right"):
        // it keeps that place, now as an island dragged to the top edge
        if v["status"].as_str() == Some("top-right") && c.isl_pos[STATUS].is_none() && !c.full {
            c.isl_pos[STATUS] = Some((Edge::Top, 1.0));
        }
        c
    }

    pub fn save(&self) {
        let data = serde_json::to_string_pretty(&self.to_json()).unwrap_or_default();
        let path = cfg_path();
        if ASYNC_SAVE.load(std::sync::atomic::Ordering::SeqCst) {
            let tx = SAVE_TX.get_or_init(|| {
                let (tx, rx) = std::sync::mpsc::channel::<SaveMsg>();
                std::thread::spawn(move || {
                    while let Ok(msg) = rx.recv() {
                        // coalesce rapid slider/setting saves; flush immediately on Sync
                        let mut acks = vec![];
                        let mut latest: Option<(std::path::PathBuf, String)> = None;
                        let mut take = |m: SaveMsg| match m {
                            SaveMsg::Write(p, d) => latest = Some((p, d)),
                            SaveMsg::Flush(done) => acks.push(done),
                        };
                        take(msg);
                        while let Ok(next) = rx.try_recv() {
                            take(next);
                        }
                        if let Some((p, d)) = latest {
                            write_cfg_now(&p, &d);
                        }
                        for a in acks {
                            let _ = a.send(());
                        }
                    }
                });
                tx
            });
            if tx.send(SaveMsg::Write(path.clone(), data.clone())).is_ok() {
                return;
            }
        }
        write_cfg_now(&path, &data);
    }

    /// The settings as bar.json holds them.
    pub fn to_json(&self) -> Value {
        let v = json!({
            "theme": match self.theme { ThemeMode::Auto => "auto", ThemeMode::Dark => "dark", ThemeMode::Light => "light" },
            "accent": self.accent.map(|a| format!("#{a:06X}")).unwrap_or_else(|| "windows".into()),
            "meter": self.meter, "meter_cpu": self.meter_cpu, "meter_ram": self.meter_ram, "meter_gpu": self.meter_gpu,
            "launcher": if self.launcher_center { "center" } else { "bottom" },
            "pins": self.pins, "blur": self.transp > 0, "workspaces": self.workspaces,
            "transparency_pct": self.transp, "colour_strength_pct": self.strength,
            "left": (["workspaces", "desktops", "none"][self.left.min(2) as usize]),
            "left_last": (["workspaces", "desktops"][self.left_was.min(1) as usize]),
            "max_mode": if self.max_mode == MAX_RESERVE { "reserve" } else { "full" },
            "magnify": self.magnify, "bar": if self.full { "full" } else { "islands" }, "apps": if self.apps_left { "left" } else { "centre" },
            "start_folders": self.start_folders.iter().map(|(n, a)| {
                let k = self.fsize(n);
                // "size" for older versions, "cols" for this one (0: automatic)
                let (size, cols) = if k == AUTO { (rtbcore::catalog::default_size(n, a.len()), 0) } else { (k.min(2), k as u32 + 1) };
                json!({"name": n, "apps": a, "size": SIZE_NAMES[size as usize], "cols": cols})
            }).collect::<Vec<_>>(),
            "start_sorted": self.start_sorted,
            "start_look": self.st.to_json(),
            "start_layout": {"home_initialized": self.home_initialized, "order": self.start_order, "hidden": self.start_hidden, "all": if self.start_all_right { "right" } else { "left" }},
        });
        let mut v = v;
        if let Some(g) = &self.start_groups {
            v["start_groups"] = json!(g.iter().map(|(n, items)| json!({"name": n, "items": items})).collect::<Vec<_>>());
        }
        if self.old_glass {
            v["old_glass"] = json!(true);
        }
        if !self.quick_order.is_empty() {
            v["quick_tiles"] = json!(self.quick_order);
        }
        if !self.tray_pins.is_empty() {
            v["tray_pins"] = json!(self.tray_pins);
        }
        if !self.show_desktop {
            v["show_desktop"] = json!(false);
        }
        if self.auto_hide {
            v["auto_hide"] = json!(true);
        }
        if self.full_top {
            v["full_top"] = json!(true);
        }
        if self.never_combine {
            v["never_combine"] = json!(true);
        }
        if self.icon_size != 1 {
            v["icon_size"] = json!(["small", "normal", "large"][self.icon_size.min(2) as usize]);
        }
        if let Some(x) = self.more.json() {
            v["more"] = x;
        }
        if self.isl_pos.iter().any(Option::is_some) {
            v["island_places"] = json!(self.isl_pos.map(|p| p.map(|(e, at)| json!({"edge": e.name(), "at": at})).unwrap_or(Value::Null)));
        }
        v
    }
}

enum SaveMsg {
    Write(std::path::PathBuf, String),
    Flush(std::sync::mpsc::Sender<()>),
}
static ASYNC_SAVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SAVE_TX: std::sync::OnceLock<std::sync::mpsc::Sender<SaveMsg>> = std::sync::OnceLock::new();

pub fn enable_async_save() {
    ASYNC_SAVE.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn flush_config() {
    if let Some(tx) = SAVE_TX.get() {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        if tx.send(SaveMsg::Flush(done_tx)).is_ok() {
            let _ = done_rx.recv_timeout(std::time::Duration::from_secs(2));
        }
    }
}

fn write_cfg_now(path: &std::path::Path, data: &str) {
    let mut last = Ok(());
    for _ in 0..5 {
        last = util::write_atomic(path, data.as_bytes());
        if last.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    match last {
        Ok(()) => {
            let _ = util::write_atomic(&path.with_extension("json.bak"), data.as_bytes());
        }
        Err(e) => rtbcore::taskbar::log(&format!("settings NOT saved: {e}")),
    }
}

/// The strings of a JSON array (nothing for anything else).
fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// The label of a virtual desktop on the bar: its number, or the name the user gave it.
pub fn desk_label(i: usize, name: &str) -> String {
    if name == format!("Desktop {}", i + 1) { (i + 1).to_string() } else { name.to_string() }
}

impl Model {
    /// Read Windows' virtual desktops again (cheap: two registry values).
    pub fn refresh_vdesks(&mut self) {
        let (list, cur) = rtbcore::vdesk::list();
        self.vdesks = list.iter().enumerate().map(|(i, d)| desk_label(i, &d.name)).collect();
        self.vdesk_cur = cur.min(self.vdesks.len().saturating_sub(1));
    }
}

pub const FOLDER: &str = "folder:";

/// The three islands, in `Config::autohide` and the bar's fold states.
pub const LEFT: usize = 0;
pub const APPS: usize = 1;
pub const STATUS: usize = 2;

/// The Quick Settings tiles in their default order: the first page (six) holds the ones used most.
/// The VPN apps (rtbcore::vpn) come after Windscribe; each one this PC has shows (Sajjad 2026-11-29).
pub const QUICK_DEFAULT: [&str; 17] = ["Wi-Fi", "Bluetooth", "Night light", "Dark mode", "Proxy", "Windscribe", "OpenVPN", "WireGuard", "Cloudflare WARP", "Proton VPN", "NordVPN", "Airplane mode", "Energy saver", "Accessibility", "Mobile hotspot", "Project", "Cast"];
/// Tiles on one Quick Settings page (two rows of three).
pub const QUICK_PER_PAGE: usize = 6;

/// The full tile order: the saved one, then any tile it does not know yet (at the end of the last page).
pub fn quick_order(saved: &[String]) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for n in saved.iter().map(String::as_str).chain(if saved.is_empty() { QUICK_DEFAULT.to_vec() } else { vec![] }).chain(QUICK_DEFAULT) {
        if !v.iter().any(|x| x == n) {
            v.push(n.to_string());
        }
    }
    v
}

/// Move the shown tile `from` to shown place `to` (`shown`: the tiles this PC has, in order). Tiles this PC does not
/// show keep their places in the full order.
pub fn quick_move(saved: &[String], shown: &[&str], from: usize, to: usize) -> Vec<String> {
    let full = quick_order(saved);
    let mut vis: Vec<&str> = shown.to_vec();
    if from >= vis.len() {
        return full;
    }
    let n = vis.remove(from);
    vis.insert(to.min(vis.len()), n);
    let mut next = vis.into_iter();
    full.iter().map(|x| if shown.contains(&x.as_str()) { next.next().map(String::from).unwrap_or_else(|| x.clone()) } else { x.clone() }).collect()
}

/// The Quick Settings tile grid as last drawn (page coordinates): the pointer finds its place with it.
#[derive(Clone, Debug, Default)]
pub struct QGrid {
    /// the visible grid (one page)
    pub r: R,
    pub tw: f32,
    pub th: f32,
    pub gap: f32,
    pub rows: usize,
    pub pages: usize,
    pub n: usize,
    /// the page dots (clickable; a carried tile held over one turns to that page)
    pub dots: Vec<R>,
}

impl QGrid {
    /// The place (index in the order) under a point on the shown page `page`.
    pub fn slot_at(&self, x: f32, y: f32, page: usize) -> usize {
        let col = (((x - self.r.x) / (self.tw + self.gap)).floor().max(0.0) as usize).min(2);
        let row = (((y - self.r.y) / (self.th + self.gap)).floor().max(0.0) as usize).min(self.rows.max(1) - 1);
        (page * QUICK_PER_PAGE + row * 3 + col).min(self.n.saturating_sub(1))
    }
}

/// A Quick Settings tile carried by the pointer (page coordinates).
#[derive(Clone, Debug)]
pub struct QDrag {
    pub name: String,
    /// the place (in the shown order) it would take now
    pub to: usize,
    pub x0: f32,
    pub y0: f32,
    pub x: f32,
    pub y: f32,
    /// where the pointer holds the tile
    pub grab: (f32, f32),
    pub moved: bool,
    /// held at the grid's edge or over a dot: the page it turns to, since when
    pub turn: Option<(usize, std::time::Instant)>,
}

/// Start page groups and folders (0.4.17, Sajjad 2026-12-01). The pinned area holds named groups; a group holds
/// folders ("folder:<name>", their apps in `start_folders`) and single apps side by side. An app is in one place
/// only: loose in one group, or in one folder.
pub const MY_GROUP: &str = "My apps";
pub const NEW_GROUP: &str = "New group";
/// The layout version whose one-time sort was done (2 = 0.4.17's first build: groups and finer topics; 3: topic
/// folders it left in the old "My apps" group are in their default groups).
pub const SORT_V: u32 = 3;
pub const SIZE_NAMES: [&str; 3] = ["small", "medium", "large"];

fn size_of_name(s: &str) -> Option<u8> {
    SIZE_NAMES.iter().position(|x| *x == s).map(|i| i as u8)
}

/// A folder whose apps "Sort into folders" sorts again: the default "Folder" / "Folder 2" (never named by the user)
/// and the topic folders of 0.4.15-0.4.16 that are gone ("Internet & Chat", ...). With `regroup` (the one-time sort)
/// also today's topic folders, made again in their default groups. A folder the user named stays as it is.
pub fn auto_folder(name: &str, regroup: bool) -> bool {
    use rtbcore::catalog as cat;
    let n = name.trim();
    let current = cat::topic_order().iter().any(|t| t.eq_ignore_ascii_case(n));
    n == "Folder" || n.strip_prefix("Folder ").is_some_and(|k| k.parse::<u32>().is_ok()) || (cat::is_topic_name(n) && (regroup || !current))
}

impl Config {
    pub fn groups(&self) -> &[(String, Vec<String>)] {
        self.start_groups.as_deref().unwrap_or(&[])
    }

    fn groups_mut(&mut self) -> &mut Vec<(String, Vec<String>)> {
        self.start_groups.get_or_insert_with(Vec::new)
    }

    pub fn folder_apps(&self, name: &str) -> Vec<String> {
        self.start_folders.iter().find(|f| f.0 == name).map(|f| f.1.clone()).unwrap_or_default()
    }

    /// A folder's apps as shown: the most used first (apps used alike keep their stored order), or the user's own
    /// order; without the ones he hid. (By name: `Model::folder_list` sorts, it knows the names.)
    pub fn folder_shown(&self, name: &str, score: &HashMap<String, f64>) -> Vec<String> {
        let mut v = self.folder_apps(name);
        v.retain(|id| !self.is_away(id));
        if self.st.sort == 2 {
            return v;
        }
        let sc = |id: &String| score.get(id).copied().unwrap_or(0.0);
        v.sort_by(|a, b| sc(b).total_cmp(&sc(a)));
        v
    }

    /// A folder's size: 0 one cell, k: a card k + 1 cells wide, AUTO.
    pub fn fsize(&self, name: &str) -> u8 {
        self.folder_size.get(name).copied().map(|k| if k == AUTO { AUTO } else { k.min(SIZE_MAX) }).unwrap_or(AUTO)
    }

    pub fn set_fsize(&mut self, name: &str, size: u8) {
        if self.start_folders.iter().any(|f| f.0 == name) {
            self.folder_size.insert(name.to_string(), if size == AUTO { AUTO } else { size.min(SIZE_MAX) });
        }
    }

    /// Is the app on the Start page (loose in a group or in a folder)?
    pub fn on_start(&self, id: &str) -> bool {
        self.groups().iter().any(|g| g.1.iter().any(|x| x == id)) || self.start_folders.iter().any(|f| f.1.iter().any(|x| x == id))
    }

    /// The group and the place in it of an item (an app id or "folder:<name>").
    pub fn place_of(&self, item: &str) -> Option<(usize, usize)> {
        self.groups().iter().enumerate().find_map(|(gi, g)| g.1.iter().position(|x| x == item).map(|i| (gi, i)))
    }

    /// The folder an app is in.
    pub fn folder_of(&self, id: &str) -> Option<String> {
        self.start_folders.iter().find(|f| f.1.iter().any(|x| x == id)).map(|f| f.0.clone())
    }

    fn free_name(&self, base: &str) -> String {
        (1..).map(|i| if i == 1 { base.to_string() } else { format!("{base} {i}") }).find(|n| !self.start_folders.iter().any(|f| &f.0 == n)).unwrap_or_default()
    }

    fn free_group_name(&self, base: &str) -> String {
        (1..).map(|i| if i == 1 { base.to_string() } else { format!("{base} {i}") }).find(|n| !self.groups().iter().any(|g| &g.0 == n)).unwrap_or_default()
    }

    /// The item out of wherever it is (its group; an app also out of its folder). Nothing is tidied yet.
    fn take(&mut self, item: &str) {
        for g in self.groups_mut().iter_mut() {
            g.1.retain(|x| x != item);
        }
        if !item.starts_with(FOLDER) {
            for f in &mut self.start_folders {
                f.1.retain(|x| x != item);
            }
        }
    }

    /// Folders with no apps go (with their entries), entries of folders that are gone go, and groups left empty go.
    fn tidy(&mut self) {
        let empty: Vec<String> = self.start_folders.iter().filter(|f| f.1.is_empty()).map(|f| f.0.clone()).collect();
        self.start_folders.retain(|f| !f.1.is_empty());
        for n in &empty {
            self.folder_size.remove(n);
        }
        let names: Vec<String> = self.start_folders.iter().map(|f| format!("{FOLDER}{}", f.0)).collect();
        if let Some(gs) = self.start_groups.as_mut() {
            let mut seen: Vec<String> = vec![];
            for g in gs.iter_mut() {
                g.1.retain(|x| {
                    let keep = (!x.starts_with(FOLDER) || names.contains(x)) && !seen.contains(x);
                    if keep {
                        seen.push(x.clone());
                    }
                    keep
                });
            }
            gs.retain(|g| !g.1.is_empty());
        }
        // a folder no group holds (an old file): it goes into the last group, so its apps are never lost
        for n in names {
            if self.place_of(&n).is_none() {
                match self.groups_mut().last_mut() {
                    Some(g) => g.1.push(n),
                    None => self.groups_mut().push((MY_GROUP.to_string(), vec![n])),
                }
            }
        }
    }

    /// Item `item` (an app or "folder:<name>") goes to group `to` at place `at` (counted without the item), or into a
    /// new group at the end (`to` None). Out of its old group or folder first; emptied folders and groups go. Returns
    /// the group it is in now.
    pub fn move_item(&mut self, item: &str, to: Option<usize>, at: usize) -> usize {
        let name_of_target = to.and_then(|g| self.groups().get(g).map(|x| x.0.clone()));
        self.take(item);
        match to.filter(|g| *g < self.groups().len()) {
            Some(g) => {
                let list = &mut self.groups_mut()[g].1;
                list.insert(at.min(list.len()), item.to_string());
            }
            None => {
                let name = self.free_group_name(NEW_GROUP);
                self.groups_mut().push((name, vec![item.to_string()]));
            }
        }
        let _ = name_of_target;
        self.tidy();
        self.place_of(item).map(|p| p.0).unwrap_or(0)
    }

    /// A carried app let go on `target`: a folder takes it; another app makes a new folder with it, in the target's
    /// place (named after their topic when both have the same one, else "Folder"). Returns the folder's name.
    pub fn merge_into(&mut self, dragged: &str, target: &str, apps: &[App]) -> Option<String> {
        if dragged == target || dragged.starts_with(FOLDER) {
            return None;
        }
        if let Some(name) = target.strip_prefix(FOLDER) {
            let name = name.to_string();
            self.add_to_folder(dragged, &name);
            return Some(name);
        }
        let (gi, _) = self.place_of(target)?;
        let topic = |id: &str| apps.iter().find(|a| a.id == id).and_then(rtbcore::catalog::topic);
        let base = match (topic(target), topic(dragged)) {
            (Some(a), Some(b)) if a == b && !self.start_folders.iter().any(|f| f.0 == a) => a.to_string(),
            _ => "Folder".to_string(),
        };
        let name = self.free_name(&base);
        self.take(dragged);
        let entry = format!("{FOLDER}{name}");
        if let Some(i) = self.groups().get(gi).and_then(|g| g.1.iter().position(|x| x == target)) {
            self.groups_mut()[gi].1[i] = entry;
        }
        self.start_folders.push((name.clone(), vec![target.to_string(), dragged.to_string()]));
        self.folder_size.insert(name.clone(), AUTO);
        self.tidy();
        Some(name)
    }

    pub fn add_to_folder(&mut self, id: &str, name: &str) {
        if !self.start_folders.iter().any(|f| f.0 == name) || self.folder_apps(name).iter().any(|x| x == id) {
            return;
        }
        self.take(id);
        if let Some(f) = self.start_folders.iter_mut().find(|f| f.0 == name) {
            f.1.push(id.to_string());
        }
        self.tidy();
    }

    /// Out of its folder: loose in the folder's group, right after the folder (the folder goes when it is empty).
    pub fn remove_from_folder(&mut self, id: &str, name: &str) {
        let entry = format!("{FOLDER}{name}");
        let Some((gi, i)) = self.place_of(&entry) else { return };
        if !self.folder_apps(name).iter().any(|x| x == id) {
            return;
        }
        self.take(id);
        let list = &mut self.groups_mut()[gi].1;
        list.insert((i + 1).min(list.len()), id.to_string());
        self.tidy();
    }

    /// The folder goes; its apps take its place in its group, loose.
    pub fn ungroup(&mut self, name: &str) {
        let apps = self.folder_apps(name);
        let entry = format!("{FOLDER}{name}");
        let at = self.place_of(&entry);
        self.start_folders.retain(|f| f.0 != name);
        self.folder_size.remove(name);
        if let Some((gi, i)) = at {
            let list = &mut self.groups_mut()[gi].1;
            list.remove(i);
            for (k, a) in apps.into_iter().enumerate() {
                if !list.contains(&a) {
                    list.insert((i + k).min(list.len()), a);
                }
            }
        }
        self.tidy();
    }

    /// Pin an app to Start: at the end of the last group (a new group when there is none).
    pub fn pin_start(&mut self, id: &str) {
        if self.on_start(id) {
            return;
        }
        match self.groups_mut().last_mut() {
            Some(g) => g.1.push(id.to_string()),
            None => self.groups_mut().push((MY_GROUP.to_string(), vec![id.to_string()])),
        }
    }

    /// Unpin an app from the Start page, wherever it is.
    pub fn unpin_start(&mut self, id: &str) {
        self.take(id);
        self.tidy();
    }

    /// Rename a folder; false when the name is empty or taken.
    pub fn rename_folder(&mut self, old: &str, new: &str) -> bool {
        let new = new.trim();
        if new.is_empty() || new.chars().count() > 40 || (new != old && self.start_folders.iter().any(|f| f.0 == new)) {
            return false;
        }
        if let Some(f) = self.start_folders.iter_mut().find(|f| f.0 == old) {
            f.0 = new.to_string();
        }
        if let Some(sz) = self.folder_size.remove(old) {
            self.folder_size.insert(new.to_string(), sz);
        }
        let (o, n) = (format!("{FOLDER}{old}"), format!("{FOLDER}{new}"));
        self.move_colour(&o, &n);
        for g in self.groups_mut().iter_mut() {
            for x in g.1.iter_mut() {
                if *x == o {
                    *x = n.clone();
                }
            }
        }
        true
    }

    /// Rename group `gi`; false when the name is empty or another group has it.
    pub fn rename_group(&mut self, gi: usize, new: &str) -> bool {
        let new = new.trim();
        if new.is_empty() || new.chars().count() > 40 || self.groups().iter().enumerate().any(|(i, g)| i != gi && g.0 == new) {
            return false;
        }
        match self.start_groups.as_mut().and_then(|g| g.get_mut(gi)) {
            Some(g) => {
                let old = std::mem::replace(&mut g.0, new.to_string());
                self.move_colour(&format!("group:{old}"), &format!("group:{new}"));
                true
            }
            None => false,
        }
    }

    /// "Sort into folders" (Sajjad 2026-12-01): the loose apps of the groups and the apps of the folders the app
    /// made ("Folder", topic names) go into topic folders; a topic gets a folder only from two apps, the rest (lone
    /// apps, apps no topic knows) go into "Other". Folders the user named stay as they are. A topic folder that is
    /// there keeps its group, place and size; a new one goes into its default group (Work, Internet, Fun, System),
    /// at its default size. `installed`: the installed apps the topic list knows join too (a new profile, and the
    /// one-time sort of an older one). `regroup`: the app's own folders are made again in their default groups
    /// (the one-time sort). Returns how many apps were sorted.
    pub fn sort_into_folders(&mut self, apps: &[App], installed: bool, regroup: bool) -> usize {
        use rtbcore::catalog as cat;
        let mut pool: Vec<String> = vec![];
        for g in self.groups_mut().iter_mut() {
            pool.extend(g.1.iter().filter(|x| !x.starts_with(FOLDER)).cloned());
            g.1.retain(|x| x.starts_with(FOLDER));
        }
        for f in self.start_folders.iter_mut().filter(|f| auto_folder(&f.0, regroup)) {
            pool.append(&mut f.1);
        }
        if regroup {
            // the app's own folders are made again where they belong
            let auto: Vec<String> = self.start_folders.iter().filter(|f| auto_folder(&f.0, true)).map(|f| f.0.clone()).collect();
            self.start_folders.retain(|f| !auto.contains(&f.0));
            for n in &auto {
                self.folder_size.remove(n);
            }
            // their old entries go too. Left in its old group (0.4.17: "My apps", the first one), the entry of a
            // folder made again won over the new entry in its default group: Programming stayed in "My apps"
            // while Work held the others (Sajjad's Start page, 2026-12-01)
            let entries: Vec<String> = auto.iter().map(|n| format!("{FOLDER}{n}")).collect();
            for g in self.groups_mut().iter_mut() {
                g.1.retain(|x| !entries.contains(x));
            }
        }
        if installed {
            for a in apps {
                if cat::topic(a).is_some() && !self.on_start(&a.id) && !pool.contains(&a.id) {
                    pool.push(a.id.clone());
                }
            }
        }
        let mut seen: Vec<String> = vec![];
        pool.retain(|x| {
            let new = !seen.contains(x);
            seen.push(x.clone());
            new
        });
        // All apps' order (by name); pins of apps not installed now keep their place at the end of Other
        let mut refs: Vec<&App> = pool.iter().filter_map(|id| apps.iter().find(|a| &a.id == id)).collect();
        refs.sort_by_key(|a| apps.iter().position(|x| x.id == a.id).unwrap_or(usize::MAX));
        let lost: Vec<String> = pool.iter().filter(|id| !apps.iter().any(|a| &a.id == *id)).cloned().collect();
        let mut sorted = cat::sort(&refs, true);
        // an app the list calls a document (an uninstaller pinned by hand) is not dropped: it goes to Other
        let placed: Vec<String> = sorted.iter().flat_map(|x| x.1.clone()).collect();
        let mut rest: Vec<String> = refs.iter().map(|a| a.id.clone()).filter(|id| !placed.contains(id)).collect();
        rest.extend(lost);
        if !rest.is_empty() {
            match sorted.iter_mut().find(|x| x.0 == cat::OTHER) {
                Some(o) => o.1.extend(rest),
                None => sorted.push((cat::OTHER, rest)),
            }
        }
        let n = pool.len();
        for (topic, ids) in sorted {
            let name = self.start_folders.iter().find(|f| f.0.eq_ignore_ascii_case(topic)).map(|f| f.0.clone());
            match name {
                Some(name) => {
                    if let Some(f) = self.start_folders.iter_mut().find(|f| f.0 == name) {
                        for id in ids {
                            if !f.1.contains(&id) {
                                f.1.push(id);
                            }
                        }
                    }
                    self.folder_size.entry(name.clone()).or_insert(AUTO);
                    if self.place_of(&format!("{FOLDER}{name}")).is_none() {
                        self.place_topic_folder(&name, topic);
                    }
                }
                None => {
                    self.folder_size.insert(topic.to_string(), AUTO);
                    self.start_folders.push((topic.to_string(), ids));
                    self.place_topic_folder(topic, topic);
                }
            }
        }
        self.tidy();
        n
    }

    /// A topic folder's entry goes into its default group (made when missing), after the topic folders that come
    /// before it there.
    fn place_topic_folder(&mut self, name: &str, topic: &str) {
        use rtbcore::catalog as cat;
        let entry = format!("{FOLDER}{name}");
        let gname = cat::group_of(topic);
        let gi = match self.groups().iter().position(|g| g.0.eq_ignore_ascii_case(gname)) {
            Some(i) => i,
            None => {
                // the default groups in their order: a new one goes after the default groups before it
                let rank = |n: &str| cat::GROUPS.iter().position(|(g, _)| g.eq_ignore_ascii_case(n));
                let me = rank(gname).unwrap_or(usize::MAX);
                let at = self.groups().iter().rposition(|g| rank(&g.0).is_some_and(|r| r < me)).map(|i| i + 1).unwrap_or_else(|| if self.groups().iter().any(|g| rank(&g.0).is_some()) { 0 } else { self.groups().len() });
                self.groups_mut().insert(at, (gname.to_string(), vec![]));
                at
            }
        };
        let order = cat::topic_order();
        let me = order.iter().position(|t| *t == topic).unwrap_or(usize::MAX);
        let list = &mut self.groups_mut()[gi].1;
        let at = list.iter().rposition(|x| x.strip_prefix(FOLDER).and_then(|n| order.iter().position(|t| t.eq_ignore_ascii_case(n))).is_some_and(|r| r < me)).map(|i| i + 1).unwrap_or(0);
        list.insert(at.min(list.len()), entry);
    }

    /// Topic folders the one-time sort left in the old "My apps" group go to their default groups (Work, Internet,
    /// Fun, System); a "My apps" group left empty goes. Folders the user named and loose apps stay where they are.
    /// Returns how many folders moved.
    pub fn rehome_topic_folders(&mut self) -> usize {
        use rtbcore::catalog as cat;
        let order = cat::topic_order();
        let mut moved: Vec<(String, &'static str)> = vec![];
        for g in self.groups_mut().iter_mut().filter(|g| g.0 == MY_GROUP) {
            g.1.retain(|x| {
                let topic = x.strip_prefix(FOLDER).and_then(|n| order.iter().find(|t| t.eq_ignore_ascii_case(n)).copied());
                match topic {
                    Some(t) => {
                        moved.push((x[FOLDER.len()..].to_string(), t));
                        false
                    }
                    None => true,
                }
            });
        }
        for (name, topic) in &moved {
            self.place_topic_folder(name, topic);
        }
        self.tidy();
        moved.len()
    }

    /// Seed an empty home once. Never refill after the user unpins an app.
    /// Folders, aliases, hidden apps, explicit pins and their order are independent.
    pub fn init_home(&mut self, apps: &[App]) -> bool {
        if self.home_initialized || apps.is_empty() {
            return false;
        }
        self.home_initialized = true;
        if self.start_hidden == [SEC_FREQ, SEC_RECENT] && !self.start_all_right && !self.st.opens_all && self.st.favs.is_empty() {
            self.start_hidden = default_hidden();
        }
        if !self.st.favs.is_empty() || self.start_hidden.iter().any(|k| k == SEC_FAVS) {
            return true;
        }
        let mut pins: Vec<String> = vec![];
        let mut names = std::collections::HashSet::new();
        let mut add = |a: &App| {
            if pins.len() < 12 && !self.is_away(&a.id) && names.insert(a.name.to_lowercase()) {
                pins.push(a.id.clone());
            }
        };
        for id in &self.pins {
            if let Some(a) = apps.iter().find(|a| a.id == *id || (!a.path.is_empty() && id.strip_prefix("path:").is_some_and(|p| p.eq_ignore_ascii_case(&a.path)))) {
                add(a);
            }
        }
        for name in ["Google Chrome", "Telegram", "ChatGPT", "Claude", "Visual Studio Code", "Terminal", "Android Studio", "File Explorer", "Notepad", "Calculator", "Settings", "Paint", "Photos", "Microsoft Edge", "Windows Terminal", "Microsoft Store", "Clock", "Snipping Tool"] {
            if let Some(a) = apps.iter().find(|a| a.name.eq_ignore_ascii_case(name)) {
                add(a);
            }
        }
        for (_, ids) in &self.start_folders {
            if let Some(a) = ids.iter().find_map(|id| apps.iter().find(|a| a.id == *id)) {
                add(a);
            }
        }
        self.st.favs = pins;
        true
    }

    /// The Start page's first layout (a new profile, `start_groups` None): the default groups with the installed apps
    /// in their topic folders. A layout the user made, even an empty one, is never replaced. True when it was set.
    pub fn start_defaults(&mut self, apps: &[App]) -> bool {
        if self.start_groups.is_some() || apps.is_empty() {
            return false;
        }
        self.start_groups = Some(vec![]);
        self.sort_into_folders(apps, true, false);
        self.start_sorted = SORT_V;
        true
    }

    /// An older profile on the first run of this version (Sajjad 2026-12-01: «چرا فولدرها برای من اعمال نشد»): Sort
    /// into folders runs once by itself and makes the default groups; Frequent and Recently added start hidden. Once
    /// only (`start_sorted`). True when it ran.
    pub fn migrate_start(&mut self, apps: &[App]) -> bool {
        if self.start_sorted >= SORT_V || apps.is_empty() {
            return false;
        }
        if self.start_groups.is_none() {
            return self.start_defaults(apps);
        }
        if self.start_sorted == 2 {
            // sorted once by 0.4.17's first build, which could leave topic folders in the old "My apps" group:
            // only that is put right (nothing the user arranged since is sorted again)
            self.rehome_topic_folders();
            self.start_sorted = SORT_V;
            return true;
        }
        self.sort_into_folders(apps, true, true);
        for k in default_hidden() {
            if !self.start_hidden.contains(&k) {
                self.start_hidden.push(k);
            }
        }
        self.start_sorted = SORT_V;
        true
    }
}

/// The Start page's sections: the All apps column, and in the right column Frequent, Recently added and the pinned
/// area (the groups; it shows no title of its own and is never hidden).
pub const SEC_ALL: &str = "all";
pub const SEC_FREQ: &str = "frequent";
pub const SEC_RECENT: &str = "recent";
pub const SEC_FILES: &str = "files";
pub const SEC_PINNED: &str = "pinned";
/// the apps the user pinned himself (0.4.20)
pub const SEC_FAVS: &str = "favs";

/// A section's heading.
pub fn sec_title(key: &str) -> String {
    match key {
        SEC_ALL => "All apps".into(),
        SEC_FREQ => "Frequent".into(),
        SEC_RECENT => "Recently added".into(),
        SEC_FILES => "Recent files".into(),
        SEC_PINNED => "Groups".into(),
        SEC_FAVS => "Pinned".into(),
        k => k.to_string(),
    }
}

impl Config {
    /// The right column's sections in the user's order (any it does not know yet slot in after the one before it in
    /// the default order: Frequent, Recently added, the groups).
    pub fn start_sections(&self) -> Vec<String> {
        let all: Vec<String> = vec![SEC_FAVS.into(), SEC_FREQ.into(), SEC_RECENT.into(), SEC_FILES.into(), SEC_PINNED.into()];
        let mut out: Vec<String> = vec![];
        for k in &self.start_order {
            if all.contains(k) && !out.contains(k) {
                out.push(k.clone());
            }
        }
        for (i, k) in all.iter().enumerate() {
            if out.contains(k) {
                continue;
            }
            let at = all[..i].iter().rev().find_map(|p| out.iter().position(|x| x == p)).map(|j| j + 1).unwrap_or(0);
            out.insert(at, k.clone());
        }
        out
    }

    /// The sections shown (not hidden), in order.
    pub fn start_shown(&self) -> Vec<String> {
        self.start_sections().into_iter().filter(|k| !self.start_hidden.contains(k)).collect()
    }

    /// Section `key` moves to place `to` among the shown sections (the hidden ones keep their places after them).
    pub fn move_section(&mut self, key: &str, to: usize) {
        let mut shown = self.start_shown();
        let Some(i) = shown.iter().position(|k| k == key) else { return };
        let k = shown.remove(i);
        shown.insert(to.min(shown.len()), k);
        let hidden: Vec<String> = self.start_sections().into_iter().filter(|k| !shown.contains(k)).collect();
        shown.extend(hidden);
        self.start_order = shown;
    }

    /// A section away.
    pub fn hide_section(&mut self, key: &str) {
        if !self.start_hidden.iter().any(|k| k == key) {
            self.start_hidden.push(key.to_string());
        }
    }

    pub fn show_section(&mut self, key: &str) {
        self.start_hidden.retain(|k| k != key);
    }

    /// Back to the first layout: the default order, Frequent and Recently added hidden, All apps at the left. The
    /// groups and folders stay as they are.
    pub fn reset_layout(&mut self) {
        self.start_order.clear();
        self.start_hidden = default_hidden();
        self.start_all_right = false;
    }
}


/// First run: pin the common apps that are installed (the user reorders and changes them later).
pub fn default_pins(apps: &[App]) -> Vec<String> {
    const WANT: &[&str] = &["Google Chrome", "Rust File Explorer", "Telegram", "Telegram Desktop", "Visual Studio Code", "Claude", "Rust Task Manager", "Windows Terminal"];
    let mut out = vec![];
    for w in WANT {
        if let Some(a) = apps.iter().find(|a| a.name.eq_ignore_ascii_case(w)) {
            if !out.contains(&a.id) {
                out.push(a.id.clone());
            }
        }
        if out.len() >= 6 {
            break;
        }
    }
    out
}

/// One file from the shell's Recent folder.
#[derive(Clone, Debug, Default)]
pub struct Recent {
    pub name: String,
    /// the .lnk in the Recent folder (opens the file)
    pub lnk: String,
    /// the file or folder it points to ("" when it cannot be read)
    pub target: String,
    /// the folder it is in ("Downloads"), and how long ago it changed ("2 h"); two runs, so a Persian folder
    /// name never reorders the age
    pub folder: String,
    pub age: String,
}

/// The quick panel's AI wallpaper.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum AiState {
    #[default]
    Idle,
    Working(std::time::Instant),
    /// the picture made (a JPEG at the screen's size)
    Done(String),
    Failed(String),
}

/// A text field being typed in (quick panel and settings page).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditField {
    AiPrompt,
    Key,
    /// Quick Settings Wi-Fi page: the security key / a hidden network's name
    WifiPass,
    WifiSsid,
    /// Quick Settings Bluetooth page: pairing PIN
    BtPin,
}

impl EditField {
    /// A key or password: drawn as bullets, never copied out.
    pub fn secret(self) -> bool {
        matches!(self, EditField::Key | EditField::WifiPass)
    }
    /// The most UTF-16 units it takes.
    pub fn max(self) -> usize {
        match self {
            EditField::AiPrompt => 300,
            EditField::WifiSsid => 32,
            EditField::WifiPass => 63,
            EditField::Key => 300,
            EditField::BtPin => 16,
        }
    }
}

/// The most UTF-16 units of the search text and of a folder name.
pub const QUERY_MAX: usize = 260;
pub const RENAME_MAX: usize = 40;

/// A Quick Settings page in the panel's place (None = the tiles).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum QPage {
    #[default]
    None,
    Wifi,
    Bt,
    Sound,
    Project,
    A11y,
    /// Native Windows VPN profiles (RAS)
    Vpn,
    /// the desktop background: picture or slideshow, fit, AI pictures (Sajjad 2026-11-28: its own page)
    Background,
    /// a new wallpaper made from a sentence (opened from the Background page; Sajjad 2026-11-28)
    AiWall,
}

/// What the open Quick Settings page shows (read on the quick worker).
#[derive(Clone, Debug, Default)]
pub struct QData {
    pub wifi: Option<rtbcore::wlan::WlanState>,
    pub bt: Option<Vec<rtbcore::bt::BtDevice>>,
    pub bt_scanning: bool,
    pub outputs: Vec<rtbcore::audio::Device>,
    pub inputs: Vec<rtbcore::audio::Device>,
    pub sessions: Vec<rtbcore::audio::Session>,
    pub a11y: rtbcore::quick::A11y,
    pub project: Option<String>,
    /// read at least once (else the page says "Loading…")
    pub loaded: bool,
    /// displays connected (Project: only "PC screen only" applies with one)
    pub displays: usize,
}

/// Which part the Start page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum StartView {
    /// All apps and the sections (0.4.16: groups open in place, no folder view, no All apps view)
    #[default]
    Home,
    /// typing on the Start page: the results take both columns' place
    Search,
}

impl StartView {
    pub fn code(self) -> usize {
        match self {
            StartView::Home => 0,
            StartView::Search => 2,
        }
    }
}

/// What a row of an in-page menu does.
#[derive(Clone, Debug, PartialEq)]
pub enum CtxAct {
    Launch(String),
    RunAdmin(String),
    /// show the program (app id) or file (path) in File Explorer
    Locate(String),
    PinStart(String),
    UnpinStart(String),
    PinBar(String),
    UnpinBar(String),
    OpenPath(String),
    CopyPath(String),
    Power(&'static str),
    CloseWindow(isize),
    OpenSettings(String),
    /// an app's settings page (Store apps) / remove the app (asks once more)
    AppSettings(String),
    Uninstall(String),
    /// (app id, folder name)
    AddToFolder(String, String),
    RemoveFromFolder(String, String),
    Ungroup(String),
    /// the folder opens with its name as a text box
    RenameFolder(String),
    /// (folder, size: 0 small, 1 medium, 2 large)
    FolderSize(String, u8),
    /// group i's title turns into a text box
    RenameGroup(usize),
    /// a section away (shown again from edit mode), edit mode on
    HideSection(String),
    EditLayout,
    /// how the wallpaper fits (0 center .. 5 span)
    BgFit(u32),
    /// the loose pinned apps into their topic folders (catalog.rs)
    SortFolders,
    /// an app into the Pinned section, or off it
    Fav(String, bool),
    /// an app out of Start (search still finds it)
    HideApp(String),
    /// the card with an app's own name and icon
    Look(String),
    /// colour k (0 none) of a folder or a group ("folder:<name>" / "group:<name>")
    Colour(String, u8),
    /// the order of apps inside folders: 0 use, 1 name, 2 own
    Order(u8),
    /// a section over the whole width, or back in the column
    Wide(String, bool),
    /// All apps at the left (0), at the right (1), over the whole page (2)
    AllSide(u8),
    /// every app of a folder
    OpenAll(String),
    /// an app or folder into a group of its own; a menu of places it can go to
    NewGroup(String),
    MoveMenu(String),
    ToGroup(String, usize),
    /// an app's open window
    SwitchTo(String),
    /// the page's size: 0 small, 1 normal, 2 large
    PageSize(u8),
    /// choices beside each other in one row: (text, chosen, what it does)
    Chips(Vec<(String, bool, CtxAct)>),
    Separator,
}

/// A small menu drawn inside the open page (right-click, power): the page keeps the focus.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    pub rows: Vec<(String, u32, CtxAct)>,
    /// what it opened from (page coordinates)
    pub anchor: crate::gfx::R,
    /// a power row waiting for its second click
    pub armed: Option<usize>,
}

/// Recent searches of the search page (newest first), kept in the data folder.
pub fn load_searches() -> Vec<String> {
    std::fs::read_to_string(util::data_dir().join("searches.json")).ok().and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok()).unwrap_or_default()
}

pub fn remember_search(list: &mut Vec<String>, q: &str) {
    let q = q.trim();
    if q.is_empty() {
        return;
    }
    list.retain(|x| !x.eq_ignore_ascii_case(q));
    list.insert(0, q.to_string());
    list.truncate(8);
    let _ = util::write_atomic(&util::data_dir().join("searches.json"), serde_json::to_string(list).unwrap_or_default().as_bytes());
}

/// A bar pin that is a file, a folder or a program by its path, not an app id: "path:<full path>".
pub const PATH_PIN: &str = "path:";

/// The name such a pin shows: the file or folder name (a shortcut or a program without its ending).
pub fn path_pin_name(path: &str) -> String {
    let p = std::path::Path::new(path);
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let n = if ext == "lnk" || ext == "exe" { p.file_stem() } else { p.file_name() };
    n.map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

#[derive(Clone, Debug, Default)]
pub struct DockItem {
    pub key: String,
    pub name: String,
    /// icon cache key
    pub icon: String,
    pub app_id: Option<String>,
    pub windows: Vec<isize>,
    pub active: bool,
    pub attention: bool,
    pub pinned: bool,
    /// a folder pinned by its path: its name stands small under it (instead of a tooltip, Sajjad 2026-11-28)
    pub folder: bool,
}

/// The dock menu's on/off rows: starts at sign-in (None: not a program that can), windows kept on top.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DockMenuInfo {
    pub startup: Option<bool>,
    pub on_top: bool,
}

/// Whether a path is a folder, asked of the disk once per path (the bar is laid out every frame).
pub fn is_folder(path: &str) -> bool {
    thread_local! {
        static SEEN: std::cell::RefCell<HashMap<String, (bool, std::time::Instant)>> = std::cell::RefCell::new(HashMap::new());
    }
    SEEN.with(|c| {
        let mut c = c.borrow_mut();
        match c.get(path) {
            // a folder stays a folder; "not a folder" is asked again after 30 s (a drive or share not ready yet)
            Some((yes, t)) if *yes || t.elapsed().as_secs() < 30 => *yes,
            _ => {
                let yes = std::path::Path::new(path).is_dir();
                c.insert(path.to_string(), (yes, std::time::Instant::now()));
                yes
            }
        }
    })
}

/// The path pin of a running program ("path:C:\\...\\x.exe"), when it is a plain program of its own (not a host of
/// other apps' windows, like the Store apps' frame host).
pub fn exe_pin(exe: &str) -> Option<String> {
    let l = exe.to_lowercase();
    let name = l.rsplit(['\\', '/']).next().unwrap_or(&l);
    let host = matches!(name, "applicationframehost.exe" | "explorer.exe" | "rundll32.exe" | "dllhost.exe" | "svchost.exe" | "conhost.exe" | "openconsole.exe" | "rusttaskbar.exe");
    (l.ends_with(".exe") && l.contains(':') && !host).then(|| format!("{PATH_PIN}{exe}"))
}

/// A pin's name when its app is not in the list (yet): the last part of its id.
pub fn lost_pin_name(id: &str) -> String {
    let tail = id.rsplit(['\\', '!']).next().unwrap_or(id);
    let tail = tail.strip_suffix(".exe").unwrap_or(tail);
    tail.rsplit('.').next().filter(|t| !t.is_empty()).unwrap_or(tail).to_string()
}

/// The program a pinned path runs: a shortcut's target, else the path itself. A shortcut is read once, on a worker
/// (its target may lie on a drive that sleeps); until then it matches no window.
pub fn pin_exe(path: &str) -> String {
    static KNOWN: std::sync::Mutex<Vec<(String, Option<String>)>> = std::sync::Mutex::new(vec![]);
    if !path.to_lowercase().ends_with(".lnk") {
        return path.to_string();
    }
    let Ok(mut g) = KNOWN.lock() else { return path.to_string() };
    if let Some((_, t)) = g.iter().find(|x| x.0 == path) {
        return t.clone().unwrap_or_else(|| path.to_string());
    }
    g.push((path.to_string(), None));
    let p = path.to_string();
    std::thread::spawn(move || {
        let _c = rtbcore::util::Com::init();
        let t = rtbcore::apps::lnk_target(&p);
        if let Ok(mut g) = KNOWN.lock() {
            if let Some(x) = g.iter_mut().find(|x| x.0 == p) {
                x.1 = t;
            }
        }
    });
    path.to_string()
}

/// Pinned apps in the user's order, then open apps that are not pinned, in opening order.
/// `monitor`: only windows on that monitor count (each bar shows its own screen's windows).
pub fn dock(pins: &[String], apps: &[App], wins: &[WinInfo], fg: isize, monitor: Option<isize>) -> Vec<DockItem> {
    let mut wins: Vec<&WinInfo> = wins.iter().filter(|w| monitor.is_none_or(|m| w.monitor == m)).collect();
    wins.sort_by_key(|w| w.seq);
    let mut used = vec![false; wins.len()];
    let mut out = vec![];
    // Precompute app group keys once so 200 apps x 60 windows never allocates inside the inner loop.
    let app_keys: Vec<String> = apps.iter().map(|a| a.group_key()).collect();
    let mut by_id: HashMap<&str, usize> = HashMap::with_capacity(apps.len());
    let mut by_group: HashMap<&str, usize> = HashMap::with_capacity(apps.len());
    let mut by_path: HashMap<String, usize> = HashMap::with_capacity(apps.len());
    for (idx, a) in apps.iter().enumerate() {
        by_id.entry(a.id.as_str()).or_insert(idx);
        by_group.entry(app_keys[idx].as_str()).or_insert(idx);
        if !a.path.is_empty() {
            by_path.entry(a.path.to_lowercase()).or_insert(idx);
        }
    }
    let matches_idx = |idx: usize, w: &WinInfo| {
        let a = &apps[idx];
        w.group == app_keys[idx] || (!w.aumid.is_empty() && w.aumid == a.id) || (!a.path.is_empty() && w.exe.eq_ignore_ascii_case(&a.path))
    };
    for p in pins {
        let Some(&idx) = by_id.get(p.as_str()) else {
            // a file, folder or program pinned by its path (dropped on the bar)
            if let Some(path) = p.strip_prefix(PATH_PIN) {
                let target = pin_exe(path);
                let mut it = DockItem { key: path.to_lowercase(), name: path_pin_name(path), icon: format!("exe:{path}"), app_id: Some(p.clone()), pinned: true, folder: is_folder(path), ..Default::default() };
                for (i, w) in wins.iter().enumerate() {
                    if !used[i] && w.exe.eq_ignore_ascii_case(&target) {
                        used[i] = true;
                        it.windows.push(w.hwnd);
                        it.active |= w.hwnd == fg;
                        it.attention |= w.attention;
                    }
                }
                out.push(it);
            } else if !p.starts_with(FOLDER) {
                // never dropped from sight (Sajjad 2026-11-29: pins seemed gone after a restart): the app list may
                // not hold it yet at sign-in; it shows with the shell's icon for its id and starts the same way
                let mut it = DockItem { key: p.clone(), name: lost_pin_name(p), icon: format!("app:{p}"), app_id: Some(p.clone()), pinned: true, ..Default::default() };
                for (i, w) in wins.iter().enumerate() {
                    if !used[i] && (w.group == *p || (!w.aumid.is_empty() && w.aumid == *p)) {
                        used[i] = true;
                        it.windows.push(w.hwnd);
                        it.active |= w.hwnd == fg;
                        it.attention |= w.attention;
                    }
                }
                out.push(it);
            }
            continue;
        };
        let a = &apps[idx];
        let mut it = DockItem { key: app_keys[idx].clone(), name: a.name.clone(), icon: format!("app:{}", a.id), app_id: Some(a.id.clone()), pinned: true, ..Default::default() };
        for (i, w) in wins.iter().enumerate() {
            if !used[i] && matches_idx(idx, w) {
                used[i] = true;
                it.windows.push(w.hwnd);
                it.active |= w.hwnd == fg;
                it.attention |= w.attention;
            }
        }
        out.push(it);
    }
    let mut extra: Vec<DockItem> = vec![];
    for (i, w) in wins.iter().enumerate() {
        if used[i] {
            continue;
        }
        match extra.iter_mut().find(|d| d.key == w.group) {
            Some(d) => {
                d.windows.push(w.hwnd);
                d.active |= w.hwnd == fg;
                d.attention |= w.attention;
            }
            None => {
                let app_idx = by_group
                    .get(w.group.as_str())
                    .copied()
                    .or_else(|| (!w.aumid.is_empty()).then(|| by_id.get(w.aumid.as_str()).copied()).flatten())
                    .or_else(|| (!w.exe.is_empty()).then(|| by_path.get(&w.exe.to_lowercase()).copied()).flatten());
                let app = app_idx.map(|k| &apps[k]);
                let name = app.map(|a| a.name.clone()).unwrap_or_else(|| if w.title.is_empty() { std::path::Path::new(&w.exe).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { w.title.clone() });
                let icon = match app {
                    Some(a) => format!("app:{}", a.id),
                    None if !w.exe.is_empty() => format!("exe:{}", w.exe),
                    None => format!("hwnd:{}", w.hwnd),
                };
                // a program no app lists (a portable exe: Sajjad's self-contained v2rayN) can be pinned by its path
                let app_id = app.map(|a| a.id.clone()).or_else(|| exe_pin(&w.exe));
                extra.push(DockItem { key: w.group.clone(), name, icon, app_id, windows: vec![w.hwnd], active: w.hwnd == fg, attention: w.attention, pinned: false, folder: false });
            }
        }
    }
    out.extend(extra);
    out
}

/// Status island + quick panel values (read on a worker; changes nothing).
#[derive(Clone, Debug, Default)]
pub struct Status {
    /// only the quick part was read (`read_status_light`): the rest keeps what the bar already has
    pub light: bool,
    /// the desktop background (quick panel)
    pub background: settings::Background,
    pub kb_mark: String,
    pub proxy_on: bool,
    pub proxy_server: String,
    pub wifi_radio: Option<bool>,
    pub bt_radio: Option<bool>,
    pub wifi_ssid: String,
    pub wifi_signal: u32,
    pub online: bool,
    pub volume: u32,
    pub muted: bool,
    pub mic_muted: Option<bool>,
    pub sound_device: String,
    pub battery: settings::Battery,
    pub dark: bool,
    pub accent: Option<u32>,
    pub brightness: Option<u32>,
    pub vpns: Vec<settings::Vpn>,
    /// Native Windows built-in VPN profiles (RAS)
    pub ras_vpns: Vec<rtbcore::rasvpn::RasProfile>,
    pub media: Option<media::Track>,
    pub media_all: Vec<media::Track>,
    /// decoded album art of every player that has one (key = "app|title|artist")
    pub media_art: Vec<(String, rtbcore::icons::Image)>,
    /// airplane mode, hotspot, energy saver, night light
    pub quick: rtbcore::quick::Quick,
    /// Do Not Disturb / Focus Assist (synced with Windows via WNF)
    pub dnd: Option<bool>,
    /// Windows waits for a restart to finish its updates
    pub restart_due: bool,
    /// unread notifications in Windows' own centre (None: not counted, or not allowed)
    pub unread: Option<u32>,
}

/// Full read (about 100-150 ms; run off the UI thread, COM initialised).
/// Quick Settings is open: every status read is a full one (its tiles and sliders show everything).
pub static STATUS_FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The quick part of the status, for the bar while no page needs the rest: brightness (WMI), the radios, the VPNs
/// (a process walk), the media, the wallpaper and the Quick Settings states stay as `prev` had them. A full read
/// took ~115 ms of CPU every 3 s; the bar shows none of these. The UI keeps its own newer values of the rest.
pub fn read_status_light(prev: &Status) -> Status {
    let (apps_dark, _) = settings::dark_mode();
    let px = settings::proxy();
    let wf = settings::wifi();
    let vol = audio::volume().unwrap_or_default();
    let online = wf.connected || !settings::adapters_up().iter().all(|(n, d)| n.to_lowercase().contains("loopback") || d.to_lowercase().contains("loopback"));
    Status {
        kb_mark: settings::keyboard_language().1,
        proxy_on: px.on(),
        proxy_server: px.server.clone(),
        wifi_ssid: wf.ssid,
        wifi_signal: wf.signal,
        online,
        volume: vol.level,
        muted: vol.muted,
        sound_device: vol.device,
        battery: settings::battery(),
        dark: apps_dark,
        accent: settings::windows_accent(),
        dnd: rtbcore::dnd_focus::is_on(),
        light: true,
        ..prev.clone()
    }
}

/// The covers of the tracks playing now (a few at most), so a cover is read and decoded once per track.
static MEDIA_ART_CACHE: std::sync::Mutex<Vec<(String, Option<rtbcore::icons::Image>)>> = std::sync::Mutex::new(vec![]);

fn load_media_art(tr: &media::Track) -> Option<(String, rtbcore::icons::Image)> {
    if !tr.has_art || tr.title.is_empty() {
        return None;
    }
    let key = crate::qextra::media_art_key(tr);
    if let Ok(g) = MEDIA_ART_CACHE.lock() {
        if let Some((_, img)) = g.iter().find(|x| x.0 == key) {
            return img.clone().map(|i| (key, i));
        }
    }
    let img = media::art_for(Some(&tr.app)).ok().and_then(|b| rtbcore::icons::decode_bytes(&b, 100));
    if let Ok(mut g) = MEDIA_ART_CACHE.lock() {
        // one cover per player: the track before goes
        g.retain(|x| !x.0.starts_with(&format!("{}|", tr.app)));
        g.push((key.clone(), img.clone()));
        if g.len() > 6 {
            g.remove(0);
        }
    }
    img.map(|i| (key, i))
}

pub fn read_status() -> Status {
    let (apps_dark, _) = settings::dark_mode();
    let px = settings::proxy();
    let wf = settings::wifi();
    let radios = settings::radios().unwrap_or_default();
    let radio = |k: &str| radios.iter().find(|(n, _)| n == k).map(|(_, on)| *on);
    let vol = audio::volume().unwrap_or_default();
    let mic_muted = audio::mic_volume().ok().map(|v| v.muted);
    let ups = settings::adapters_up();
    let online = wf.connected || !ups.iter().all(|(n, d)| n.to_lowercase().contains("loopback") || d.to_lowercase().contains("loopback"));
    let media_cur = media::current().ok().flatten();
    let media_all = media::all().unwrap_or_default();
    let media_art: Vec<_> = if media_all.is_empty() { media_cur.iter().filter_map(load_media_art).collect() } else { media_all.iter().take(6).filter_map(load_media_art).collect() };
    Status {
        kb_mark: settings::keyboard_language().1,
        quick: rtbcore::quick::read(),
        proxy_on: px.on(),
        proxy_server: px.server.clone(),
        wifi_radio: radio("WiFi"),
        bt_radio: radio("Bluetooth"),
        wifi_ssid: wf.ssid,
        wifi_signal: wf.signal,
        online,
        volume: vol.level,
        muted: vol.muted,
        mic_muted,
        sound_device: vol.device,
        battery: settings::battery(),
        dark: apps_dark,
        accent: settings::windows_accent(),
        brightness: settings::brightness(),
        vpns: settings::vpns(),
        ras_vpns: rtbcore::rasvpn::profiles(),
        media: media_cur,
        media_all,
        media_art,
        background: settings::background(),
        dnd: rtbcore::dnd_focus::is_on(),
        restart_due: settings::power_state().0,
        unread: crate::signs::COUNT.load(std::sync::atomic::Ordering::SeqCst).then(rtbcore::notifs::unread).flatten(),
        light: false,
    }
}

/// Every motion's time is multiplied by this (Sajjad 2026-11-29: «سرعت همه انیمیشن ها رو بیشتر کنید ... حس سرعت هم
/// بده»): about 40 % shorter than before, still eased out so it lands softly.
pub const ANIM: f32 = 0.6;

/// Windows' "Animation effects" are off (read when a page opens): things change place without a glide.
pub static CALM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A picture file (an app's own icon may be one; else its file's icon is taken).
pub fn is_picture(p: &str) -> bool {
    let l = p.to_lowercase();
    [".png", ".jpg", ".jpeg", ".bmp", ".webp", ".gif", ".jfif"].iter().any(|e| l.ends_with(e))
}

/// Eased values by key (hover, press, on/off, a sliding mark): the pages' small motions. `get` returns the value
/// now; while any value still moves, `until` says how long the pages must keep painting.
#[derive(Default)]
pub struct Fx {
    vals: HashMap<String, (f32, f32, std::time::Instant, f32)>,
    pub until: Option<std::time::Instant>,
}

impl Fx {
    pub fn get(&mut self, key: &str, target: f32, dur: f32) -> f32 {
        // Windows' "Animation effects" off: only a trace of motion
        let dur = if CALM.load(std::sync::atomic::Ordering::Relaxed) { 0.001 } else { dur * ANIM };
        let now = std::time::Instant::now();
        let ease = |e: &(f32, f32, std::time::Instant, f32)| {
            let k = (now.duration_since(e.2).as_secs_f32() / e.3.max(0.001)).min(1.0);
            (e.0 + (e.1 - e.0) * (1.0 - (1.0 - k).powi(3)), k < 1.0)
        };
        // first sight: no motion (a page that opens shows its state at once)
        let e = self.vals.entry(key.to_string()).or_insert((target, target, now, dur));
        if (e.1 - target).abs() > 1e-4 {
            let (cur, _) = ease(e);
            *e = (cur, target, now, dur);
        }
        let (v, running) = ease(e);
        if running && (e.1 - e.0).abs() > 1e-4 {
            let end = e.2 + std::time::Duration::from_secs_f32(e.3);
            self.until = Some(self.until.map_or(end, |u| u.max(end)));
        }
        v
    }
    pub fn running(&self) -> bool {
        self.until.is_some_and(|u| std::time::Instant::now() < u)
    }
    /// The value a key is set to (0 when it has none), without moving it.
    pub fn peek(&self, key: &str) -> f32 {
        self.vals.get(key).map(|e| e.1).unwrap_or(0.0)
    }
    /// Something drawn moves by itself (the AI page's light while a picture is made): keep painting a little longer.
    pub fn has(&self, key: &str) -> bool {
        self.vals.contains_key(key)
    }
    pub fn keep(&mut self, secs: f32) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs_f32(secs);
        self.until = Some(self.until.map_or(end, |u| u.max(end)));
    }
    /// Forget a value: the next `get` shows its target at once (a page that opens again starts fresh).
    pub fn forget(&mut self, key: &str) {
        self.vals.remove(key);
    }
    /// Forget every value whose key starts with `pre`.
    pub fn forget_all(&mut self, pre: &str) {
        self.vals.retain(|k, _| !k.starts_with(pre));
    }
    /// Set a value with no motion (it follows something that moves by itself, like the magnifier).
    pub fn snap(&mut self, key: &str, v: f32) {
        self.vals.insert(key.to_string(), (v, v, std::time::Instant::now(), 0.0));
    }
}

/// A grid of Start tiles as it is drawn (page coordinates): its corner, the cell size, how many tiles it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SGrid {
    pub x: f32,
    pub y: f32,
    pub cw: f32,
    pub ch: f32,
    pub n: usize,
    pub cols: usize,
}

/// Where a carried Start tile goes when it is let go now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DropAt {
    /// nowhere: it goes back
    #[default]
    None,
    /// between two tiles: its place in the list as shown (0..=n, the carried tile still counted in its own place).
    /// `tail`: the pointer is at the end of a row, so the mark sits after tile `at - 1`, not before tile `at`
    Gap { at: usize, tail: bool },
    /// on the middle of tile k: the two make a folder (or it joins the folder)
    Onto(usize),
}

impl SGrid {
    pub fn rows(&self) -> usize {
        self.n.div_ceil(self.cols.max(1)).max(1)
    }

    pub fn cell(&self, i: usize) -> crate::gfx::R {
        let c = self.cols.max(1);
        crate::gfx::R::new(self.x + (i % c) as f32 * self.cw, self.y + (i / c) as f32 * self.ch, self.cw, self.ch)
    }

    /// The rows that hold tiles.
    pub fn bounds(&self) -> crate::gfx::R {
        crate::gfx::R::new(self.x, self.y, self.cols as f32 * self.cw, self.rows() as f32 * self.ch)
    }

    /// Where a tile carried to (px, py) would go. The places are fixed (no tile moves away while one is carried):
    /// the middle half of a tile makes a folder (`merge`), its left and right quarters and the room around the grid
    /// mean "between these two". `hole`: the carried tile's own place. `prev`: the answer before (a pointer that
    /// wobbles on a border does not flip it).
    pub fn drop_at(&self, px: f32, py: f32, hole: Option<usize>, merge: bool, prev: DropAt) -> DropAt {
        if self.n == 0 || self.cols == 0 || self.cw <= 0.0 || self.ch <= 0.0 {
            return DropAt::None;
        }
        let b = self.bounds();
        let (mx, my) = (self.cw * 0.3, self.ch * 0.25);
        if px < b.x - mx || px > b.r() + mx || py < b.y - my || py > b.b() + my {
            return DropAt::None;
        }
        let row = (((py - self.y) / self.ch).floor().max(0.0) as usize).min(self.rows() - 1);
        let u = ((px - self.x) / self.cw).clamp(0.0, self.cols as f32 - 0.001);
        let col = u.floor() as usize;
        let f = u - col as f32;
        let k = row * self.cols + col;
        if k >= self.n {
            // the empty room after the last tile
            return DropAt::Gap { at: self.n, tail: true };
        }
        if hole == Some(k) {
            return DropAt::Gap { at: k, tail: false };
        }
        // a folder forms only on the tile itself, not in the room around the grid
        if merge && b.has(px, py) {
            let edge = if prev == DropAt::Onto(k) { 0.15 } else { 0.25 };
            if f >= edge && f <= 1.0 - edge {
                return DropAt::Onto(k);
            }
        }
        let before = match prev {
            DropAt::Gap { at, .. } if at == k => f < 0.58,
            DropAt::Gap { at, .. } if at == k + 1 => f < 0.42,
            _ => f < 0.5,
        };
        if before { DropAt::Gap { at: k, tail: false } } else { DropAt::Gap { at: k + 1, tail: true } }
    }

    /// A place next to the carried tile's own: dropped there, nothing changes.
    pub fn stays(at: usize, hole: Option<usize>) -> bool {
        hole.is_some_and(|h| at == h || at == h + 1)
    }

    /// The row (counted from 0) a place's mark is drawn in.
    fn mark_row(&self, at: usize, tail: bool) -> usize {
        let c = self.cols.max(1);
        if at > 0 && at % c == 0 && (tail || at >= self.n) { at / c - 1 } else { at / c }
    }

    /// Where the mark of a place is drawn: the x of the line and the top of its row.
    pub fn mark(&self, at: usize, tail: bool) -> (f32, f32) {
        let c = self.cols.max(1);
        let row = self.mark_row(at, tail);
        (self.x + (at - row * c) as f32 * self.cw, self.y + row as f32 * self.ch)
    }

    /// How far tile i moves aside for the mark of `gap` (-1 .. 1 of the full step; the two next to it move most).
    pub fn part(&self, i: usize, gap: Option<(usize, bool)>) -> f32 {
        let Some((at, tail)) = gap else { return 0.0 };
        if i / self.cols.max(1) != self.mark_row(at, tail) {
            return 0.0;
        }
        let (d, sign) = if i < at { (at - 1 - i, -1.0) } else { (i - at, 1.0) };
        sign * [1.0, 0.5, 0.2].get(d).copied().unwrap_or(0.0)
    }
}

/// Put `id` between two neighbours of a list: before `before`, else right after `after`, else at the end. Next to
/// itself it stays where it is.
pub fn move_between(list: &mut Vec<String>, id: &str, before: Option<&str>, after: Option<&str>) {
    if before == Some(id) || after == Some(id) {
        return;
    }
    list.retain(|x| x != id);
    let i = before
        .and_then(|b| list.iter().position(|x| x == b))
        .or_else(|| after.and_then(|a| list.iter().position(|x| x == a)).map(|i| i + 1))
        .unwrap_or(list.len());
    list.insert(i, id.to_string());
}

/// A Start page tile carried by the pointer (page coordinates).
#[derive(Clone, Debug)]
pub struct SDrag {
    /// what is carried: an app id, or a folder ("folder:<name>")
    pub id: String,
    pub name: String,
    /// where it is carried out of: "grp" (a group of the pinned area), "fold:<name>" (the open folder); None from
    /// Frequent, Recently added or All apps (let go on a group, it is pinned there)
    pub src: Option<String>,
    pub x0: f32,
    pub y0: f32,
    pub x: f32,
    pub y: f32,
    /// where the pointer holds the tile, and the tile's size
    pub grab: (f32, f32),
    pub size: (f32, f32),
    pub moved: bool,
    /// the group under the pointer ("grp:<index>", or "new" for the room below the last group), where it goes in
    /// it when let go now, and since when
    pub over: Option<String>,
    pub at: DropAt,
    pub since: std::time::Instant,
    /// over the bar: the pinned place it takes there
    pub bar_at: Option<usize>,
}

/// A group of the pinned area as the Start page drew it last (page coordinates, scrolled).
#[derive(Clone, Debug, Default)]
pub struct GroupDrawn {
    pub gi: usize,
    /// the whole group (its title and its cells), and its title
    pub r: R,
    pub title: R,
    /// the items shown (app ids and "folder:<name>"), in order
    pub items: Vec<String>,
    /// where each item lies with the carried one left out (where a drop lands); the same order, without it
    pub rest: Vec<(String, R)>,
}

/// Where an item carried to (px, py) lands in a group whose items (the carried one left out) lie at `rest`: on the
/// middle of item k it joins it (`merge(k)`: an app onto an app or a folder), else before or after the item under or
/// beside the pointer, or at the end. `prev`: the answer before (a pointer on a border does not flip it).
pub fn group_drop(rest: &[R], px: f32, py: f32, merge: &dyn Fn(usize) -> bool, prev: DropAt) -> DropAt {
    if rest.is_empty() {
        return DropAt::Gap { at: 0, tail: false };
    }
    if let Some(k) = rest.iter().position(|r| r.has(px, py)) {
        let r = rest[k];
        let f = (px - r.x) / r.w.max(1.0);
        let fy = (py - r.y) / r.h.max(1.0);
        if merge(k) {
            let e = if prev == DropAt::Onto(k) { 0.18 } else { 0.28 };
            if f >= e && f <= 1.0 - e && (0.1..=0.92).contains(&fy) {
                return DropAt::Onto(k);
            }
        }
        let before = match prev {
            DropAt::Gap { at, .. } if at == k => f < 0.6,
            DropAt::Gap { at, .. } if at == k + 1 => f < 0.4,
            _ => f < 0.5,
        };
        return if before { DropAt::Gap { at: k, tail: false } } else { DropAt::Gap { at: k + 1, tail: true } };
    }
    let bottom = rest.iter().map(|r| r.b()).fold(f32::MIN, f32::max);
    if py > bottom {
        return DropAt::Gap { at: rest.len(), tail: true };
    }
    // beside the items: the nearest one in the pointer's row band
    let mut best: Option<(f32, usize)> = None;
    for (k, r) in rest.iter().enumerate() {
        if py >= r.y && py <= r.b() {
            let d = if px < r.x { r.x - px } else { (px - r.r()).max(0.0) };
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, k));
            }
        }
    }
    match best {
        Some((_, k)) if px < rest[k].cx() => DropAt::Gap { at: k, tail: false },
        Some((_, k)) => DropAt::Gap { at: k + 1, tail: true },
        None => DropAt::Gap { at: rest.len(), tail: true },
    }
}

/// A section of the Start page carried by its handle in edit mode (page coordinates): the section, the pointer,
/// where the pointer holds it, and the place it would take now (among the shown sections; for the All apps column:
/// 0 the left side, 1 the right).
#[derive(Clone, Debug)]
pub struct SecDrag {
    pub key: String,
    pub x0: f32,
    pub y0: f32,
    pub x: f32,
    pub y: f32,
    pub grab: (f32, f32),
    pub moved: bool,
    pub to: usize,
    /// carried up over the columns: it takes the whole width
    pub wide: bool,
}

/// A section as the Start page drew it last: its key, its apps in the shown order, its rectangle (page
/// coordinates, scrolled), and for a group its tile grid.
#[derive(Clone, Debug, Default)]
pub struct SecDrawn {
    pub key: String,
    pub ids: Vec<String>,
    pub r: R,
    pub grid: Option<SGrid>,
}

impl SDrag {
    /// Resting on another tile's middle for a moment (0.15 s): the ring shows that the two make a folder.
    pub fn merge_on(&self) -> Option<usize> {
        match self.at {
            DropAt::Onto(k) if self.since.elapsed().as_secs_f32() >= 0.15 => Some(k),
            _ => None,
        }
    }

    /// The place between two tiles it would take (None next to its own place `hole`: nothing would change).
    pub fn gap(&self, hole: Option<usize>) -> Option<(usize, bool)> {
        match self.at {
            DropAt::Gap { at, tail } if !SGrid::stays(at, hole) => Some((at, tail)),
            _ => None,
        }
    }
}

pub struct Model {
    /// the pages' small motions (hover, press, switches)
    pub fx: Fx,
    /// the bar's motions (app tiles sliding to new places)
    pub fxb: Fx,
    /// a Start page tile being dragged
    pub sdrag: Option<SDrag>,
    /// Quick Settings: the tile page shown, the grid as drawn, a carried tile, the tile that was just dropped (it
    /// settles on top), the wheel turned so far and the last page turn by wheel
    pub qtpage: usize,
    pub qgrid: QGrid,
    pub qdrag: Option<QDrag>,
    pub qland: Option<(String, std::time::Instant)>,
    pub qwheel: (f32, Option<std::time::Instant>, Option<std::time::Instant>),
    /// when the last one was let go, and which (its marks fade out, its lifted plate too)
    pub sdrag_end: Option<(std::time::Instant, String)>,
    /// the Start page as last drawn: its sections (with their apps and grids), the things the arrows walk through
    /// (rect, hit, column: 0 All apps, 1 the right column), the two columns' rectangles (All apps, the right one)
    pub start_secs: Vec<SecDrawn>,
    pub start_nav: Vec<(R, crate::ui::Hit, u8)>,
    pub start_cols: (R, R),
    /// Start's edit mode (sections show handles and hide buttons), a section carried by its handle
    pub start_edit: bool,
    pub secdrag: Option<SecDrag>,
    /// the folder open over the page (its apps, most used first), its scroll, and its glass as last drawn
    pub open_folder: Option<String>,
    /// the folder last open (its card fades out with its name)
    pub fold_last: String,
    pub fold_scroll: f32,
    pub fold_r: R,
    /// the pinned area's groups as last drawn (where a carried app or folder lands), and the room below the last
    /// group that takes a drop as a new group
    pub start_grps: Vec<GroupDrawn>,
    /// where the groups' block starts (x of the column, y of its unscrolled top): carried items glide from there
    pub grp_origin: (f32, f32),
    pub new_group_r: Option<R>,
    /// the right column's scroll offset, and where it glides to
    pub sec_scroll: f32,
    pub sec_target: f32,
    /// the name being typed: "folder:<name>" (the open folder's title) or "group:<index>" (a group's title)
    pub rename_key: Option<String>,
    /// a pinned app carried along the bar: its id, the pointer's x (bar coordinates), above the bar (unpins)
    pub ddrag: Option<(String, f32, bool)>,
    /// where a Start page app would land on the bar (x of the mark)
    pub dock_drop: Option<f32>,
    /// the in-page menu: when it opened, the last one shown, and the one fading out
    pub ctx_t0: Option<std::time::Instant>,
    pub ctx_last: Option<Ctx>,
    pub ctx_out: Option<(Ctx, std::time::Instant)>,
    /// a new keyboard language while the status island is folded away: a small island shows it for a moment
    pub lang_pop: Option<std::time::Instant>,
    pub cfg: Config,
    pub apps: Vec<App>,
    pub windows: Vec<WinInfo>,
    pub fg: isize,
    pub status: Status,
    pub clock: datetime::ClockText,
    pub meter: meter::Sample,
    pub cpu_hist: VecDeque<f32>,
    pub activities: Vec<progress::Activity>,
    pub tray: Vec<tray::TrayIcon>,
    pub icons: HashMap<String, Option<Image>>,
    pub recent: Vec<Recent>,
    /// Start's "Recent": apps installed lately (id, seconds since), newest first; never files (Sajjad 2026-11-29)
    pub new_apps: Vec<(String, u64)>,
    /// launcher: the search text (a real text box)
    pub query: crate::field::Field,
    /// the text as typed before a wrong-layout fix (the ↺ chip puts it back)
    pub undo: Option<String>,
    pub results: search::Results,
    pub sel: usize,
    pub ws: crate::workspaces::Workspaces,
    /// Windows' virtual desktops (left island "Desktops"): labels in order, and the current one
    pub vdesks: Vec<String>,
    pub vdesk_cur: usize,
    /// calendar page: the Jalali month shown, the chosen day, and time.ir's cached occasions per month
    pub cal_month: (i64, i64),
    pub cal_sel: (i64, i64, i64),
    pub cal_events: HashMap<(i64, i64), Vec<rtbcore::timeir::Event>>,
    /// the hover plate while it glides between two tiles (motion)
    pub hover_glide: Option<crate::gfx::R>,
    /// Start page: which view, and when the last view change started (slide)
    pub start_view: StartView,
    /// the page opened from the Search button with "Search page: Centre": it sits in the middle of the screen
    pub page_centre: bool,
    /// the Start page now opening was asked for by Search
    pub open_from_search: bool,
    /// the view before the last change (it slides out)
    pub prev_view: StartView,
    /// the folder name being typed (a real text box: caret, selection, words, undo)
    pub renaming: Option<crate::field::Field>,
    /// a press (0), drag (1) or double-click (2) at page x in the text box that has the keys (Shift held),
    /// placed by the next paint (it measures the text)
    pub fptr: Option<(f32, bool, u8)>,
    /// the button is down in that box: moves select
    pub fdrag: bool,
    /// the last press in a box (a second one soon after, near it, is a double-click)
    pub flast: Option<(std::time::Instant, f32)>,
    /// the text caret in the focused field is shown (blinks)
    pub caret: bool,
    pub view_t0: Option<std::time::Instant>,
    /// All apps list: scroll offset in pixels, and where it is gliding to
    pub all_scroll: f32,
    pub all_target: f32,
    /// the letter grid of All apps is open
    pub letters: bool,
    /// search page scope: 0 all, 1 apps, 2 files, 3 settings, 4 windows
    pub scope: usize,
    /// the scope was picked by a typed filter (:app, :file, :set); it goes back to All when the filter goes
    pub scope_by_filter: bool,
    pub searches: Vec<String>,
    /// the open in-page menu
    pub ctx: Option<Ctx>,
    /// the element under the pointer, and the one pressed (press effect)
    pub hover: Option<crate::ui::Hit>,
    pub pressed: Option<crate::ui::Hit>,
    /// the selection plate while it glides (motion)
    pub plate: Option<crate::gfx::R>,
    /// a power action waiting for its second Enter in the search page
    pub armed: Option<String>,
    /// AI wallpapers: the state, the prompt, the switch and whether a key is saved (read when a page opens)
    pub ai: AiState,
    pub ai_prompt: String,
    /// the newest picture in Pictures\AI wallpapers (the AI page shows it before a new one is made)
    pub ai_last: Option<String>,
    pub ai_on: bool,
    pub ai_key: bool,
    /// the picture maker is the user's own Gemini key (else the free one)
    pub ai_gemini: bool,
    /// the Quick Settings page, its data, the open row, the row being changed, a message (row key, text, error)
    pub qpage: QPage,
    /// when the page last changed (the new page fades in)
    pub qpage_t0: Option<std::time::Instant>,
    /// the page shown before it: it slides out while the new one slides in
    pub qpage_prev: QPage,
    pub qdata: QData,
    pub qopen: Option<String>,
    pub qbusy: Option<String>,
    pub qmsg: Option<(String, String, bool)>,
    /// Wi-Fi page: connect automatically, the typed key and hidden network name
    pub qauto: bool,
    pub qpass: String,
    pub qssid: String,
    /// Bluetooth page: inline pairing PIN and which device id is asking for it
    pub qbt_pin: String,
    pub qbt_pin_for: Option<String>,
    /// Quick Settings media card: chosen player index and last drawn seek track rect
    pub media_idx: usize,
    pub media_seek_r: crate::gfx::R,
    /// how far the page's list is scrolled (pixels)
    pub qscroll: f32,
    /// the Settings window: the open section's page scrolls when it is taller than the window
    pub set_scroll: f32,
    /// the dock overflow panel scroll offset (pixels)
    pub ovf_scroll: f32,
    /// window preview grid scroll offset (pixels)
    pub prev_scroll: f32,
    /// keyboard focus on the bar (bar index, focused hit) and in the active panel/menu (G6)
    pub bar_focus: Option<(usize, crate::ui::Hit)>,
    pub bar_focus_snap: bool,
    pub panel_focus: Option<crate::ui::Hit>,
    pub panel_focus_snap: bool,
    /// the open Settings section (setpage::SECTIONS), and the way its page came in (1 from below, -1 from above)
    pub set_sec: u8,
    pub set_dir: f32,
    /// the AI search sign-ins kept on this PC (both sites can be signed in): (provider "deepseek" | "mistral", what
    /// its row says), read from aiweb when Settings opens and after a sign-in window closes
    pub ai_accounts: Vec<(String, String)>,
    /// height of the monitor the open panel is on (tall pages fit under a top status area), and its width
    pub scr_h: f32,
    pub scr_w: f32,
    /// the screen edge of the island the open page, menu or tooltip belongs to: it opens beside that island,
    /// toward the middle of the screen
    pub pop_edge: Edge,
    /// the island the open page belongs to, when the page lines up with its end at a screen wall (ui::to_wall)
    pub pop_isl: crate::gfx::R,
    /// the layout of the app in front (the language list checks it)
    pub kb_hkl: isize,
    /// the mark that was shown before a language change, and when it changed (the marks slide past each other)
    pub kb_anim: Option<(String, std::time::Instant)>,
    /// the dock menu's app: its jump list "Recent" items (name, path)
    pub jump: Vec<(String, String)>,
    /// full jump list sections (Pinned, custom categories, Frequent, Recent, Tasks), loaded asynchronously
    pub jump_sections: Vec<rtbcore::jumplist::JumpSection>,
    /// the dock menu's app: what its on/off rows show (read from Windows when the menu opens)
    pub dmenu: DockMenuInfo,
    /// installed keyboard layouts (HKL, language, name), read when the language list opens
    pub layouts: Vec<(isize, u16, String)>,
    /// only the Settings page runs (the bar is off; the on/off switch there starts it)
    pub standalone: bool,
    /// the text field being typed in (a real text box)
    pub edit: Option<(EditField, crate::field::Field)>,
    /// wallpaper thumbnails are read right here (screenshots) instead of on a worker
    pub thumbs_sync: bool,
    /// how many results (best match first) the page could show; keys never select past them
    pub shown: usize,
    /// the bar button whose page is open (Start or Search): it shows the mark an open app has
    pub page_on: Option<crate::ui::Hit>,
    /// the bar being drawn: its motions have their own keys (two screens never fight over one mark)
    pub bar_i: usize,
    /// the island window being drawn (bar coordinates): only what lies in it is drawn
    pub draw_only: Option<crate::gfx::R>,
    /// only this piece of the bar is drawn (motion.rs: the compositor moves the pieces)
    pub part: Option<crate::ui::Part>,
    /// the search whose file results are still wanted
    pub search_gen: u64,
    /// the open apps that are not pinned, in the order the user dragged them to (dock keys)
    pub run_order: Vec<String>,
    /// window handle currently hovered by an external file drag over a preview card (G13)
    pub dnd_hover_preview: Option<isize>,
    /// USB drives plugged in, printers with a job, a few words at the tray's place (signs.rs)
    pub usb: Vec<rtbcore::hwstatus::UsbDevice>,
    pub prints: Vec<rtbcore::hwstatus::PrintQueue>,
    pub sign_say: Option<String>,
    /// windows that ask for attention, and since when
    pub calls: HashMap<isize, std::time::Instant>,
    /// active ITaskbarList3 progress bars and overlay icons by window handle
    pub win_badges: HashMap<isize, rtbcore::tray::WinBadge>,
    /// live dynamic window icons (WM_SETICON overriding class icon, e.g. Windscribe connected badge)
    pub live_icons: HashMap<isize, isize>,
    /// Tray overflow popup: pin-editing mode (clicking an icon pins/unpins it onto the status island)
    pub tray_pin_mode: bool,
    /// external file drag hovering over a running dock app: (bar, dock_idx)
    pub dnd_hover_dock: Option<(usize, usize)>,
    /// hover and press motions (read while drawing with the model borrowed)
    pub fxh: std::cell::RefCell<Fx>,
    /// Start: the steps back and forward, the message with its Undo (text, when, with a button)
    pub steps: Steps,
    pub toast: Option<(String, std::time::Instant, bool)>,
    /// All apps over the whole page
    pub all_wide: bool,
    pub browse_groups: bool,
    /// the page pulled by its edge: which sides (left -1 / right 1, top -1), the press, the size then
    pub rsz: Option<(i8, i8, (f32, f32), (f32, f32))>,
    /// a folder's right edge pulled: its name, where the press was, its cells then, a cell's width
    pub fsz: Option<(String, f32, f32, f32)>,
    /// the app whose name and icon are being changed, and where its card points to
    pub look_of: Option<(String, R)>,
    /// Alt is down: the first nine apps show their number
    pub alt_on: bool,
    /// where the open folder grows out of
    pub fold_from: R,
    /// the arrows (or the pointer) picked something: only then its plate shows
    pub sel_on: bool,
    /// where the two columns start (above them: the sections over the whole width)
    pub start_top: f32,
    /// the cut name shown in full now: its cell, the name
    pub tip_for: Option<(R, String)>,
    pub look_last: Option<(String, R)>,
    /// the cells in a row of the sections' grid as drawn
    pub cols_now: usize,
    /// read from Windows when Start opens: it waits for a restart, the PC can hibernate, the user's picture
    pub restart_due: bool,
    pub can_hibernate: bool,
    pub face: Option<String>,
    /// optional background icon loader (when Some, cache-miss icons load off the UI thread)
    pub icon_req_tx: Option<std::sync::mpsc::Sender<(String, String, u32, bool)>>,
}

impl Model {
    pub fn new(cfg: Config) -> Model {
        let ws = crate::workspaces::Workspaces::new(&cfg.workspaces);
        Model {
            cfg,
            apps: vec![],
            windows: vec![],
            fg: 0,
            status: Status::default(),
            clock: datetime::now(),
            meter: meter::Sample::default(),
            cpu_hist: VecDeque::new(),
            activities: vec![],
            tray: vec![],
            icons: HashMap::new(),
            recent: vec![],
            new_apps: vec![],
            query: crate::field::Field::default(),
            undo: None,
            results: search::Results::default(),
            sel: 0,
            ws,
            vdesks: vec!["1".into()],
            vdesk_cur: 0,
            cal_month: (1405, 1),
            cal_sel: (1405, 1, 1),
            cal_events: HashMap::new(),
            hover_glide: None,
            start_view: StartView::Home,
            page_centre: false,
            open_from_search: false,
            prev_view: StartView::Home,
            renaming: None,
            fptr: None,
            fdrag: false,
            flast: None,
            caret: true,
            view_t0: None,
            all_scroll: 0.0,
            all_target: 0.0,
            letters: false,
            scope: 0,
            scope_by_filter: false,
            searches: vec![],
            ctx: None,
            hover: None,
            pressed: None,
            fx: Fx::default(),
            fxb: Fx::default(),
            sdrag: None,
            qtpage: 0,
            qgrid: QGrid::default(),
            qdrag: None,
            qland: None,
            qwheel: (0.0, None, None),
            sdrag_end: None,
            start_secs: vec![],
            start_nav: vec![],
            start_cols: (R::default(), R::default()),
            start_edit: false,
            secdrag: None,
            open_folder: None,
            fold_last: String::new(),
            fold_scroll: 0.0,
            fold_r: R::default(),
            start_grps: vec![],
            grp_origin: (0.0, 0.0),
            new_group_r: None,
            sec_scroll: 0.0,
            sec_target: 0.0,
            rename_key: None,
            ddrag: None,
            dock_drop: None,
            ctx_t0: None,
            ctx_last: None,
            ctx_out: None,
            lang_pop: None,
            plate: None,
            armed: None,
            shown: usize::MAX,
            page_on: None,
            bar_i: 0,
            draw_only: None,
            part: None,
            thumbs_sync: false,
            win_badges: HashMap::new(),
            live_icons: HashMap::new(),
            tray_pin_mode: false,
            dnd_hover_dock: None,
            dnd_hover_preview: None,
            usb: vec![],
            prints: vec![],
            sign_say: None,
            calls: HashMap::new(),
            run_order: vec![],
            icon_req_tx: None,
            fxh: std::cell::RefCell::new(Fx::default()),
            steps: Steps::default(),
            toast: None,
            all_wide: false,
            browse_groups: false,
            rsz: None,
            fsz: None,
            look_of: None,
            alt_on: false,
            fold_from: R::default(),
            sel_on: false,
            start_top: 0.0,
            tip_for: None,
            look_last: None,
            cols_now: 8,
            restart_due: false,
            can_hibernate: false,
            face: None,
            ai: AiState::Idle,
            ai_prompt: String::new(),
            ai_last: None,
            ai_on: false,
            ai_key: false,
            ai_gemini: false,
            layouts: vec![],
            qpage: QPage::None,
            qpage_t0: None,
            qpage_prev: QPage::None,
            qdata: QData::default(),
            qopen: None,
            qbusy: None,
            qmsg: None,
            qauto: true,
            qpass: String::new(),
            qssid: String::new(),
            qbt_pin: String::new(),
            qbt_pin_for: None,
            media_idx: 0,
            media_seek_r: crate::gfx::R::default(),
            qscroll: 0.0,
            set_scroll: 0.0,
            ovf_scroll: 0.0,
            prev_scroll: 0.0,
            bar_focus: None,
            bar_focus_snap: true,
            panel_focus: None,
            panel_focus_snap: true,
            set_sec: 0,
            set_dir: 1.0,
            ai_accounts: vec![],
            scr_h: 0.0,
            scr_w: 0.0,
            pop_edge: Edge::Bottom,
            pop_isl: R::default(),
            kb_hkl: 0,
            kb_anim: None,
            jump: vec![],
            jump_sections: vec![],
            dmenu: DockMenuInfo::default(),
            standalone: false,
            edit: None,
            search_gen: 0,
        }
    }

    /// A soft 0..1 while the pointer is on `hit` (or it is pressed).
    pub fn hot(&self, hit: crate::ui::Hit) -> f32 {
        self.soft("h", hit, self.hover == Some(hit) || self.pressed == Some(hit))
    }
    /// A soft 0..1 while `hit` is pressed.
    pub fn down(&self, hit: crate::ui::Hit) -> f32 {
        self.soft("p", hit, self.pressed == Some(hit))
    }
    /// The caret's strength: it fades out and in instead of blinking hard.
    pub fn caret_k(&self) -> f32 {
        self.fxh.borrow_mut().get("caret", if self.caret { 1.0 } else { 0.0 }, 0.28)
    }
    fn soft(&self, pre: &str, hit: crate::ui::Hit, on: bool) -> f32 {
        let key = format!("{pre}{hit:?}");
        let mut fx = self.fxh.borrow_mut();
        // things never touched keep no entry
        if !on && !fx.has(&key) {
            return 0.0;
        }
        if on && !fx.has(&key) {
            fx.snap(&key, 0.0);
        }
        let v = fx.get(&key, if on { 1.0 } else { 0.0 }, if on { 0.12 } else { 0.22 });
        if !on && v < 0.002 {
            fx.forget(&key);
        }
        v
    }

    /// An app's name on Start: the user's own, else the app's.
    pub fn app_label(&self, id: &str) -> String {
        if let Some(n) = self.cfg.st.alias.get(id) {
            return n.clone();
        }
        self.apps.iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_else(|| lost_pin_name(id))
    }
    /// Its icon's cache key: the user's own picture, else the app's icon.
    pub fn app_key(&self, id: &str) -> String {
        match self.cfg.st.pics.get(id) {
            Some(p) if is_picture(p) => format!("pic:{p}"),
            Some(p) => format!("exe:{p}"),
            None => format!("app:{id}"),
        }
    }
    /// A folder's apps as Start shows them: installed ones, in the chosen order.
    pub fn folder_list(&self, name: &str) -> Vec<String> {
        let score = crate::usage::scores();
        let mut v: Vec<String> = self.cfg.folder_shown(name, &score).into_iter().filter(|id| self.apps.iter().any(|a| a.id == *id)).collect();
        if self.cfg.st.sort == 1 {
            v.sort_by_key(|id| self.app_label(id).to_lowercase());
        }
        v
    }
    /// Before a change of Start named `what`: the way back.
    pub fn mark(&mut self, what: &str) {
        self.steps.mark(what, &self.cfg);
    }
    /// The change is done: a message with its Undo (none when nothing changed after all).
    pub fn done(&mut self, text: String) {
        let n = self.steps.len();
        self.steps.tidy(&self.cfg);
        if self.steps.len() < n {
            return;
        }
        self.toast = Some((text, std::time::Instant::now(), true));
    }

    pub fn dark(&self) -> bool {
        match self.cfg.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::Auto => self.status.dark,
        }
    }

    pub fn accent(&self) -> u32 {
        self.cfg.accent.or(self.status.accent).unwrap_or(0x4CC2FF)
    }

    pub fn push_meter(&mut self, s: meter::Sample) {
        self.cpu_hist.push_back(s.cpu);
        while self.cpu_hist.len() > 30 {
            self.cpu_hist.pop_front();
        }
        self.meter = s;
    }

    /// Best icon key for a dock item: prefers a live dynamic window icon (e.g. Windscribe connected checkmark)
    /// when one of its open windows overrides its static class icon, otherwise the static app/exe/hwnd icon.
    pub fn dock_icon_key(&self, d: &DockItem) -> String {
        // A separate overlay already contains the live state. Keep the
        // shell artwork underneath it even when the app sets a tiny WM_SETICON.
        if self.dock_badge(d).is_some_and(|b| b.overlay_icon != 0 || b.overlay_rgba.is_some()) {
            return d.icon.clone();
        }
        for &hw in &d.windows {
            if let Some(&hicon) = self.live_icons.get(&hw) {
                if hicon != 0 {
                    return format!("liveicon:{hicon}");
                }
            }
        }
        d.icon.clone()
    }

    /// Active ITaskbarList3 progress/overlay badge for a dock item (if any of its open windows reported one).
    pub fn dock_badge(&self, d: &DockItem) -> Option<&rtbcore::tray::WinBadge> {
        let mut best: Option<&rtbcore::tray::WinBadge> = None;
        for &hw in &d.windows {
            if let Some(wb) = self.win_badges.get(&hw) {
                let rank = |b: &rtbcore::tray::WinBadge| (b.overlay_icon != 0 || b.overlay_rgba.is_some(), b.progress_state != 0);
                if best.is_none_or(|b| rank(wb) > rank(b)) {
                    best = Some(wb);
                }
            }
        }
        best
    }

    /// Indices into `self.tray` of tray icons pinned onto the status island (ordered by `tray_pins`).
    pub fn pinned_tray_indices(&self) -> Vec<usize> {
        let mut out = vec![];
        for key in &self.cfg.tray_pins {
            if let Some(idx) = self.tray.iter().position(|ic| !ic.hidden && ic.stable_key() == *key) {
                if !out.contains(&idx) {
                    out.push(idx);
                    if out.len() >= crate::trayui::MAX_TRAY_PINS {
                        break;
                    }
                }
            }
        }
        out
    }

    /// Load one icon synchronously (used on the background icon worker and in screenshot mode).
    pub fn load_icon_raw(key: &str, size: u32, dark: bool) -> Option<Image> {
        let img = if let Some(id) = key.strip_prefix("app:") {
            icons::shell_icon(&format!("shell:AppsFolder\\{id}"), size)
        } else if let Some(p) = key.strip_prefix("exe:") {
            icons::file_icon(p, size)
        } else if let Some(h) = key.strip_prefix("liveicon:").and_then(|h| h.parse::<isize>().ok()) {
            icons::icon_from_hicon(h, size)
        } else if let Some(rest) = key.strip_prefix("overlay:") {
            let h = rest.split(':').next().and_then(|s| s.parse::<isize>().ok()).unwrap_or(0);
            icons::icon_from_hicon(h, size)
        } else if let Some(h) = key.strip_prefix("hwnd:").and_then(|h| h.parse::<isize>().ok()) {
            icons::window_icon(windows::Win32::Foundation::HWND(h as *mut _)).and_then(|i| icons::native_icon(i, size))
        } else if let Some(p) = key.strip_prefix("file:") {
            icons::file_icon(p, size)
        } else if let Some(p) = key.strip_prefix("pic:") {
            icons::picture_thumb(p, size, size)
        } else if let Some(p) = key.strip_prefix("thumb:") {
            icons::picture_thumb(p, size, size * 5 / 8)
        } else {
            None
        };
        if !dark && (key.starts_with("app:") || key.starts_with("hwnd:") || key.starts_with("exe:")) {
            img.map(|i| i.for_light_bar())
        } else {
            img
        }
    }

    /// An icon by cache key ("app:<id>", "exe:<path>", "hwnd:<h>", "liveicon:<hicon>", "overlay:<hicon>:<rev>").
    /// In the live bar (`icon_req_tx.is_some()`), cache misses are dispatched off the UI thread so painting never stalls.
    pub fn icon(&mut self, key: &str, size: u32) -> Option<&Image> {
        let k = format!("{size}|{key}");
        if !self.icons.contains_key(&k) {
            if key.starts_with("thumb:") && !self.thumbs_sync {
                return None;
            }
            if let Some(tx) = &self.icon_req_tx {
                self.icons.insert(k.clone(), None);
                let _ = tx.send((k.clone(), key.to_string(), size, self.dark()));
                return None;
            }
            let img = Self::load_icon_raw(key, size, self.dark());
            self.icons.insert(k.clone(), img);
        }
        self.icons.get(&k).and_then(|x| x.as_ref())
    }

    /// Search; a wrong-layout fix replaces the query with the fixed text and keeps the typed one for undo.
    /// How many files the current scope shows.
    pub fn n_files(&self) -> usize {
        if self.scope == 2 { 12 } else { 5 }
    }

    /// Search. `files`: ask Everything here too (screenshots); the live bar asks it on a worker instead
    /// (`search_gen` tells which answer is still wanted).
    pub fn run_search(&mut self, fix_layout: bool, files: bool) {
        // a typed filter (:app, :file, :set at the start or the end) picks the scope while it is there; the rest of
        // the text is searched (Sajjad 2026-11-29)
        let (filter, text) = search::split_filter(&self.query.text);
        match filter {
            Some(sc) => {
                self.scope = sc;
                self.scope_by_filter = true;
            }
            None if self.scope_by_filter => {
                self.scope = 0;
                self.scope_by_filter = false;
            }
            None => {}
        }
        let (n_files, n_local) = match self.scope {
            0 => (5, 3),
            2 => (12, 3),
            _ => (5, 10),
        };
        self.search_gen += 1;
        self.shown = usize::MAX;
        // a filter is typed on the English layout: the text is never "fixed" then
        self.results = search::run_opts_n(&text, &self.apps, &self.windows, files, fix_layout && filter.is_none(), n_files, n_local);
        // apps the user renamed are found by his name too, and shown under it
        if !self.cfg.st.alias.is_empty() {
            for (id, n) in &self.cfg.st.alias {
                let Some(a) = self.apps.iter().find(|a| a.id == *id) else { continue };
                let hits = &mut self.results.apps;
                if let Some(h) = hits.iter_mut().find(|h| h.target == *id) {
                    h.title = n.clone();
                    h.matched = search::score(&self.results.query, n).map(|x| x.1).unwrap_or_default();
                    continue;
                }
                let one = App { name: n.clone(), ..a.clone() };
                hits.extend(search::search_apps(&self.results.query, &[one], 1));
            }
            self.results.apps.sort_by_key(|h| -h.score);
        }
        // what search looks through (Settings > Start); a scope picked by hand still shows its kind
        if self.scope == 0 {
            let on = self.cfg.st.look_in;
            if !on[0] {
                self.results.files.clear();
                self.results.files_note.clear();
            }
            if !on[1] {
                self.results.settings.retain(|h| h.kind == "action");
            }
            if !on[2] {
                self.results.windows.clear();
            }
        }
        if let Some(fixed) = self.results.layout_switched.clone().filter(|_| filter.is_none()) {
            self.undo = Some(self.query.text.clone());
            self.query.set_keep(&fixed);
        }
        self.sel = 0;
    }
}

/// How long ago, short: "now", "5 min", "2 h", "3 d", "2 w".
pub fn ago(t: std::time::SystemTime) -> String {
    let secs = std::time::SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=59 => "now".into(),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h", secs / 3600),
        86_400..=604_799 => format!("{} d", secs / 86_400),
        _ => format!("{} w", secs / 604_800),
    }
}

/// Recent files, newest first, with where they live and how long ago: the files changed lately in the user's own
/// folders (Everything), or else the shell's Recent folder. Slow-ish (up to ~1.5 s): call off the UI thread,
/// with COM initialised.
pub fn recent_files(max: usize) -> Vec<Recent> {
    if let Ok(items) = search::recent_changed(max as u32) {
        if !items.is_empty() {
            return items
                .into_iter()
                .map(|it| {
                    let full = it.full();
                    let folder = std::path::Path::new(&it.path).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                    // FILETIME: 100 ns steps since 1601
                    let t = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(it.modified.saturating_sub(116_444_736_000_000_000).saturating_mul(100));
                    Recent { name: it.name, lnk: full.clone(), target: full, folder, age: ago(t) }
                })
                .collect();
        }
    }
    shell_recent(max)
}

/// The shell's Recent folder (empty when Windows' "recently opened items" is off).
fn shell_recent(max: usize) -> Vec<Recent> {
    let Ok(appdata) = std::env::var("APPDATA") else { return vec![] };
    let dir = std::path::Path::new(&appdata).join(r"Microsoft\Windows\Recent");
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    let mut v: Vec<(std::time::SystemTime, String, String)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| {
            let t = e.metadata().ok()?.modified().ok()?;
            let name = e.path().file_stem()?.to_string_lossy().into_owned();
            Some((t, name, e.path().to_string_lossy().into_owned()))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = vec![];
    for (t, name, lnk) in v {
        if out.len() >= max {
            break;
        }
        let target = rtbcore::apps::lnk_target(&lnk).unwrap_or_default();
        // a target that is gone is not worth showing
        if !target.is_empty() && !std::path::Path::new(&target).exists() {
            continue;
        }
        let folder = std::path::Path::new(&target).parent().and_then(|p| p.file_name()).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
        out.push(Recent { name, lnk, target, folder, age: ago(t) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dock_order_pins_then_open() {
        let apps = vec![
            App { name: "Chrome".into(), id: "Chrome".into(), ..Default::default() },
            App { name: "Files".into(), id: "x".into(), path: r"C:\F\files.exe".into(), ..Default::default() },
        ];
        let w = |h: isize, group: &str, aumid: &str, exe: &str, seq: u64| WinInfo { hwnd: h, group: group.into(), aumid: aumid.into(), exe: exe.into(), seq, monitor: 1, ..Default::default() };
        let wins = vec![w(10, "Chrome", "Chrome", "chrome.exe", 3), w(11, r"c:\n\notepad.exe", "", r"C:\N\notepad.exe", 1), w(12, r"c:\f\files.exe", "", r"C:\F\files.exe", 2), w(13, "Chrome", "Chrome", "chrome.exe", 4)];
        let d = dock(&["x".into(), "Chrome".into()], &apps, &wins, 13, None);
        assert_eq!(d.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Files", "Chrome", "notepad"]);
        assert_eq!(d[1].windows, vec![10, 13]);
        assert!(d[1].active && !d[0].active);
        assert!(d[2].icon.starts_with("exe:"));
        // other monitor: pins stay, no windows
        let d = dock(&["x".into()], &apps, &wins, 0, Some(2));
        assert_eq!(d.len(), 1);
        assert!(d[0].windows.is_empty());
    }
    #[test]
    fn pins_never_vanish_and_portable_programs_pin_by_path() {
        let w = |h: isize, group: &str, exe: &str| WinInfo { hwnd: h, group: group.into(), exe: exe.into(), monitor: 1, ..Default::default() };
        let v2 = r"D:\Portable\v2rayN\v2rayN.exe";
        let wins = vec![w(20, &v2.to_lowercase(), v2)];
        // the app list is empty (not read yet at sign-in): the pin still shows, under its id's last part
        let d = dock(&["Telegram.TelegramDesktop".into()], &[], &wins, 0, None);
        assert_eq!(d[0].name, "TelegramDesktop");
        assert!(d[0].pinned && d[0].icon == "app:Telegram.TelegramDesktop");
        // a running program no app lists can be pinned by its path ...
        assert_eq!(d[1].app_id.as_deref(), Some(r"path:D:\Portable\v2rayN\v2rayN.exe"));
        // ... and pinned, it shows as running and opens by its path
        let d = dock(&[format!("{PATH_PIN}{v2}")], &[], &wins, 20, None);
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].name.as_str(), d[0].windows.as_slice(), d[0].active), ("v2rayN", &[20isize][..], true));
        assert_eq!(d[0].icon, format!("exe:{v2}"));
        // hosts of other apps' windows are never pinned by their path
        assert_eq!(exe_pin(r"C:\Windows\System32\ApplicationFrameHost.exe"), None);
        assert_eq!(exe_pin(r"C:\Windows\explorer.exe"), None);
        assert_eq!(lost_pin_name("Claude_pzs8sxrjxfjjc!Claude"), "Claude");
    }
    #[test]
    fn quick_tile_order() {
        // the default: the six used most first
        let d = quick_order(&[]);
        assert_eq!(&d[..6], ["Wi-Fi", "Bluetooth", "Night light", "Dark mode", "Proxy", "Windscribe"]);
        assert_eq!(d.len(), QUICK_DEFAULT.len());
        // a saved order that lacks a tile: the new one goes to the end
        let saved: Vec<String> = QUICK_DEFAULT.iter().filter(|n| **n != "Cast").rev().map(|n| n.to_string()).collect();
        let o = quick_order(&saved);
        assert_eq!(o.last().map(String::as_str), Some("Cast"));
        assert_eq!(o[0], "Project");
        // a move among the shown tiles; a tile this PC lacks (Windscribe) keeps its place
        let shown = ["Wi-Fi", "Bluetooth", "Night light", "Dark mode", "Proxy", "Airplane mode", "Accessibility", "Project", "Cast"];
        let m = quick_move(&[], &shown, 0, 6);
        assert_eq!(&m[..6], ["Bluetooth", "Night light", "Dark mode", "Proxy", "Airplane mode", "Windscribe"].map(String::from));
        let shown_after: Vec<&str> = m.iter().map(String::as_str).filter(|x| shown.contains(x)).collect();
        assert_eq!(shown_after[6], "Wi-Fi");
        // from page 2 to the front
        let m2 = quick_move(&m, &shown_after, 8, 0);
        assert_eq!(m2[0], "Cast");
        assert_eq!(m2.len(), QUICK_DEFAULT.len());
        // the grid's places
        let g = QGrid { r: R::new(10.0, 20.0, 300.0, 132.0), tw: 94.0, th: 62.0, gap: 8.0, rows: 2, pages: 2, n: 9, dots: vec![] };
        assert_eq!(g.slot_at(15.0, 25.0, 0), 0);
        assert_eq!(g.slot_at(300.0, 140.0, 0), 5);
        assert_eq!(g.slot_at(300.0, 400.0, 1), 8);
    }
    #[test]
    fn drop_places() {
        let g = SGrid { x: 0.0, y: 0.0, cw: 100.0, ch: 90.0, n: 8, cols: 6 };
        let at = |x: f32, y: f32, merge: bool| g.drop_at(x, y, None, merge, DropAt::None);
        // a tile's quarters mean "between", its middle half "a folder"
        assert_eq!(at(10.0, 45.0, true), DropAt::Gap { at: 0, tail: false });
        assert_eq!(at(50.0, 45.0, true), DropAt::Onto(0));
        assert_eq!(at(90.0, 45.0, true), DropAt::Gap { at: 1, tail: true });
        assert_eq!(at(110.0, 45.0, true), DropAt::Gap { at: 1, tail: false });
        assert_eq!(at(274.0, 5.0, true), DropAt::Onto(2));
        // nothing to merge with (a carried folder, inside a folder): the tile's halves
        assert_eq!(at(40.0, 45.0, false), DropAt::Gap { at: 0, tail: false });
        assert_eq!(at(60.0, 45.0, false), DropAt::Gap { at: 1, tail: true });
        // the end of a row and the start of the next one are the same place, marked where the pointer is
        assert_eq!(at(590.0, 45.0, true), DropAt::Gap { at: 6, tail: true });
        assert_eq!(at(10.0, 135.0, true), DropAt::Gap { at: 6, tail: false });
        assert_eq!(g.mark(6, true), (600.0, 0.0));
        assert_eq!(g.mark(6, false), (0.0, 90.0));
        assert_eq!(g.mark(3, false), g.mark(3, true));
        // the empty room after the last tile: the end
        assert_eq!(at(250.0, 135.0, true), DropAt::Gap { at: 8, tail: true });
        assert_eq!(at(590.0, 170.0, true), DropAt::Gap { at: 8, tail: true });
        assert_eq!(g.mark(8, true), (200.0, 90.0));
        // a little room around the grid still counts, far away does not
        assert_eq!(at(-20.0, 45.0, true), DropAt::Gap { at: 0, tail: false });
        assert_eq!(at(620.0, 45.0, true), DropAt::Gap { at: 6, tail: true });
        assert_eq!(at(350.0, -15.0, true), DropAt::Gap { at: 4, tail: true });
        assert_eq!(at(340.0, 195.0, true), DropAt::Gap { at: 8, tail: true });
        assert_eq!(at(-40.0, 45.0, true), DropAt::None);
        assert_eq!(at(300.0, 260.0, true), DropAt::None);
        assert_eq!(at(300.0, -30.0, true), DropAt::None);
        // a pointer that wobbles on a border keeps its answer
        assert_eq!(g.drop_at(20.0, 45.0, None, true, DropAt::Onto(0)), DropAt::Onto(0));
        assert_eq!(g.drop_at(12.0, 45.0, None, true, DropAt::Onto(0)), DropAt::Gap { at: 0, tail: false });
        assert_eq!(g.drop_at(55.0, 45.0, None, false, DropAt::Gap { at: 0, tail: false }), DropAt::Gap { at: 0, tail: false });
        assert_eq!(g.drop_at(45.0, 45.0, None, false, DropAt::Gap { at: 1, tail: true }), DropAt::Gap { at: 1, tail: true });
        // its own place, and the two places next to it: nothing changes
        assert_eq!(g.drop_at(350.0, 45.0, Some(3), true, DropAt::None), DropAt::Gap { at: 3, tail: false });
        assert!(SGrid::stays(3, Some(3)) && SGrid::stays(4, Some(3)) && !SGrid::stays(5, Some(3)) && !SGrid::stays(2, Some(3)));
        assert!(!SGrid::stays(0, None));
        // a full last row: the end is marked after the last tile
        let full = SGrid { n: 12, ..g };
        assert_eq!(full.drop_at(590.0, 135.0, None, true, DropAt::None), DropAt::Gap { at: 12, tail: true });
        assert_eq!(full.mark(12, true), (600.0, 90.0));
        assert_eq!(SGrid::default().drop_at(0.0, 0.0, None, true, DropAt::None), DropAt::None);
    }
    #[test]
    fn tiles_part_for_the_mark() {
        let g = SGrid { x: 0.0, y: 0.0, cw: 100.0, ch: 90.0, n: 12, cols: 6 };
        let gap = Some((3, false));
        assert_eq!((g.part(2, gap), g.part(3, gap)), (-1.0, 1.0));
        assert_eq!((g.part(1, gap), g.part(4, gap)), (-0.5, 0.5));
        assert_eq!((g.part(6, gap), g.part(9, gap)), (0.0, 0.0));
        // a row's end: only that row parts; the next row's start: only that one
        assert_eq!((g.part(5, Some((6, true))), g.part(6, Some((6, true)))), (-1.0, 0.0));
        assert_eq!((g.part(5, Some((6, false))), g.part(6, Some((6, false)))), (0.0, 1.0));
        assert_eq!(g.part(11, Some((12, true))), -1.0);
        assert_eq!(g.part(2, None), 0.0);
    }
    #[test]
    fn config_round_trip() {
        let dir = std::env::temp_dir().join(format!("rtb-bar-cfg-{}", std::process::id()));
        unsafe { std::env::set_var("RTB_DATA_DIR", &dir) };
        let c = Config { theme: ThemeMode::Light, accent: Some(0x123456), pins: vec!["a".into()], quick_order: vec!["Cast".into(), "Wi-Fi".into()], isl_pos: [None, Some((Edge::Left, 0.25)), Some((Edge::Top, 1.0))], ..Default::default() };
        c.save();
        let (l, found) = Config::load();
        assert!(found);
        assert_eq!(l.theme, ThemeMode::Light);
        assert_eq!(l.accent, Some(0x123456));
        assert_eq!(l.pins, vec!["a".to_string()]);
        assert!(l.launcher_center);
        assert_eq!(l.quick_order, ["Cast", "Wi-Fi"]);
        assert_eq!(l.isl_pos, [None, Some((Edge::Left, 0.25)), Some((Edge::Top, 1.0))]);
        assert_eq!(Config::from_json(&json!({})).isl_pos, [None; 3]);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn island_settings_and_old_files() {
        let old = Config::from_json(&json!({"status_fold": true, "left": "desktops"}));
        assert_eq!(old.left, 1);
        // one choice for maximized apps (0.4.17); old files: the islands hid over a maximized app = Full screen, the
        // islands kept shown = Reserve space; the full-width bar shown (it kept its strip) = Reserve space, its
        // auto-hide = Full screen. The old per-island auto-hide is read no more (no effect left)
        assert_eq!(old.max_mode, MAX_FULL);
        assert_eq!(Config::from_json(&json!({})).max_mode, MAX_FULL);
        assert_eq!(Config::from_json(&json!({"hide_on_max": false, "status_vis": "auto"})).max_mode, MAX_RESERVE);
        assert_eq!(Config::from_json(&json!({"bar": "full", "full_vis": "shown"})).max_mode, MAX_RESERVE);
        assert_eq!(Config::from_json(&json!({"bar": "full", "full_vis": "auto", "hide_on_max": false})).max_mode, MAX_FULL);
        assert_eq!(Config::from_json(&json!({"max_mode": "reserve", "hide_on_max": true})).max_mode, MAX_RESERVE);
        // round trip; the old keys are not written again
        let c = Config { max_mode: MAX_RESERVE, left: 2, left_was: 1, ..Default::default() };
        let j = c.to_json();
        for k in ["left_vis", "apps_vis", "status_vis", "full_vis", "hide_on_max", "status_fold"] {
            assert!(j.get(k).is_none(), "{k}");
        }
        let l = Config::from_json(&j);
        assert_eq!(l.max_mode, MAX_RESERVE);
        assert_eq!((l.left, l.left_was), (2, 1), "off, and it comes back with the desktops");
        // what each mode means: Reserve keeps the strip; Full screen sends the islands away (not one the user dragged
        // to another edge), the full-width bar as a whole
        assert!(l.reserves() && !l.gives_way(APPS));
        let mut f = Config::default();
        assert!(!f.reserves() && f.gives_way(LEFT) && f.gives_way(APPS) && f.gives_way(STATUS));
        f.isl_pos[STATUS] = Some((Edge::Right, 0.5));
        assert!(!f.gives_way(STATUS) && f.gives_way(APPS));
        f.full = true;
        assert!(f.gives_way(STATUS), "the full-width bar goes as one");
        // island places: saved, read back; none saved = the usual places; nonsense is ignored
        let c = Config { isl_pos: [None, Some((Edge::Top, 0.5)), Some((Edge::Right, 0.4))], ..Default::default() };
        assert_eq!(Config::from_json(&c.to_json()).isl_pos, [None, Some((Edge::Top, 0.5)), Some((Edge::Right, 0.4))]);
        assert!(Config::default().to_json().get("island_places").is_none());
        assert_eq!(Config::from_json(&json!({"island_places": [[2.0, 0.5], "x", null]})).isl_pos, [None; 3]);
        assert_eq!(Config::from_json(&json!({"island_places": [{"edge": "middle", "at": 0.5}, {"edge": "left", "at": 7}, null]})).isl_pos, [None, Some((Edge::Left, 1.0)), None]);
        // a 0.4.14 file: a centre anywhere on the screen goes to its nearest edge
        let old = Config::from_json(&json!({"island_places": [[0.03, 0.4], [0.5, 0.2], [0.97, 0.9]]}));
        let near = |p: Option<(Edge, f32)>, e: Edge, at: f32| p.is_some_and(|(pe, pa)| pe == e && (pa - at).abs() < 1e-4);
        assert!(near(old.isl_pos[0], Edge::Left, 0.4) && near(old.isl_pos[1], Edge::Top, 0.5) && near(old.isl_pos[2], Edge::Right, 0.9), "{:?}", old.isl_pos);
        // the old "status island at the top" becomes a place at the top edge (not with the full bar), and is saved
        // that way from then on
        let top = Config::from_json(&json!({"status": "top-right"}));
        assert_eq!(top.isl_pos[STATUS], Some((Edge::Top, 1.0)));
        assert!(top.to_json().get("status").is_none());
        assert_eq!(Config::from_json(&top.to_json()).isl_pos[STATUS], Some((Edge::Top, 1.0)));
        assert_eq!(Config::from_json(&json!({"status": "top-right", "bar": "full"})).isl_pos[STATUS], None);
        assert_eq!(Config::from_json(&json!({"status": "top-right", "island_places": [null, null, {"edge": "left", "at": 0.5}]})).isl_pos[STATUS], Some((Edge::Left, 0.5)));
        assert_eq!(Config::from_json(&json!({"status": "bottom-right"})).isl_pos[STATUS], None);
    }

    #[test]
    fn islands_snap_to_the_nearest_edge() {
        let (w, h) = (1920.0, 1080.0);
        assert_eq!(snap_to_edge(30.0, 300.0, w, h), (Edge::Left, 300.0 / h));
        assert_eq!(snap_to_edge(1900.0, 800.0, w, h), (Edge::Right, 800.0 / h));
        assert_eq!(snap_to_edge(700.0, 20.0, w, h), (Edge::Top, 700.0 / w));
        assert_eq!(snap_to_edge(700.0, 1050.0, w, h), (Edge::Bottom, 700.0 / w));
        // the middle of the screen: the nearest edge still (here the bottom: 1080 is less tall than wide)
        assert_eq!(snap_to_edge(900.0, 600.0, w, h).0, Edge::Bottom);
        // the middle of an edge holds a little
        assert_eq!(snap_to_edge(20.0, 545.0, w, h), (Edge::Left, 0.5));
        assert_eq!(snap_to_edge(965.0, 1070.0, w, h), (Edge::Bottom, 0.5));
        // off the screen (dragged past its edge): on the edge, at its end
        assert_eq!(snap_to_edge(2000.0, 2000.0, w, h).1, 1.0);
        assert_eq!(snap_to_edge(-50.0, 300.0, w, h), (Edge::Left, 300.0 / h));
        assert!(Edge::Left.vertical() && Edge::Right.vertical() && !Edge::Top.vertical() && !Edge::Bottom.vertical());
        assert_eq!(Edge::Left.out(), (1.0, 0.0));
    }

    fn apps_many() -> Vec<App> {
        let a = |name: &str, id: &str, path: &str| App { name: name.into(), id: id.into(), path: path.into(), ..Default::default() };
        vec![
            a("ChatGPT", "OpenAI.ChatGPT_2p2nqsd0c76g0!App", ""),
            a("Claude", "Claude_pzs8sxrjxfjjc!Claude", ""),
            a("Google Chrome", "Chrome", r"C:\x\chrome.exe"),
            a("Kargah", "com.sajjad.kargah", r"C:\x\kargah.exe"),
            a("Microsoft Edge", "MSEdge", r"C:\x\msedge.exe"),
            a("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", ""),
            a("Rust File Explorer", "WinTools.RustFileExplorer", r"C:\x\RustFileExplorer.exe"),
            a("Rust Task Manager", r"C:\x\RustTaskManager.exe", r"C:\x\RustTaskManager.exe"),
            a("Telegram", "Telegram.TelegramDesktop", r"C:\x\Telegram.exe"),
            a("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", ""),
            a("Visual Studio Code", "Microsoft.VisualStudioCode", r"C:\x\Code.exe"),
            a("WhatsApp", "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", ""),
        ]
    }

    #[test]
    fn a_new_profile_gets_the_default_groups() {
        let apps = apps_many();
        let mut c = Config::default();
        assert!(c.start_defaults(&apps));
        let names: Vec<&str> = c.groups().iter().map(|g| g.0.as_str()).collect();
        assert_eq!(names, ["Work", "Internet", "System"]);
        assert_eq!(c.groups()[0].1, ["folder:AI", "folder:Programming"]);
        assert_eq!(c.groups()[1].1, ["folder:Browsers", "folder:Chat & Social"]);
        assert_eq!(c.folder_apps("AI"), ["OpenAI.ChatGPT_2p2nqsd0c76g0!App", "Claude_pzs8sxrjxfjjc!Claude"]);
        // as wide as there is room; the lone System Tools app goes to Other; unknown apps are not pinned
        assert_eq!(c.fsize("AI"), AUTO);
        assert_eq!(c.groups()[2].1, ["folder:Files & Utilities", "folder:Other"]);
        assert_eq!(c.folder_apps("Other"), [r"C:\x\RustTaskManager.exe"]);
        assert!(!c.on_start("com.sajjad.kargah"));
        assert_eq!(c.start_hidden, [SEC_ALL]);
        assert_eq!(c.start_sorted, SORT_V);
        // a layout the user made is never replaced
        assert!(!c.start_defaults(&apps));
        let mut e = Config { start_groups: Some(vec![]), ..Default::default() };
        assert!(!e.start_defaults(&apps));
        assert!(e.groups().is_empty());
        // saved and read back: groups, folders, sizes
        c.set_fsize("Browsers", 2);
        let l = Config::from_json(&c.to_json());
        assert_eq!(l.groups(), c.groups());
        assert_eq!(l.start_folders, c.start_folders);
        assert_eq!(l.fsize("Browsers"), 2);
        assert_eq!(l.start_sorted, SORT_V);
    }

    #[test]
    fn an_older_profile_is_sorted_once() {
        let apps = apps_many();
        // 0.4.16: loose pins (ChatGPT, Notepad), the default "Folder" (Rust Task Manager, Claude, Rust File Explorer)
        // and an old topic folder; a folder the user named
        let old = json!({
            "start_pins": ["OpenAI.ChatGPT_2p2nqsd0c76g0!App", "folder:Folder", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "folder:Internet & Chat", "folder:Mine"],
            "start_folders": [
                {"name": "Folder", "apps": [r"C:\x\RustTaskManager.exe", "Claude_pzs8sxrjxfjjc!Claude", "WinTools.RustFileExplorer"]},
                {"name": "Internet & Chat", "apps": ["Chrome", "Telegram.TelegramDesktop"]},
                {"name": "Mine", "apps": ["com.sajjad.kargah", "Microsoft.VisualStudioCode"]}
            ],
            "start_layout": {"order": ["pinned", "frequent"], "hidden": []}
        });
        let mut c = Config::from_json(&old);
        assert_eq!(c.groups().len(), 1);
        assert!(c.migrate_start(&apps));
        // Claude no longer stays in "Folder"; ChatGPT and Notepad are no longer loose
        assert!(!c.start_folders.iter().any(|f| f.0 == "Folder" || f.0 == "Internet & Chat"));
        assert_eq!(c.folder_of("Claude_pzs8sxrjxfjjc!Claude").as_deref(), Some("AI"));
        assert_eq!(c.folder_of("OpenAI.ChatGPT_2p2nqsd0c76g0!App").as_deref(), Some("AI"));
        assert!(c.folder_of("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App").is_some());
        assert!(c.groups().iter().all(|g| g.1.iter().all(|x| x.starts_with(FOLDER))), "no loose apps left: {:?}", c.groups());
        // the user's own folder stays as it is, in the group it was in
        assert_eq!(c.folder_apps("Mine"), ["com.sajjad.kargah", "Microsoft.VisualStudioCode"]);
        assert_eq!(c.groups()[c.place_of("folder:Mine").unwrap().0].0, MY_GROUP);
        assert!(c.groups().iter().any(|g| g.0 == "Work") && c.groups().iter().any(|g| g.0 == "Internet") && c.groups().iter().any(|g| g.0 == "System"));
        // The optional All apps column starts hidden.
        assert!(c.start_hidden.contains(&SEC_ALL.to_string()));
        assert!(!c.migrate_start(&apps));
        let again = Config::from_json(&c.to_json());
        assert_eq!(again.start_sorted, SORT_V);
    }

    #[test]
    fn the_one_time_sort_leaves_no_my_apps_group() {
        let apps = apps_many();
        // 0.4.16: everything in the one old group, the app's own topic folders among it
        let old = json!({
            "start_pins": ["folder:Programming", "folder:AI", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "folder:Internet & Chat"],
            "start_folders": [
                {"name": "Programming", "apps": ["Microsoft.VisualStudioCode", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"]},
                {"name": "AI", "apps": ["OpenAI.ChatGPT_2p2nqsd0c76g0!App", "Claude_pzs8sxrjxfjjc!Claude"]},
                {"name": "Internet & Chat", "apps": ["Chrome", "Telegram.TelegramDesktop"]}
            ]
        });
        let mut c = Config::from_json(&old);
        assert_eq!(c.groups()[0].0, MY_GROUP);
        assert!(c.migrate_start(&apps));
        let names: Vec<&str> = c.groups().iter().map(|g| g.0.as_str()).collect();
        assert!(!names.contains(&MY_GROUP), "only the default groups: {names:?}");
        assert!(names.iter().all(|n| ["Work", "Internet", "Fun", "System"].contains(n)), "{names:?}");
        // every topic folder once, in its own group
        let work = &c.groups()[c.groups().iter().position(|g| g.0 == "Work").unwrap()].1;
        assert_eq!(work, &["folder:AI", "folder:Programming"]);
        let all: Vec<&String> = c.groups().iter().flat_map(|g| g.1.iter()).collect();
        let mut once = all.clone();
        once.sort();
        once.dedup();
        assert_eq!(all.len(), once.len(), "no folder twice: {all:?}");
        assert_eq!(c.start_folders.iter().filter(|f| f.0 == "Programming").count(), 1);
    }

    #[test]
    fn a_profile_sorted_by_the_first_build_is_put_right() {
        let apps = apps_many();
        // what 0.4.17's first build left (Sajjad's bar.json, 2026-12-01): Programming alone in "My apps"
        let left = json!({
            "start_sorted": 2,
            "start_groups": [
                {"name": "My apps", "items": ["folder:Programming", "folder:Mine"]},
                {"name": "Work", "items": ["folder:AI"]},
                {"name": "Mine too", "items": ["folder:Browsers"]}
            ],
            "start_folders": [
                {"name": "Programming", "apps": ["Microsoft.VisualStudioCode", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"], "size": "medium"},
                {"name": "Mine", "apps": ["com.sajjad.kargah"]},
                {"name": "AI", "apps": ["OpenAI.ChatGPT_2p2nqsd0c76g0!App", "Claude_pzs8sxrjxfjjc!Claude"]},
                {"name": "Browsers", "apps": ["Chrome", "MSEdge"]}
            ]
        });
        let mut c = Config::from_json(&left);
        assert!(c.migrate_start(&apps));
        assert_eq!(c.start_sorted, SORT_V);
        // Programming joins Work after AI, keeping its size; the user's own folder keeps "My apps" alive; a topic
        // folder the user put into a group of his own stays there
        assert_eq!(c.groups()[c.place_of("folder:Programming").unwrap().0].0, "Work");
        assert_eq!(c.groups().iter().find(|g| g.0 == "Work").unwrap().1, ["folder:AI", "folder:Programming"]);
        assert_eq!(c.fsize("Programming"), 1, "not the size the app gives two apps: the user's own");
        assert_eq!(c.groups().iter().find(|g| g.0 == MY_GROUP).unwrap().1, ["folder:Mine"]);
        assert_eq!(c.groups().iter().find(|g| g.0 == "Mine too").unwrap().1, ["folder:Browsers"]);
        assert!(!c.migrate_start(&apps));
        // with nothing else in it, "My apps" goes
        let mut d = Config::from_json(&json!({"start_sorted": 2, "start_groups": [{"name": "My apps", "items": ["folder:Programming"]}, {"name": "Work", "items": ["folder:AI"]}],
            "start_folders": [{"name": "Programming", "apps": ["Microsoft.VisualStudioCode"]}, {"name": "AI", "apps": ["Claude_pzs8sxrjxfjjc!Claude"]}]}));
        assert!(d.migrate_start(&apps));
        assert_eq!(d.groups().iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["Work"]);
        assert_eq!(d.groups()[0].1, ["folder:AI", "folder:Programming"]);
    }

    #[test]
    fn sort_keeps_user_folders_and_places() {
        let apps = apps_many();
        let mut c = Config::default();
        c.start_defaults(&apps);
        // the user moved the AI folder to System and made it large, named a folder himself, pinned a loose app
        let sys = c.groups().iter().position(|g| g.0 == "System").unwrap();
        c.move_item("folder:AI", Some(sys), 0);
        c.set_fsize("AI", 2);
        c.merge_into("Microsoft.VisualStudioCode", "folder:AI", &apps);
        let m = c.merge_into("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "folder:Programming", &apps);
        assert_eq!(m.as_deref(), Some("Programming"));
        c.pin_start("com.sajjad.kargah");
        assert!(c.rename_folder("Other", "Odds"));
        let n = c.sort_into_folders(&apps, false, false);
        assert_eq!(n, 1, "only the loose app");
        // AI kept its new place and size; the renamed folder is the user's now (kept); Kargah goes to a new Other
        assert_eq!(c.place_of("folder:AI").unwrap().0, c.groups().iter().position(|g| g.0 == "System").unwrap());
        assert_eq!(c.fsize("AI"), 2);
        assert!(c.folder_apps("AI").contains(&"Microsoft.VisualStudioCode".to_string()));
        assert!(c.start_folders.iter().any(|f| f.0 == "Odds"));
        assert_eq!(c.folder_apps("Other"), ["com.sajjad.kargah"]);
    }

    #[test]
    fn groups_folders_and_moves() {
        let mut c = Config { start_groups: Some(vec![("A".into(), vec!["a".into(), "b".into(), "c".into()]), ("B".into(), vec!["d".into()])]), ..Default::default() };
        let apps: Vec<App> = vec![];
        // b onto c: a new folder in c's place
        let f = c.merge_into("b", "c", &apps).unwrap();
        assert_eq!(f, "Folder");
        assert_eq!(c.groups()[0].1, ["a", "folder:Folder"]);
        assert_eq!(c.folder_apps("Folder"), ["c", "b"]);
        assert!(c.on_start("b"));
        // d into the folder: group B empties and goes
        c.add_to_folder("d", "Folder");
        assert_eq!(c.groups().len(), 1);
        // a to a new group, then the folder after it there
        let g = c.move_item("a", None, 0);
        assert_eq!((g, c.groups()[1].0.as_str()), (1, NEW_GROUP));
        c.move_item("folder:Folder", Some(1), 1);
        assert_eq!(c.groups().len(), 1, "group A emptied");
        assert_eq!(c.groups()[0].1, ["a", "folder:Folder"]);
        // out of the folder: right after it; sizes and renames follow the folder
        c.set_fsize("Folder", 1);
        assert!(c.rename_folder("Folder", "Work"));
        assert_eq!(c.fsize("Work"), 1);
        assert!(!c.rename_folder("Work", "  "));
        c.remove_from_folder("b", "Work");
        assert_eq!(c.groups()[0].1, ["a", "folder:Work", "b"]);
        assert!(c.rename_group(0, "Mine") && !c.rename_group(0, " "));
        c.ungroup("Work");
        assert_eq!(c.groups()[0].1, ["a", "c", "d", "b"]);
        assert!(c.start_folders.is_empty() && c.folder_size.is_empty());
        c.unpin_start("c");
        assert_eq!(c.groups()[0].1, ["a", "d", "b"]);
        c.pin_start("z");
        assert_eq!(c.groups()[0].1.last().map(String::as_str), Some("z"));
        // the most used first inside a folder
        c.merge_into("d", "b", &apps);
        let mut sc = HashMap::new();
        sc.insert("b".to_string(), 3.0);
        assert_eq!(c.folder_shown("Folder", &sc), ["b", "d"]);
    }

    #[test]
    fn sections_and_layout() {
        let mut c = Config::default();
        let home = [SEC_FAVS, SEC_FREQ, SEC_RECENT, SEC_FILES, SEC_PINNED];
        assert_eq!(c.start_shown(), home);
        c.hide_section(SEC_PINNED);
        c.hide_section(SEC_FILES);
        assert_eq!(Config::from_json(&c.to_json()).start_shown(), [SEC_FAVS, SEC_FREQ, SEC_RECENT]);
        c.show_section(SEC_PINNED);
        c.move_section(SEC_FREQ, 2);
        assert_eq!(c.start_shown(), [SEC_FAVS, SEC_RECENT, SEC_FREQ, SEC_PINNED]);
        let l = Config::from_json(&json!({"start_layout": {"order": ["folder:AI", "recent", "pinned"], "hidden": ["folder:AI", "pinned"]}}));
        assert_eq!(l.start_sections(), home);
        assert!(l.start_hidden.is_empty());
        c.reset_layout();
        assert_eq!(c.start_shown(), home);
    }

    #[test]
    fn home_upgrade_is_once_and_does_not_replace_user_pins() {
        let mut c = Config::from_json(&json!({"start_layout":{"hidden":["frequent","recent"]},"pins":["m","c"]}));
        let apps = vec![App { id: "c".into(), name: "Calculator".into(), ..Default::default() },
                        App { id: "m".into(), name: "Mine".into(), ..Default::default() }];
        assert!(!c.init_home(&[]));
        assert!(c.init_home(&apps));
        assert_eq!(c.st.favs, ["m","c"]);
        assert_eq!(c.start_hidden, [SEC_ALL]);
        c.st.favs.clear();
        let mut again = Config::from_json(&c.to_json());
        assert!(!again.init_home(&apps));
        assert!(again.st.favs.is_empty());
        let mut custom = Config::from_json(&json!({"start_look":{"pinned":["m"]}}));
        custom.init_home(&apps);
        assert_eq!(custom.st.favs, ["m"]);
    }

    #[test]
    fn separate_overlay_keeps_the_base_artwork() {
        let mut m = Model::new(Config::default());
        let d = DockItem { icon: "app:msg".into(), windows: vec![1, 2], ..Default::default() };
        m.live_icons.insert(1, 5);
        assert_eq!(m.dock_icon_key(&d), "liveicon:5");
        m.win_badges.insert(1, rtbcore::tray::WinBadge { overlay_icon: 8, ..Default::default() });
        m.win_badges.insert(2, rtbcore::tray::WinBadge { progress_state: 1, ..Default::default() });
        assert_eq!(m.dock_icon_key(&d), "app:msg");
        m.win_badges.remove(&1);
        assert_eq!(m.dock_icon_key(&d), "liveicon:5");
    }

    #[test]
    fn old_folder_sizes_load_without_loss() {
        let ten: Vec<String> = (0..10).map(|i| format!("a{i}")).collect();
        let f = |name: &str, size: &str, n: usize| json!({"name": name, "apps": ten[..n], "size": size});
        let c = Config::from_json(&json!({"start_folders": [f("AI", "medium", 5), f("AI2", "medium", 5), f("Office & Docs", "small", 9), f("Mine", "large", 10), f("Few", "large", 5)]}));
        // a topic folder at the size the app gave it: automatic; everything else as wide as it was
        assert_eq!(["AI", "AI2", "Office & Docs", "Mine", "Few"].map(|n| c.fsize(n)), [AUTO, 1, 0, 3, 2]);
        let l = Config::from_json(&c.to_json());
        assert_eq!(l.folder_size, c.folder_size);
        // an older version still finds a size it knows
        assert!(c.to_json()["start_folders"].as_array().unwrap().iter().all(|x| SIZE_NAMES.contains(&x["size"].as_str().unwrap())));
    }

    #[test]
    fn drop_places_in_a_group() {
        let rest = [R::new(0.0, 0.0, 100.0, 100.0), R::new(100.0, 0.0, 100.0, 100.0), R::new(0.0, 100.0, 200.0, 200.0)];
        let yes = |_: usize| true;
        let no = |_: usize| false;
        assert_eq!(group_drop(&rest, 10.0, 50.0, &yes, DropAt::None), DropAt::Gap { at: 0, tail: false });
        assert_eq!(group_drop(&rest, 90.0, 50.0, &yes, DropAt::None), DropAt::Gap { at: 1, tail: true });
        assert_eq!(group_drop(&rest, 150.0, 50.0, &yes, DropAt::None), DropAt::Onto(1));
        assert_eq!(group_drop(&rest, 150.0, 50.0, &no, DropAt::None), DropAt::Gap { at: 2, tail: true });
        // beside the last row and below everything: the end
        assert_eq!(group_drop(&rest, 300.0, 150.0, &yes, DropAt::None), DropAt::Gap { at: 3, tail: true });
        assert_eq!(group_drop(&rest, 50.0, 400.0, &yes, DropAt::None), DropAt::Gap { at: 3, tail: true });
        assert_eq!(group_drop(&[], 5.0, 5.0, &yes, DropAt::None), DropAt::Gap { at: 0, tail: false });
        // a pointer on the border keeps its answer
        assert_eq!(group_drop(&rest, 55.0, 50.0, &no, DropAt::Gap { at: 0, tail: false }), DropAt::Gap { at: 0, tail: false });
    }

    fn apps_for_topics() -> Vec<App> {
        let a = |name: &str, id: &str, path: &str| App { name: name.into(), id: id.into(), path: path.into(), ..Default::default() };
        vec![
            a("ChatGPT", "OpenAI.ChatGPT_2p2nqsd0c76g0!App", ""),
            a("Claude", "Claude_pzs8sxrjxfjjc!Claude", ""),
            a("Google Chrome", "Chrome", r"C:\x\chrome.exe"),
            a("Kargah", "com.sajjad.kargah", r"C:\x\kargah.exe"),
            a("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", ""),
            a("Telegram", "Telegram.TelegramDesktop", r"C:\x\Telegram.exe"),
            a("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", ""),
            a("Visual Studio Code", "Microsoft.VisualStudioCode", r"C:\x\Code.exe"),
        ]
    }

}
