//! What the bar shows: settings (bar.json), apps and pins, windows grouped into dock items, status snapshot,
//! clock, meter history, live activities, media, the open page.
use rtbcore::apps::App;
use rtbcore::icons::Image;
use rtbcore::winlist::WinInfo;
use rtbcore::*;
use crate::gfx::R;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};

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
    /// the way back to DWM's own acrylic (blur over the whole window rectangle, square corners): only set by
    /// hand in bar.json ("old_glass": true) should the backdrop visual ever fail on a PC
    pub old_glass: bool,
    /// the Quick Settings tiles in the user's order (tile names; empty = the default order), six to a page
    pub quick_order: Vec<String>,
    /// tray icons pinned outside the chevron on the status island (by TrayIcon::stable_key())
    pub tray_pins: Vec<String>,
    /// thin Show Desktop strip at the end of the bar (G16)
    pub show_desktop: bool,
    /// the Liquid Glass look: clearer glass with a thick, light-catching rim on the bar, Start, pages and tools
    /// (Sajjad 2026-12-26)
    pub liquid: bool,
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
    /// edge it stands upright (Sajjad 2026-11-30).
    pub isl_pos: [Option<(Edge, f32)>; 3],
    /// the clock's form, the small signs, an app's call (barmore.rs)
    pub more: crate::barmore::BarMore,
    /// recently used wallpaper slideshow folders (newest first, up to 3)
    pub slideshow_folders: Vec<String>,
    /// recently used wallpaper pictures (newest first, up to 14)
    pub wallpaper_history: Vec<String>,
    /// what the Start page of 0.5 and before kept in the file, as it was: the new Start menu takes its data over once
    /// (rtbcore::startmenu), and an older version still finds it
    pub old_start: Vec<(String, Value)>,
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
    /// How clear the glass is. Liquid Glass is one fixed glass: Transparency and Colour strength belong to the normal
    /// look and do nothing to it (Sajjad 2026-12-26).
    pub fn clear(&self) -> u8 {
        if self.liquid { 100 } else { self.transp }
    }
    pub fn tint(&self) -> u8 {
        if self.liquid { 0 } else { self.strength }
    }
    /// Does the bar keep its strip of the screen free (maximized windows end above it)? "Reserve space".
    pub fn reserves(&self) -> bool {
        !self.auto_hide && self.max_mode == MAX_RESERVE
    }

    /// Do the islands go away while an app is maximized on their monitor ("Auto-hide") or in always-auto-hide? All of
    /// them, also one that was dragged somewhere: the bar never lies over a maximized app (Sajjad 2026-12-26).
    pub fn gives_way(&self) -> bool {
        self.auto_hide || self.max_mode == MAX_FULL
    }

    /// Remember a slideshow folder (newest first, case-insensitive dedupe, max 3). Returns true if the list changed.
    pub fn remember_slideshow_folder(&mut self, folder: &str) -> bool {
        let f = folder.trim();
        if f.is_empty() {
            return false;
        }
        let prev = self.slideshow_folders.clone();
        self.slideshow_folders.retain(|x| !x.eq_ignore_ascii_case(f));
        self.slideshow_folders.insert(0, f.to_string());
        self.slideshow_folders.truncate(3);
        self.slideshow_folders != prev
    }

    /// Up to 3 existing slideshow folders: current Windows folder first (if valid), then saved history.
    pub fn recent_slideshow_folders(&self, current: &str) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for p in std::iter::once(current).chain(self.slideshow_folders.iter().map(String::as_str)) {
            let p = p.trim();
            if p.is_empty() || out.iter().any(|x| x.eq_ignore_ascii_case(p)) {
                continue;
            }
            if std::path::Path::new(p).is_dir() {
                out.push(p.to_string());
                if out.len() >= 3 {
                    break;
                }
            }
        }
        out
    }

    /// Remember a wallpaper picture (newest first, case-insensitive dedupe, max 14). Returns true if changed.
    pub fn remember_wallpaper(&mut self, path: &str) -> bool {
        let p = path.trim();
        if p.is_empty() || !std::path::Path::new(p).is_file() {
            return false;
        }
        let prev = self.wallpaper_history.clone();
        self.wallpaper_history.retain(|x| !x.eq_ignore_ascii_case(p));
        self.wallpaper_history.insert(0, p.to_string());
        self.wallpaper_history.truncate(14);
        self.wallpaper_history != prev
    }

    /// Up to 14 existing recent wallpapers (Windows history + saved history + current picture).
    pub fn recent_wallpapers(&self, bg: &settings::Background) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let cur = (!bg.slideshow && !bg.current.is_empty()).then_some(bg.current.as_str());
        for p in cur.into_iter().chain(bg.history.iter().map(String::as_str)).chain(self.wallpaper_history.iter().map(String::as_str)) {
            let p = p.trim();
            if p.is_empty() || out.iter().any(|x| x.eq_ignore_ascii_case(p)) {
                continue;
            }
            if std::path::Path::new(p).is_file() {
                out.push(p.to_string());
                if out.len() >= 14 {
                    break;
                }
            }
        }
        out
    }
}

impl Default for Config {
    fn default() -> Self {
        Config { theme: ThemeMode::Auto, accent: None, meter: true, meter_cpu: false, meter_ram: false, meter_gpu: false, pins: vec![], pins_set: false, blur: true, transp: 70, strength: 50, left: 0, left_was: 0, max_mode: MAX_FULL, magnify: true, full: false, apps_left: false, workspaces: vec!["Main".into()], old_glass: false, quick_order: vec![], tray_pins: vec![], show_desktop: true, liquid: false, auto_hide: false, full_top: false, never_combine: false, icon_size: 1, isl_pos: [None; 3], more: Default::default(), slideshow_folders: vec![], wallpaper_history: vec![], old_start: vec![] }
    }
}

/// The keys the old Start page wrote.
const OLD_START: [&str; 7] = ["launcher", "start_folders", "start_groups", "start_pins", "start_sorted", "start_look", "start_layout"];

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
        keep_unread(&path);
        (Config::default(), false)
    }

    /// While saving is held (see `keep_unread`): the settings, once their file can be opened again. No waiting.
    pub fn read_held() -> Option<Config> {
        let path = cfg_path();
        if !SAVE_HELD.load(std::sync::atomic::Ordering::SeqCst) || std::fs::read(&path).is_err() {
            return None;
        }
        let v = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(|v| v.is_object());
        if v.is_none() {
            // it opens now but is damaged: kept aside, and saving goes on
            let _ = std::fs::copy(&path, path.with_extension("json.damaged"));
        }
        SAVE_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
        v.map(|v| Config::from_json(&v))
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
            slideshow_folders: v["slideshow_folders"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).take(3).collect()).unwrap_or_default(),
            wallpaper_history: v["wallpaper_history"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).take(14).collect()).unwrap_or_default(),
            old_start: OLD_START.iter().filter(|k| !v[**k].is_null()).map(|k| (k.to_string(), v[*k].clone())).collect(),
            old_glass: v["old_glass"].as_bool().unwrap_or(false),
            quick_order: v["quick_tiles"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            tray_pins: v["tray_pins"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            show_desktop: v["show_desktop"].as_bool().unwrap_or(d.show_desktop),
            liquid: v["liquid_glass"].as_bool().unwrap_or(d.liquid),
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
        c.blur = c.clear() > 0;
        // before the islands were dragged, the status island could be set to the top right ("status": "top-right"):
        // it keeps that place, now as an island dragged to the top edge
        if v["status"].as_str() == Some("top-right") && c.isl_pos[STATUS].is_none() && !c.full {
            c.isl_pos[STATUS] = Some((Edge::Top, 1.0));
        }
        c
    }

    pub fn save(&self) {
        if SAVE_HELD.load(std::sync::atomic::Ordering::SeqCst) {
            rtbcore::taskbar::log("settings not saved: the file there could not be opened yet");
            return;
        }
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
            "pins": self.pins, "blur": self.transp > 0, "workspaces": self.workspaces,
            "transparency_pct": self.transp, "colour_strength_pct": self.strength,
            "left": (["workspaces", "desktops", "none"][self.left.min(2) as usize]),
            "left_last": (["workspaces", "desktops"][self.left_was.min(1) as usize]),
            "max_mode": if self.max_mode == MAX_RESERVE { "reserve" } else { "full" },
            "magnify": self.magnify, "bar": if self.full { "full" } else { "islands" }, "apps": if self.apps_left { "left" } else { "centre" },
        });
        let mut v = v;
        for (k, x) in &self.old_start {
            v[k.as_str()] = x.clone();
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
        if self.liquid {
            v["liquid_glass"] = json!(true);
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
        if !self.slideshow_folders.is_empty() {
            v["slideshow_folders"] = json!(self.slideshow_folders);
        }
        if !self.wallpaper_history.is_empty() {
            v["wallpaper_history"] = json!(self.wallpaper_history);
        }
        if self.isl_pos.iter().any(Option::is_some) {
            v["island_places"] = json!(self.isl_pos.map(|p| p.map(|(e, at)| json!({"edge": e.name(), "at": at})).unwrap_or(Value::Null)));
        }
        v
    }
}

/// The settings file is there but could not be opened: nothing is written over it.
static SAVE_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Neither the settings file nor its copy gave settings. One that cannot be opened (another program holds it) is
/// never written over: saving waits until it opens. A damaged one is copied aside before the defaults replace it.
fn keep_unread(path: &std::path::Path) {
    for (p, aside) in [(path.to_path_buf(), "json.damaged"), (path.with_extension("json.bak"), "bak.damaged")] {
        if !p.exists() {
            continue;
        }
        match std::fs::read(&p) {
            Ok(_) => {
                let _ = std::fs::copy(&p, path.with_extension(aside));
            }
            Err(e) => {
                rtbcore::taskbar::log(&format!("settings cannot be opened ({}): {e}; not saving until it can", p.display()));
                SAVE_HELD.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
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

/// The label of a virtual desktop on the bar: its number, or the name the user gave it.
pub fn desk_label(i: usize, name: &str) -> String {
    if name == format!("Desktop {}", i + 1) { (i + 1).to_string() } else { name.to_string() }
}

impl Model {
    /// Whether the Background page is currently displaying the Slideshow tab.
    pub fn bg_showing_slideshow(&self) -> bool {
        self.bg_view.unwrap_or(self.status.background.slideshow)
    }

    /// The slideshow folders shown on the Background page (stable order while open; falls back to live recent list).
    pub fn bg_display_folders(&self) -> Vec<String> {
        if !self.bg_folders.is_empty() {
            let live: Vec<String> = self.bg_folders.iter().filter(|p| std::path::Path::new(p).is_dir()).take(3).cloned().collect();
            if !live.is_empty() {
                return live;
            }
        }
        self.cfg.recent_slideshow_folders(&self.status.background.folder)
    }

    /// Read Windows' virtual desktops again (cheap: two registry values).
    pub fn refresh_vdesks(&mut self) {
        let (list, cur) = rtbcore::vdesk::list();
        self.vdesks = list.iter().enumerate().map(|(i, d)| desk_label(i, &d.name)).collect();
        self.vdesk_cur = cur.min(self.vdesks.len().saturating_sub(1));
    }
}

/// The three islands, in `Config::autohide` and the bar's fold states.
pub const LEFT: usize = 0;
pub const APPS: usize = 1;
pub const STATUS: usize = 2;

/// The Quick Settings tiles in their default order: the first page (six) holds the ones used most.
/// A white tick on a green disc, 64 px.
fn tick_mark() -> std::sync::Arc<Image> {
    static MARK: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    MARK.get_or_init(|| {
        const N: u32 = 64;
        let seg = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
        };
        let mut px = Vec::with_capacity((N * N * 4) as usize);
        for i in 0..N * N {
            let p = ((i % N) as f32 + 0.5, (i / N) as f32 + 0.5);
            let disc = (32.0 - (p.0 - 32.0).hypot(p.1 - 32.0)).clamp(0.0, 1.0);
            let d = seg(p, (19.0, 33.0), (28.0, 42.0)).min(seg(p, (28.0, 42.0), (46.0, 23.0)));
            let w = (4.4 - d).clamp(0.0, 1.0);
            let c = |v: f32| (v + (255.0 - v) * w).round() as u8;
            px.extend([c(0x5E as f32), c(0xB4 as f32), c(0x2A as f32), (disc * 255.0).round() as u8]);
        }
        std::sync::Arc::new(Image { w: N, h: N, px })
    })
    .clone()
}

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
    /// Quick Settings Wi-Fi page: the security key / a hidden network's name
    WifiPass,
    WifiSsid,
    /// Quick Settings Bluetooth page: pairing PIN
    BtPin,
}

impl EditField {
    /// A key or password: drawn as bullets, never copied out.
    pub fn secret(self) -> bool {
        matches!(self, EditField::WifiPass)
    }
    /// The most UTF-16 units it takes.
    pub fn max(self) -> usize {
        match self {
            EditField::AiPrompt => 300,
            EditField::WifiSsid => 32,
            EditField::WifiPass => 63,
            EditField::BtPin => 16,
        }
    }
}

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
/// The disk is asked on a worker (an unreachable network share answers after many seconds); until then: no.
pub fn is_folder(path: &str) -> bool {
    // (path, is a folder, being asked now, when last asked)
    static SEEN: std::sync::Mutex<Vec<(String, bool, bool, std::time::Instant)>> = std::sync::Mutex::new(vec![]);
    let Ok(mut g) = SEEN.lock() else { return false };
    match g.iter_mut().find(|x| x.0 == path) {
        Some(x) => {
            // a folder stays a folder; "not a folder" is asked again after 30 s (a drive or share not ready yet)
            if x.1 || x.2 || x.3.elapsed().as_secs() < 30 {
                return x.1;
            }
            x.2 = true;
        }
        None => g.push((path.to_string(), false, true, std::time::Instant::now())),
    }
    let p = path.to_string();
    std::thread::spawn(move || {
        let yes = std::path::Path::new(&p).is_dir();
        if let Ok(mut g) = SEEN.lock() {
            if let Some(x) = g.iter_mut().find(|x| x.0 == p) {
                (x.1, x.2, x.3) = (yes, false, std::time::Instant::now());
            }
        }
        if yes {
            crate::live::ask_repaint();
        }
    });
    false
}

/// How far (at 100 %) a carried pin must be from its island before letting go unpins it (Sajjad's pins "got
/// deleted": a click that slid a little was enough).
pub const PULL_AWAY: f32 = 96.0;

/// Was the pointer at (x, y) clearly away from the island `isl` (more than `d` from its nearest point)?
pub fn pulled_away(isl: R, x: f32, y: f32, d: f32) -> bool {
    let dx = (isl.x - x).max(x - (isl.x + isl.w)).max(0.0);
    let dy = (isl.y - y).max(y - (isl.y + isl.h)).max(0.0);
    dx.hypot(dy) > d
}

/// What "Run as administrator" starts for the button with this id: a listed app's program, or the program (or
/// script, or shortcut) pinned by its path. None: nothing that can run so.
pub fn admin_target(id: &str, apps: &[App]) -> Option<String> {
    if let Some(a) = apps.iter().find(|a| a.id == id) {
        return Some(if a.path.is_empty() { a.launch_target() } else { a.path.clone() });
    }
    let p = id.strip_prefix(PATH_PIN)?;
    let l = p.to_lowercase();
    [".exe", ".lnk", ".bat", ".cmd"].iter().any(|e| l.ends_with(e)).then(|| p.to_string())
}

#[cfg(test)]
mod admin_tests {
    #[test]
    fn a_program_pinned_by_its_path_can_run_as_administrator() {
        use super::*;
        let pin = |p: &str| admin_target(&format!("{PATH_PIN}{p}"), &[]);
        assert_eq!(pin(r"D:\v2rayN\v2rayN.exe").as_deref(), Some(r"D:\v2rayN\v2rayN.exe"));
        assert!(pin(r"C:\Tools\Fix.LNK").is_some());
        assert!(pin(r"C:\Work\plan.docx").is_none() && pin(r"C:\Work").is_none());
        assert!(admin_target("Vendor.NotListed", &[]).is_none());
    }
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

/// Programs that more than one listed app runs (shortcuts with their own arguments, web apps): lower case. A
/// window is never given to one of those apps by its exe alone.
pub fn shared_exes(apps: &[App]) -> HashSet<String> {
    let mut first: HashMap<String, &str> = HashMap::with_capacity(apps.len());
    let mut shared = HashSet::new();
    for a in apps.iter().filter(|a| !a.path.is_empty()) {
        let path = a.path.to_lowercase();
        if *first.entry(path.clone()).or_insert(a.id.as_str()) != a.id {
            shared.insert(path);
        }
    }
    shared
}

/// Is window `w` app `a`'s (`key` = its group key)? By its AUMID, group or exe; never a window whose AUMID is
/// another listed app.
pub fn app_owns(a: &App, key: &str, w: &WinInfo, by_id: &HashMap<&str, usize>, shared: &HashSet<String>) -> bool {
    if !w.aumid.is_empty() {
        if w.aumid == a.id {
            return true;
        }
        if by_id.contains_key(w.aumid.as_str()) {
            return false;
        }
    }
    if !a.path.is_empty() && shared.contains(key) {
        return false;
    }
    w.group == key || (!a.path.is_empty() && w.exe.eq_ignore_ascii_case(&a.path))
}

/// The same for a pin by path that runs `target`.
pub fn path_owns(path: &str, target: &str, w: &WinInfo, by_id: &HashMap<&str, usize>, shared: &HashSet<String>) -> bool {
    w.exe.eq_ignore_ascii_case(target)
        && (w.aumid.is_empty() || !by_id.contains_key(w.aumid.as_str()))
        && !(path.to_lowercase().ends_with(".lnk") && shared.contains(&target.to_lowercase()))
}

/// Take a pin's windows from the open ones: those on this bar's screen (true), else those on the other screens
/// (false): the app is open, so a click goes to it instead of starting it again.
pub fn claim<'a>(wins: &[&'a WinInfo], used: &mut [bool], monitor: Option<isize>, owns: impl Fn(&WinInfo) -> bool) -> (Vec<&'a WinInfo>, bool) {
    let mut all = vec![];
    for (i, w) in wins.iter().enumerate() {
        if !used[i] && owns(w) {
            used[i] = true;
            all.push(*w);
        }
    }
    let here: Vec<&WinInfo> = all.iter().copied().filter(|w| monitor.is_none_or(|m| w.monitor == m)).collect();
    if here.is_empty() { (all, false) } else { (here, true) }
}

/// Put windows on a button.
pub fn put_windows(it: &mut DockItem, wins: &[&WinInfo], fg: isize) {
    for w in wins {
        it.windows.push(w.hwnd);
        it.active |= w.hwnd == fg;
        it.attention |= w.attention;
    }
}

/// Which of a button's windows was in front last (the first of them when none was yet).
pub fn newest_used(windows: &[isize], all: &[WinInfo]) -> usize {
    let used = |h: isize| all.iter().find(|w| w.hwnd == h).map_or(0, |w| w.used);
    (0..windows.len()).rev().max_by_key(|&i| used(windows[i])).unwrap_or(0)
}

/// Pinned apps in the user's order, then open apps that are not pinned, in opening order.
/// `monitor`: each bar shows its own screen's windows; a pin with none there counts those of the other screens.
pub fn dock(pins: &[String], apps: &[App], wins: &[WinInfo], fg: isize, monitor: Option<isize>) -> Vec<DockItem> {
    let mut wins: Vec<&WinInfo> = wins.iter().collect();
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
    let shared = shared_exes(apps);
    for p in pins {
        let Some(&idx) = by_id.get(p.as_str()) else {
            // a file, folder or program pinned by its path (dropped on the bar)
            if let Some(path) = p.strip_prefix(PATH_PIN) {
                let target = pin_exe(path);
                let mut it = DockItem { key: path.to_lowercase(), name: path_pin_name(path), icon: format!("exe:{path}"), app_id: Some(p.clone()), pinned: true, folder: is_folder(path), ..Default::default() };
                let (ws, _) = claim(&wins, &mut used, monitor, |w| path_owns(path, &target, w, &by_id, &shared));
                put_windows(&mut it, &ws, fg);
                out.push(it);
            } else if !p.starts_with("folder:") {
                // never dropped from sight (Sajjad 2026-11-29: pins seemed gone after a restart): the app list may
                // not hold it yet at sign-in; it shows with the shell's icon for its id and starts the same way
                let mut it = DockItem { key: p.clone(), name: lost_pin_name(p), icon: format!("app:{p}"), app_id: Some(p.clone()), pinned: true, ..Default::default() };
                let (ws, _) = claim(&wins, &mut used, monitor, |w| w.group == *p || (!w.aumid.is_empty() && w.aumid == *p));
                put_windows(&mut it, &ws, fg);
                out.push(it);
            }
            continue;
        };
        let a = &apps[idx];
        // apps sharing an exe share its group key: each keeps its own button key
        let key = if shared.contains(&app_keys[idx]) { a.id.clone() } else { app_keys[idx].clone() };
        let mut it = DockItem { key, name: a.name.clone(), icon: format!("app:{}", a.id), app_id: Some(a.id.clone()), pinned: true, ..Default::default() };
        let (ws, _) = claim(&wins, &mut used, monitor, |w| app_owns(a, &app_keys[idx], w, &by_id, &shared));
        put_windows(&mut it, &ws, fg);
        out.push(it);
    }
    let mut extra: Vec<DockItem> = vec![];
    for (i, w) in wins.iter().enumerate() {
        if used[i] || monitor.is_some_and(|m| w.monitor != m) {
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
                    .filter(|_| !shared.contains(&w.group))
                    .or_else(|| (!w.aumid.is_empty()).then(|| by_id.get(w.aumid.as_str()).copied()).flatten())
                    .or_else(|| (!w.exe.is_empty()).then(|| w.exe.to_lowercase()).filter(|e| !shared.contains(e)).and_then(|e| by_path.get(&e).copied()));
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
    /// Set a value with no motion (it follows something that moves by itself, like the magnifier).
    pub fn snap(&mut self, key: &str, v: f32) {
        self.vals.insert(key.to_string(), (v, v, std::time::Instant::now(), 0.0));
    }
}

pub struct Model {
    /// the pages' small motions (hover, press, switches)
    pub fx: Fx,
    /// the bar's motions (app tiles sliding to new places)
    pub fxb: Fx,
    /// Quick Settings: the tile page shown, the grid as drawn, a carried tile, the tile that was just dropped (it
    /// settles on top), the wheel turned so far and the last page turn by wheel
    pub qtpage: usize,
    pub qgrid: QGrid,
    pub qdrag: Option<QDrag>,
    pub qland: Option<(String, std::time::Instant)>,
    pub qwheel: (f32, Option<std::time::Instant>, Option<std::time::Instant>),
    /// a pinned app carried along the bar: its id, the pointer's x (bar coordinates), above the bar (unpins)
    pub ddrag: Option<(String, f32, bool)>,
    /// where a file or an app carried in from outside would land on the bar (x of the mark)
    pub dock_drop: Option<f32>,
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
    /// a press (0), drag (1) or double-click (2) at page x in the text box that has the keys (Shift held),
    /// placed by the next paint (it measures the text)
    pub fptr: Option<(f32, bool, u8)>,
    /// the button is down in that box: moves select
    pub fdrag: bool,
    /// the last press in a box (a second one soon after, near it, is a double-click)
    pub flast: Option<(std::time::Instant, f32)>,
    /// the text caret in the focused field is shown (blinks)
    pub caret: bool,
    /// the element under the pointer, and the one pressed (press effect)
    pub hover: Option<crate::ui::Hit>,
    pub pressed: Option<crate::ui::Hit>,
    /// the selection plate while it glides (motion)
    pub plate: Option<crate::gfx::R>,
    /// a choice waiting for its second press (forget a Bluetooth device)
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
    /// Quick Settings Background page tab override (None follows Windows' current picture/slideshow state)
    pub bg_view: Option<bool>,
    /// Frozen order of recent slideshow folders while the Background page is open (prevents jumping on click)
    pub bg_folders: Vec<String>,
    /// how far the page's list is scrolled (pixels)
    pub qscroll: f32,
    /// the dock overflow panel scroll offset (pixels)
    pub ovf_scroll: f32,
    /// window preview grid scroll offset (pixels)
    pub prev_scroll: f32,
    /// keyboard focus on the bar (bar index, focused hit) and in the active panel/menu (G6)
    pub bar_focus: Option<(usize, crate::ui::Hit)>,
    pub bar_focus_snap: bool,
    pub panel_focus: Option<crate::ui::Hit>,
    pub panel_focus_snap: bool,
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
    /// the bar button whose page is open (Start or Search): it shows the mark an open app has
    pub page_on: Option<crate::ui::Hit>,
    /// the bar being drawn: its motions have their own keys (two screens never fight over one mark)
    pub bar_i: usize,
    /// the island window being drawn (bar coordinates): only what lies in it is drawn
    pub draw_only: Option<crate::gfx::R>,
    /// only this piece of the bar is drawn (motion.rs: the compositor moves the pieces)
    pub part: Option<crate::ui::Part>,
    /// while a bar is painted whose glass follows the screen behind it (behind.rs): light words there or dark ones
    pub on_glass: Option<bool>,
    /// the open apps that are not pinned, in the order the user dragged them to (dock keys)
    pub run_order: Vec<String>,
    /// window handle currently hovered by an external file drag over a preview card (G13)
    pub dnd_hover_preview: Option<isize>,
    /// USB drives plugged in, printers with a job, a few words at the tray's place (signs.rs)
    pub usb: Vec<rtbcore::hwstatus::UsbDevice>,
    pub prints: Vec<rtbcore::hwstatus::PrintQueue>,
    /// the programs that use the microphone, and the camera, now (their sign)
    pub mic: Vec<String>,
    pub cam: Vec<String>,
    pub sign_say: Option<String>,
    /// windows that ask for attention, and since when
    pub calls: HashMap<isize, std::time::Instant>,
    /// active ITaskbarList3 progress bars and overlay icons by window handle
    pub win_badges: HashMap<isize, rtbcore::tray::WinBadge>,
    /// the icons programs gave their windows themselves (WM_SETICON): window -> `icons::live_icon`
    pub live_icons: HashMap<isize, isize>,
    /// the tray icon that is carried just now (its stable key)
    pub tray_carry: Option<String>,
    /// external file drag hovering over a running dock app: (bar, dock_idx)
    pub dnd_hover_dock: Option<(usize, usize)>,
    /// hover and press motions (read while drawing with the model borrowed)
    pub fxh: std::cell::RefCell<Fx>,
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
            ws,
            vdesks: vec!["1".into()],
            vdesk_cur: 0,
            cal_month: (1405, 1),
            cal_sel: (1405, 1, 1),
            cal_events: HashMap::new(),
            hover_glide: None,
            fptr: None,
            fdrag: false,
            flast: None,
            caret: true,
            hover: None,
            pressed: None,
            fx: Fx::default(),
            fxb: Fx::default(),
            qtpage: 0,
            qgrid: QGrid::default(),
            qdrag: None,
            qland: None,
            qwheel: (0.0, None, None),
            ddrag: None,
            dock_drop: None,
            lang_pop: None,
            plate: None,
            armed: None,
            page_on: None,
            bar_i: 0,
            draw_only: None,
            part: None,
            on_glass: None,
            thumbs_sync: false,
            win_badges: HashMap::new(),
            live_icons: HashMap::new(),
            tray_carry: None,
            dnd_hover_dock: None,
            dnd_hover_preview: None,
            usb: vec![],
            prints: vec![],
            mic: vec![],
            cam: vec![],
            sign_say: None,
            calls: HashMap::new(),
            run_order: vec![],
            icon_req_tx: None,
            fxh: std::cell::RefCell::new(Fx::default()),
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
            bg_view: None,
            bg_folders: vec![],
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
            ovf_scroll: 0.0,
            prev_scroll: 0.0,
            bar_focus: None,
            bar_focus_snap: true,
            panel_focus: None,
            panel_focus_snap: true,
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
        }
    }

    /// The caret's strength: it fades out and in instead of blinking hard.
    pub fn caret_k(&self) -> f32 {
        self.fxh.borrow_mut().get("caret", if self.caret { 1.0 } else { 0.0 }, 0.28)
    }

    pub fn dark(&self) -> bool {
        if let Some(d) = self.on_glass {
            return d;
        }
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
            if let Some(&id) = self.live_icons.get(&hw) {
                return format!("liveicon:{id}");
            }
        }
        d.icon.clone()
    }

    /// What the programs said about their taskbar buttons, read from the tray host.
    pub fn read_badges(&mut self) {
        self.win_badges = rtbcore::tray::badges();
        // Windscribe sets its overlay icon only when its connection changes and does not answer when asked again: when
        // it connected before this bar was there, its mark (a green tick) is made here from the connection itself
        if self.status.vpns.iter().any(|v| v.id == "windscribe" && v.connected) {
            for w in self.windows.iter().filter(|w| std::path::Path::new(&w.exe).file_name().is_some_and(|n| n.eq_ignore_ascii_case("windscribe.exe"))) {
                self.win_badges.entry(w.hwnd).or_insert_with(|| rtbcore::tray::WinBadge { hwnd: w.hwnd, overlay_rgba: Some(tick_mark()), ..Default::default() });
            }
        }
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
        } else if let Some(id) = key.strip_prefix("liveicon:").and_then(|h| h.parse::<isize>().ok()) {
            icons::live_picture(id)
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

    /// The name of an icon in the caches: an app's picture is another one on light glass.
    pub fn icon_key(&self, key: &str, size: u32) -> String {
        let light = !self.dark() && (key.starts_with("app:") || key.starts_with("hwnd:") || key.starts_with("exe:"));
        format!("{size}{}|{key}", if light { "L" } else { "" })
    }

    /// An icon by cache key ("app:<id>", "exe:<path>", "hwnd:<h>", "liveicon:<id>", "overlay:<hicon>:<rev>").
    /// In the live bar (`icon_req_tx.is_some()`), cache misses are dispatched off the UI thread so painting never stalls.
    pub fn icon(&mut self, key: &str, size: u32) -> Option<&Image> {
        let k = self.icon_key(key, size);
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
        // other monitor: a pin counts its windows there (a click goes to them), open apps stay on their own screen
        let d = dock(&["x".into()], &apps, &wins, 0, Some(2));
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].windows, vec![12]);
    }
    #[test]
    fn shared_exes_and_web_apps_keep_their_own_buttons() {
        let app = |id: &str, path: &str| App { name: id.into(), id: id.into(), path: path.into(), ..Default::default() };
        let apps = [app("Chrome", r"C:\c\chrome.exe"), app("Web", ""), app("A", r"C:\t\cmd.exe"), app("B", r"C:\t\cmd.exe")];
        let w = |h: isize, aumid: &str, exe: &str| WinInfo { hwnd: h, group: if aumid.is_empty() { exe.to_lowercase() } else { aumid.into() }, aumid: aumid.into(), exe: exe.into(), ..Default::default() };
        let wins = [w(1, "Web", r"C:\c\chrome.exe"), w(2, "", r"C:\t\cmd.exe")];
        let d = dock(&["Chrome".into(), "A".into()], &apps, &wins, 0, None);
        assert!(d[0].windows.is_empty() && d[1].windows.is_empty());
        assert_eq!(d.len(), 4);
        assert_ne!(d[1].key, d[3].key);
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
        assert_eq!(l.quick_order, ["Cast", "Wi-Fi"]);
        assert_eq!(l.isl_pos, [None, Some((Edge::Left, 0.25)), Some((Edge::Top, 1.0))]);
        assert_eq!(Config::from_json(&json!({})).isl_pos, [None; 3]);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn what_the_old_start_page_kept_stays_in_the_file() {
        let old = json!({"start_groups": [["Work", ["a", "b"]]], "start_folders": [["Tools", ["c"]]], "start_look": {"names": {"a": "x"}}, "pins": ["p"]});
        let new = Config::from_json(&old).to_json();
        for k in ["start_groups", "start_folders", "start_look", "pins"] {
            assert_eq!(new[k], old[k], "{k}");
        }
        assert!(new.get("start_layout").is_none());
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
        // what each mode means: Reserve keeps the strip; Full screen sends every island away, also one the
        // user dragged somewhere
        assert!(l.reserves() && !l.gives_way());
        let mut f = Config::default();
        assert!(!f.reserves() && f.gives_way());
        f.isl_pos[STATUS] = Some((Edge::Right, 0.5));
        assert!(f.gives_way());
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



}
