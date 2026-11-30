//! What the bar shows: settings (bar.json), apps and pins, windows grouped into dock items, status snapshot,
//! clock, meter history, live activities, media, launcher state.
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
    /// each island (LEFT, APPS, STATUS) shown all the time (false) or hidden at its screen edge until the
    /// pointer comes there (true) (Sajjad 2026-11-28: «هر سه جزیره ... hide و unhide ... جدا جدا»)
    pub autohide: [bool; 3],
    /// the full-width bar is one bar: it auto-hides as a whole or not at all (Sajjad 2026-11-30); the islands' own
    /// values above stay for when the islands come back
    pub full_autohide: bool,
    /// a maximized app on a monitor hides all its islands (they come back at the screen edge, like auto-hide)
    pub hide_on_max: bool,
    /// app icons grow under the pointer (like the macOS Dock)
    pub magnify: bool,
    /// one bar across the whole screen, like Windows' (the islands meet, square ends); else floating islands
    pub full: bool,
    /// the apps (with Start and Search) at the left, like Windows' "Left" alignment; else centred
    pub apps_left: bool,
    /// workspace names, in order
    pub workspaces: Vec<String>,
    /// apps pinned to the Start page (None until first set: then a default set is picked)
    pub start_pins: Option<Vec<String>>,
    /// folders on the Start page: (name, app ids); a folder sits in `start_pins` as "folder:<name>"
    pub start_folders: Vec<(String, Vec<String>)>,
    /// the Start page's layout (Sajjad 2026-11-30: «بتونه layout رو تغییر بده»): the right column's sections in the
    /// user's order (SEC_FREQ, SEC_RECENT, SEC_PINNED, "folder:<name>"; empty = the default order), the sections he
    /// hid (these keys, and SEC_ALL for the All apps column), the All apps column at the right, and the groups he put
    /// in an order of his own by dragging (every other group shows its most used apps first)
    pub start_order: Vec<String>,
    pub start_hidden: Vec<String>,
    pub start_all_right: bool,
    pub start_manual: Vec<String>,
    /// the way back to DWM's own acrylic (blur over the whole window rectangle, square corners): only set by
    /// hand in bar.json ("old_glass": true) should the backdrop visual ever fail on a PC
    pub old_glass: bool,
    /// the Quick Settings tiles in the user's order (tile names; empty = the default order), six to a page
    pub quick_order: Vec<String>,
    /// each island (LEFT, APPS, STATUS) where the user dragged it: the screen edge it touches and its centre along
    /// that edge, as a part of the edge's length (None: its usual place in the bottom row). At the left or right
    /// edge it stands upright (Sajjad 2026-11-30). A moved island stays out, also over a maximized app
    pub isl_pos: [Option<(Edge, f32)>; 3],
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

impl Config {
    /// Does island `k` auto-hide? The full-width bar is one bar: all of it or none of it (its own setting).
    pub fn hides(&self, k: usize) -> bool {
        if self.full { self.full_autohide } else { self.autohide[k] }
    }

    /// Does the full-width bar keep its strip of the screen free (maximized windows end at its top)? Not while it
    /// auto-hides (like Windows' own), never for the floating islands.
    pub fn reserves(&self) -> bool {
        self.full && !self.full_autohide
    }
}

impl Default for Config {
    fn default() -> Self {
        Config { theme: ThemeMode::Auto, accent: None, meter: true, meter_cpu: false, meter_ram: false, meter_gpu: false, launcher_center: true, pins: vec![], pins_set: false, blur: true, transp: 70, strength: 50, left: 0, left_was: 0, autohide: [false; 3], full_autohide: false, hide_on_max: true, magnify: true, full: false, apps_left: false, workspaces: vec!["Main".into()], start_pins: None, start_folders: vec![], start_order: vec![], start_hidden: vec![], start_all_right: false, start_manual: vec![], old_glass: false, quick_order: vec![], isl_pos: [None; 3] }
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
        // before 0.4.6 only the status island could hide ("status_fold")
        let vis = |key: &str, old: bool| match v[key].as_str() {
            Some("auto") => true,
            Some(_) => false,
            None => old,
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
            autohide: [vis("left_vis", false), vis("apps_vis", false), vis("status_vis", v["status_fold"].as_bool().unwrap_or(false))],
            full_autohide: v["full_vis"].as_str() == Some("auto"),
            hide_on_max: v["hide_on_max"].as_bool().unwrap_or(d.hide_on_max),
            magnify: v["magnify"].as_bool().unwrap_or(d.magnify),
            full: v["bar"].as_str() == Some("full"),
            apps_left: v["apps"].as_str() == Some("left"),
            workspaces: v["workspaces"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_else(|| vec!["Main".into()]),
            start_pins: v["start_pins"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()),
            start_folders: v["start_folders"]
                .as_array()
                .map(|a| a.iter().filter_map(|f| Some((f["name"].as_str()?.to_string(), f["apps"].as_array()?.iter().filter_map(|x| x.as_str().map(String::from)).collect()))).collect())
                .unwrap_or_default(),
            // 0.4.16: the two-column Start page; a file from before has none of this (the default layout, the user's
            // pins and folders as they are)
            start_order: strs(&v["start_layout"]["order"]),
            start_hidden: strs(&v["start_layout"]["hidden"]),
            start_all_right: v["start_layout"]["all"].as_str() == Some("right"),
            start_manual: strs(&v["start_layout"]["manual"]),
            old_glass: v["old_glass"].as_bool().unwrap_or(false),
            quick_order: v["quick_tiles"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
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
        // a failed save used to be dropped silently (the file held open by another program): tried again, logged
        let mut last = Ok(());
        for _ in 0..5 {
            last = util::write_atomic(&path, data.as_bytes());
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

    /// The settings as bar.json holds them.
    pub fn to_json(&self) -> Value {
        let vis = |auto: bool| if auto { "auto" } else { "shown" };
        let v = json!({
            "theme": match self.theme { ThemeMode::Auto => "auto", ThemeMode::Dark => "dark", ThemeMode::Light => "light" },
            "accent": self.accent.map(|a| format!("#{a:06X}")).unwrap_or_else(|| "windows".into()),
            "meter": self.meter, "meter_cpu": self.meter_cpu, "meter_ram": self.meter_ram, "meter_gpu": self.meter_gpu,
            "launcher": if self.launcher_center { "center" } else { "bottom" },
            "pins": self.pins, "blur": self.transp > 0, "workspaces": self.workspaces,
            "transparency_pct": self.transp, "colour_strength_pct": self.strength,
            "left": (["workspaces", "desktops", "none"][self.left.min(2) as usize]),
            "left_last": (["workspaces", "desktops"][self.left_was.min(1) as usize]),
            "left_vis": vis(self.autohide[LEFT]), "apps_vis": vis(self.autohide[APPS]), "status_vis": vis(self.autohide[STATUS]), "full_vis": vis(self.full_autohide),
            "hide_on_max": self.hide_on_max, "magnify": self.magnify, "bar": if self.full { "full" } else { "islands" }, "apps": if self.apps_left { "left" } else { "centre" },
            "start_pins": self.start_pins,
            "start_folders": self.start_folders.iter().map(|(n, a)| json!({"name": n, "apps": a})).collect::<Vec<_>>(),
            "start_layout": {"order": self.start_order, "hidden": self.start_hidden, "all": if self.start_all_right { "right" } else { "left" }, "manual": self.start_manual},
        });
        let mut v = v;
        if self.old_glass {
            v["old_glass"] = json!(true);
        }
        if !self.quick_order.is_empty() {
            v["quick_tiles"] = json!(self.quick_order);
        }
        if self.isl_pos.iter().any(Option::is_some) {
            v["island_places"] = json!(self.isl_pos.map(|p| p.map(|(e, at)| json!({"edge": e.name(), "at": at})).unwrap_or(Value::Null)));
        }
        v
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

/// Start page folders (Sajjad, 2026-11-28: apps grouped in folders). A folder is an entry "folder:<name>" in the
/// pinned list; its apps live in `start_folders` and nowhere else on the page.
impl Config {
    fn pins_mut(&mut self) -> &mut Vec<String> {
        self.start_pins.get_or_insert_with(Vec::new)
    }

    pub fn folder_apps(&self, name: &str) -> Vec<String> {
        self.start_folders.iter().find(|f| f.0 == name).map(|f| f.1.clone()).unwrap_or_default()
    }

    /// Is the app on the Start page (pinned or in a folder)?
    pub fn on_start(&self, id: &str) -> bool {
        self.start_pins.as_ref().is_some_and(|v| v.iter().any(|x| x == id)) || self.start_folders.iter().any(|f| f.1.iter().any(|x| x == id))
    }

    fn free_name(&self) -> String {
        (1..).map(|i| if i == 1 { "Folder".to_string() } else { format!("Folder {i}") }).find(|n| !self.start_folders.iter().any(|f| &f.0 == n)).unwrap_or_default()
    }

    /// A new folder holding `id`, in the app's place (or at the end). Returns its name.
    pub fn new_folder(&mut self, id: &str) -> String {
        let name = self.free_name();
        self.take_out(id);
        let entry = format!("{FOLDER}{name}");
        let pins = self.pins_mut();
        match pins.iter().position(|x| x == id) {
            Some(i) => pins[i] = entry,
            None => pins.push(entry),
        }
        self.start_folders.push((name.clone(), vec![id.to_string()]));
        // a name used before starts fresh: shown, most used first
        let key = format!("{FOLDER}{name}");
        self.start_hidden.retain(|k| *k != key);
        self.start_manual.retain(|k| *k != key);
        name
    }

    /// Take an app out of every folder (empty folders go away).
    fn take_out(&mut self, id: &str) {
        for f in &mut self.start_folders {
            f.1.retain(|x| x != id);
        }
        let empty: Vec<String> = self.start_folders.iter().filter(|f| f.1.is_empty()).map(|f| format!("{FOLDER}{}", f.0)).collect();
        self.start_folders.retain(|f| !f.1.is_empty());
        self.pins_mut().retain(|x| !empty.contains(x));
    }

    pub fn add_to_folder(&mut self, id: &str, name: &str) {
        if !self.start_folders.iter().any(|f| f.0 == name) {
            return;
        }
        // the app may be the folder's only member already: nothing to do
        if self.folder_apps(name).iter().any(|x| x == id) {
            return;
        }
        self.take_out(id);
        self.pins_mut().retain(|x| x != id);
        if let Some(f) = self.start_folders.iter_mut().find(|f| f.0 == name) {
            f.1.push(id.to_string());
        }
    }

    /// Back to the pinned list, right after its folder.
    pub fn remove_from_folder(&mut self, id: &str, name: &str) {
        let at = self.start_pins.as_ref().and_then(|v| v.iter().position(|x| *x == format!("{FOLDER}{name}")));
        let was_last = self.folder_apps(name).len() <= 1;
        self.take_out(id);
        let pins = self.pins_mut();
        // the folder itself is gone when it held only this app: the app takes its place
        let i = match at {
            Some(i) if was_last => i.min(pins.len()),
            Some(i) => (i + 1).min(pins.len()),
            None => pins.len(),
        };
        pins.insert(i, id.to_string());
    }

    /// A carried pin or app let go between two tiles of the pinned grid: it takes that place, and comes out of its
    /// folder when it was in one (a folder left empty goes away).
    pub fn place_start(&mut self, id: &str, before: Option<&str>, after: Option<&str>) {
        move_between(self.pins_mut(), id, before, after);
        if !id.starts_with(FOLDER) {
            self.take_out(id);
        }
    }

    /// An app let go between two apps of its own folder.
    pub fn place_in_folder(&mut self, id: &str, name: &str, before: Option<&str>, after: Option<&str>) {
        if let Some(f) = self.start_folders.iter_mut().find(|f| f.0 == name) {
            if f.1.iter().any(|x| x == id) {
                move_between(&mut f.1, id, before, after);
            }
        }
    }

    /// The folder goes; its apps take its place in the pinned list.
    pub fn ungroup(&mut self, name: &str) {
        let apps = self.folder_apps(name);
        self.start_folders.retain(|f| f.0 != name);
        let entry = format!("{FOLDER}{name}");
        let pins = self.pins_mut();
        let i = pins.iter().position(|x| *x == entry).unwrap_or(pins.len());
        pins.retain(|x| *x != entry);
        for (k, a) in apps.into_iter().enumerate() {
            let at = (i + k).min(pins.len());
            pins.insert(at, a);
        }
    }

    /// Unpin an app from the Start page, wherever it is.
    pub fn unpin_start(&mut self, id: &str) {
        self.take_out(id);
        self.pins_mut().retain(|x| x != id);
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
        let (o, n) = (format!("{FOLDER}{old}"), format!("{FOLDER}{new}"));
        for x in self.pins_mut().iter_mut() {
            if *x == o {
                *x = n.clone();
            }
        }
        // its place, its hidden state and its own order go with the new name
        for v in [&mut self.start_order, &mut self.start_hidden, &mut self.start_manual] {
            for x in v.iter_mut() {
                if *x == o {
                    *x = n.clone();
                }
            }
        }
        true
    }

    /// "Sort into folders": every loose pinned app the topic list knows goes into its topic's folder (a folder of
    /// that name that exists takes it; a new one is made for two or more). The topic folders come first, in the
    /// list's order; the user's own folders and the other apps follow in their order. Returns how many apps moved.
    /// Undone with the folders' own actions (Ungroup, Move out of the folder).
    pub fn sort_into_folders(&mut self, apps: &[App]) -> usize {
        let pins = self.start_pins.clone().unwrap_or_default();
        let mut by_topic: Vec<(&'static str, Vec<String>)> = vec![];
        for id in pins.iter().filter(|x| !x.starts_with(FOLDER)) {
            let Some(t) = apps.iter().find(|a| &a.id == id).and_then(rtbcore::catalog::topic) else { continue };
            match by_topic.iter_mut().find(|x| x.0 == t) {
                Some(x) => x.1.push(id.clone()),
                None => by_topic.push((t, vec![id.clone()])),
            }
        }
        let mut moved = 0;
        let mut front: Vec<String> = vec![];
        for (t, _) in rtbcore::catalog::FOLDERS {
            let ids = by_topic.iter().find(|x| x.0 == *t).map(|x| x.1.clone()).unwrap_or_default();
            let exists = self.start_folders.iter().any(|f| f.0 == *t);
            if !exists && ids.len() < 2 {
                continue;
            }
            if !exists {
                self.start_folders.push((t.to_string(), vec![]));
            }
            if let Some(f) = self.start_folders.iter_mut().find(|f| f.0 == *t) {
                for id in ids {
                    if !f.1.contains(&id) {
                        f.1.push(id);
                        moved += 1;
                    }
                }
            }
            front.push(format!("{FOLDER}{t}"));
        }
        if moved == 0 {
            // nothing to sort: the user's layout stays exactly as it is (no folder moves)
            self.start_folders.retain(|f| !f.1.is_empty());
            return 0;
        }
        let inside: Vec<String> = self.start_folders.iter().flat_map(|f| f.1.clone()).collect();
        let rest: Vec<String> = pins.into_iter().filter(|x| !front.contains(x) && !inside.contains(x)).collect();
        front.extend(rest);
        self.start_pins = Some(front);
        moved
    }
}

/// First run of the Start page (Sajjad 2026-11-30): every installed app the topic list knows, in its topic's folder
/// (Programming, AI, Internet & Chat, Work & Docs, Media & Fun, Tools); a topic with only one app leaves it loose
/// after the folders. Apps the list does not
/// know are not pinned (All apps has them).
pub fn default_start_layout(apps: &[App]) -> (Vec<String>, Vec<(String, Vec<String>)>) {
    let (mut pins, mut loose, mut folders) = (vec![], vec![], vec![]);
    for (f, ids) in rtbcore::catalog::group(apps) {
        if ids.len() >= 2 {
            pins.push(format!("{FOLDER}{f}"));
            folders.push((f.to_string(), ids));
        } else {
            loose.extend(ids);
        }
    }
    pins.extend(loose);
    if pins.is_empty() {
        return (default_start_pins(apps), vec![]);
    }
    (pins, folders)
}

impl Config {
    /// The Start page's first layout, only when the user never set one (`start_pins` is None): a layout the user
    /// made, even an empty one, is never replaced. True when it was set now.
    pub fn start_defaults(&mut self, apps: &[App]) -> bool {
        if self.start_pins.is_some() || apps.is_empty() {
            return false;
        }
        let (pins, folders) = default_start_layout(apps);
        // a folder name the file already has (an old file with folders but no pins) keeps its apps
        for (n, ids) in folders {
            match self.start_folders.iter_mut().find(|f| f.0 == n) {
                Some(f) => f.1.extend(ids.into_iter().filter(|i| !f.1.contains(i)).collect::<Vec<_>>()),
                None => self.start_folders.push((n, ids)),
            }
        }
        self.start_pins = Some(pins);
        true
    }
}

/// The Start page's sections (0.4.16, Sajjad 2026-11-30): the All apps column, and in the right column Frequent,
/// Recently added, the loose pinned apps ("Pinned") and one group per folder.
pub const SEC_ALL: &str = "all";
pub const SEC_FREQ: &str = "frequent";
pub const SEC_RECENT: &str = "recent";
pub const SEC_PINNED: &str = "pinned";

/// A section's heading.
pub fn sec_title(key: &str) -> String {
    match key {
        SEC_ALL => "All apps".into(),
        SEC_FREQ => "Frequent".into(),
        SEC_RECENT => "Recently added".into(),
        SEC_PINNED => "Pinned".into(),
        k => k.strip_prefix(FOLDER).unwrap_or(k).to_string(),
    }
}

/// A group holds pinned apps (Pinned or a folder); Frequent and Recently added are made from use.
pub fn is_group(key: &str) -> bool {
    key == SEC_PINNED || key.starts_with(FOLDER)
}

impl Config {
    /// Every section of the right column in the user's order: the saved order, and any section it does not know
    /// yet (a new folder) right after the one before it in the default order. Folders that are gone drop out.
    /// The default: Frequent, Recently added, Pinned, then the folders as the pinned list has them.
    pub fn start_sections(&self) -> Vec<String> {
        let pins = self.start_pins.clone().unwrap_or_default();
        let mut all: Vec<String> = vec![SEC_FREQ.into(), SEC_RECENT.into(), SEC_PINNED.into()];
        for p in pins.iter().filter(|p| p.strip_prefix(FOLDER).is_some_and(|n| self.start_folders.iter().any(|f| f.0 == n))) {
            if !all.contains(p) {
                all.push(p.clone());
            }
        }
        for f in &self.start_folders {
            let k = format!("{FOLDER}{}", f.0);
            if !all.contains(&k) {
                all.push(k);
            }
        }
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

    /// The apps of a group as stored: the loose pins (Pinned) or a folder's apps.
    pub fn group_ids(&self, key: &str) -> Vec<String> {
        match key.strip_prefix(FOLDER) {
            Some(n) => self.folder_apps(n),
            None if key == SEC_PINNED => self.start_pins.clone().unwrap_or_default().into_iter().filter(|p| !p.starts_with(FOLDER)).collect(),
            None => vec![],
        }
    }

    /// The apps of a group as shown: the user's own order once he arranged it by hand, else the most used first
    /// (apps used alike keep their stored order).
    pub fn group_shown(&self, key: &str, score: &HashMap<String, f64>) -> Vec<String> {
        let mut v = self.group_ids(key);
        // the Pinned row holds what the user put there, in his order (Sajjad 2026-11-30)
        if key != SEC_PINNED && !self.start_manual.iter().any(|k| k == key) {
            let sc = |id: &String| score.get(id).copied().unwrap_or(0.0);
            v.sort_by(|a, b| sc(b).total_cmp(&sc(a)));
        }
        v
    }

    /// App `id` goes into group `key` with the group's apps in exactly the order `order` (which holds `id`): out of
    /// every other folder and the loose pins first (a folder left empty goes away). The group keeps this order from
    /// now on (the user placed it by hand).
    pub fn set_group(&mut self, key: &str, id: &str, order: &[String]) {
        let target = key.strip_prefix(FOLDER).map(String::from);
        if target.as_ref().is_some_and(|n| !self.start_folders.iter().any(|f| &f.0 == n)) {
            return;
        }
        for f in &mut self.start_folders {
            if Some(&f.0) != target.as_ref() {
                f.1.retain(|x| x != id);
            }
        }
        let empty: Vec<String> = self.start_folders.iter().filter(|f| f.1.is_empty() && Some(&f.0) != target.as_ref()).map(|f| format!("{FOLDER}{}", f.0)).collect();
        self.start_folders.retain(|f| !f.1.is_empty() || Some(&f.0) == target.as_ref());
        self.pins_mut().retain(|x| !empty.contains(x));
        let mut v: Vec<String> = order.iter().filter(|x| !x.starts_with(FOLDER)).cloned().collect();
        if !v.iter().any(|x| x == id) {
            v.push(id.to_string());
        }
        match &target {
            Some(n) => {
                self.pins_mut().retain(|x| x != id);
                if let Some(f) = self.start_folders.iter_mut().find(|f| &f.0 == n) {
                    f.1 = v;
                }
            }
            None => {
                // the loose pins in the new order first, the folder entries after them as they were
                let pins = self.pins_mut();
                let folders: Vec<String> = pins.iter().filter(|x| x.starts_with(FOLDER)).cloned().collect();
                v.extend(folders);
                *pins = v;
            }
        }
        if !self.start_manual.iter().any(|k| k == key) {
            self.start_manual.push(key.to_string());
        }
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

    pub fn hide_section(&mut self, key: &str) {
        if !self.start_hidden.iter().any(|k| k == key) {
            self.start_hidden.push(key.to_string());
        }
    }

    pub fn show_section(&mut self, key: &str) {
        self.start_hidden.retain(|k| k != key);
    }

    /// Back to the first layout: every section shown in the default order, All apps at the left, every group most
    /// used first. The pins and folders stay as they are.
    pub fn reset_layout(&mut self) {
        self.start_order.clear();
        self.start_hidden.clear();
        self.start_all_right = false;
        self.start_manual.clear();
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

/// First run of the Start page: the everyday apps and Windows tools that are installed (12 at most).
pub fn default_start_pins(apps: &[App]) -> Vec<String> {
    const WANT: &[&str] = &[
        "Google Chrome", "Visual Studio Code", "Telegram Desktop", "Telegram", "Claude", "Rust File Explorer", "Rust Task Manager", "File Explorer", "Settings", "Windows Terminal", "Terminal", "Notepad", "Calculator", "Snipping Tool", "Paint", "Microsoft Edge",
    ];
    let mut out: Vec<String> = vec![];
    for w in WANT {
        if let Some(a) = apps.iter().find(|a| a.name.eq_ignore_ascii_case(w)) {
            if !out.contains(&a.id) {
                out.push(a.id.clone());
            }
        }
        if out.len() >= 12 {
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
    MoveFirst(String),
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
    NewFolder(String),
    /// (app id, folder name)
    AddToFolder(String, String),
    RemoveFromFolder(String, String),
    Ungroup(String),
    /// a folder's name turns into a text box on its group heading
    RenameFolder(String),
    /// a section away (shown again from edit mode), edit mode on, a group back to "most used first"
    HideSection(String),
    EditLayout,
    UsageOrder(String),
    /// how the wallpaper fits (0 center .. 5 span)
    BgFit(u32),
    /// the loose pinned apps into their topic folders (catalog.rs)
    SortFolders,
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

/// Pinned apps in the user's order, then open apps that are not pinned, in opening order.
/// `monitor`: only windows on that monitor count (each bar shows its own screen's windows).
pub fn dock(pins: &[String], apps: &[App], wins: &[WinInfo], fg: isize, monitor: Option<isize>) -> Vec<DockItem> {
    let wins: Vec<&WinInfo> = wins.iter().filter(|w| monitor.is_none_or(|m| w.monitor == m)).collect();
    let mut used = vec![false; wins.len()];
    let mut out = vec![];
    let matches = |a: &App, w: &WinInfo| {
        let k = a.group_key();
        w.group == k || (!w.aumid.is_empty() && w.aumid == a.id) || (!a.path.is_empty() && w.exe.eq_ignore_ascii_case(&a.path))
    };
    for p in pins {
        let Some(a) = apps.iter().find(|a| &a.id == p) else {
            // a file, folder or program pinned by its path (dropped on the bar)
            if let Some(path) = p.strip_prefix(PATH_PIN) {
                let mut it = DockItem { key: path.to_lowercase(), name: path_pin_name(path), icon: format!("exe:{path}"), app_id: Some(p.clone()), pinned: true, folder: is_folder(path), ..Default::default() };
                for (i, w) in wins.iter().enumerate() {
                    if !used[i] && w.exe.eq_ignore_ascii_case(path) {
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
        let mut it = DockItem { key: a.group_key(), name: a.name.clone(), icon: format!("app:{}", a.id), app_id: Some(a.id.clone()), pinned: true, ..Default::default() };
        for (i, w) in wins.iter().enumerate() {
            if !used[i] && matches(a, w) {
                used[i] = true;
                it.windows.push(w.hwnd);
                it.active |= w.hwnd == fg;
                it.attention |= w.attention;
            }
        }
        out.push(it);
    }
    let mut extra: Vec<DockItem> = vec![];
    let mut sorted: Vec<(usize, &&WinInfo)> = wins.iter().enumerate().collect();
    sorted.sort_by_key(|(_, w)| w.seq);
    for (i, w) in sorted {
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
                let app = apps.iter().find(|a| matches(a, w));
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
    pub sound_device: String,
    pub battery: settings::Battery,
    pub dark: bool,
    pub accent: Option<u32>,
    pub brightness: Option<u32>,
    pub vpns: Vec<settings::Vpn>,
    pub media: Option<media::Track>,
    /// airplane mode, hotspot, energy saver, night light
    pub quick: rtbcore::quick::Quick,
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
        vpns: settings::vpns(),
        light: true,
        ..prev.clone()
    }
}

pub fn read_status() -> Status {
    let (apps_dark, _) = settings::dark_mode();
    let px = settings::proxy();
    let wf = settings::wifi();
    let radios = settings::radios().unwrap_or_default();
    let radio = |k: &str| radios.iter().find(|(n, _)| n == k).map(|(_, on)| *on);
    let vol = audio::volume().unwrap_or_default();
    let online = wf.connected || !settings::adapters_up().iter().all(|(n, d)| n.to_lowercase().contains("loopback") || d.to_lowercase().contains("loopback"));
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
        sound_device: vol.device,
        battery: settings::battery(),
        dark: apps_dark,
        accent: settings::windows_accent(),
        brightness: settings::brightness(),
        vpns: settings::vpns(),
        media: media::current().ok().flatten(),
        background: settings::background(),
        light: false,
    }
}

/// Every motion's time is multiplied by this (Sajjad 2026-11-29: «سرعت همه انیمیشن ها رو بیشتر کنید ... حس سرعت هم
/// بده»): about 40 % shorter than before, still eased out so it lands softly.
pub const ANIM: f32 = 0.6;

/// Eased values by key (hover, press, on/off, a sliding mark): the pages' small motions. `get` returns the value
/// now; while any value still moves, `until` says how long the pages must keep painting.
#[derive(Default)]
pub struct Fx {
    vals: HashMap<String, (f32, f32, std::time::Instant, f32)>,
    pub until: Option<std::time::Instant>,
}

impl Fx {
    pub fn get(&mut self, key: &str, target: f32, dur: f32) -> f32 {
        let dur = dur * ANIM;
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
    /// the app carried
    pub id: String,
    pub name: String,
    /// the group it is carried out of (SEC_PINNED or "folder:<name>"); None from Frequent, Recently added or All
    /// apps (let go on a group, it is pinned there)
    pub src: Option<String>,
    pub x0: f32,
    pub y0: f32,
    pub x: f32,
    pub y: f32,
    /// where the pointer holds the tile, and the tile's size
    pub grab: (f32, f32),
    pub size: (f32, f32),
    pub moved: bool,
    /// the group under the pointer, where it goes in it when let go now, and since when
    pub over: Option<String>,
    pub at: DropAt,
    pub since: std::time::Instant,
    /// over the bar: the pinned place it takes there
    pub bar_at: Option<usize>,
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
    /// the groups shown whole ("Show all"); the others show their first row
    pub sec_open: std::collections::HashSet<String>,
    /// the right column's scroll offset, and where it glides to
    pub sec_scroll: f32,
    pub sec_target: f32,
    /// the folder whose name is being typed (its group heading turns into a text box)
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
    /// how far the page's list is scrolled (pixels)
    pub qscroll: f32,
    /// the Settings window: the open section's page scrolls when it is taller than the window
    pub set_scroll: f32,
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
    /// the search whose file results are still wanted
    pub search_gen: u64,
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
            sec_open: Default::default(),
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
            thumbs_sync: false,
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
            qscroll: 0.0,
            set_scroll: 0.0,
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
            dmenu: DockMenuInfo::default(),
            standalone: false,
            edit: None,
            search_gen: 0,
        }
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

    /// An icon by cache key ("app:<id>", "exe:<path>", "hwnd:<h>"), read once.
    pub fn icon(&mut self, key: &str, size: u32) -> Option<&Image> {
        let k = format!("{size}|{key}");
        if !self.icons.contains_key(&k) {
            let img = if let Some(id) = key.strip_prefix("app:") {
                icons::shell_icon(&format!("shell:AppsFolder\\{id}"), size)
            } else if let Some(p) = key.strip_prefix("exe:") {
                icons::file_icon(p, size)
            } else if let Some(h) = key.strip_prefix("hwnd:").and_then(|h| h.parse::<isize>().ok()) {
                icons::window_icon(windows::Win32::Foundation::HWND(h as *mut _)).and_then(|i| icons::hicon_to_image(i, size))
            } else if let Some(p) = key.strip_prefix("file:") {
                icons::file_icon(p, size)
            } else if let Some(p) = key.strip_prefix("thumb:") {
                // wallpaper thumbnails (16:10): read on a worker in the live bar (a 4K picture takes ~50 ms);
                // screenshots read them here
                if !self.thumbs_sync {
                    return None;
                }
                icons::picture_thumb(p, size, size * 5 / 8)
            } else {
                None
            };
            // a light bar: the white glyphs Windows hands out for a dark taskbar turn dark (Sajjad 2026-11-28:
            // the ChatGPT icon was white on the light Start page)
            let img = if !self.dark() && (key.starts_with("app:") || key.starts_with("hwnd:") || key.starts_with("exe:")) { img.map(|i| i.for_light_bar()) } else { img };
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
    fn start_folders() {
        let mut c = Config { start_pins: Some(vec!["a".into(), "b".into(), "c".into()]), ..Default::default() };
        let f = c.new_folder("b");
        assert_eq!(f, "Folder");
        assert_eq!(c.start_pins.clone().unwrap(), ["a", "folder:Folder", "c"]);
        c.add_to_folder("c", "Folder");
        assert_eq!(c.start_pins.clone().unwrap(), ["a", "folder:Folder"]);
        assert_eq!(c.folder_apps("Folder"), ["b", "c"]);
        assert!(c.on_start("c"));
        assert!(c.rename_folder("Folder", "Work"));
        assert!(!c.rename_folder("Work", "  "));
        c.remove_from_folder("b", "Work");
        assert_eq!(c.start_pins.clone().unwrap(), ["a", "folder:Work", "b"]);
        c.remove_from_folder("c", "Work");
        // the folder held only "c": the app takes its place
        assert_eq!(c.start_pins.clone().unwrap(), ["a", "c", "b"]);
        assert!(c.start_folders.is_empty());
        let g = c.new_folder("a");
        c.add_to_folder("b", &g);
        c.ungroup(&g);
        assert_eq!(c.start_pins.clone().unwrap(), ["a", "b", "c"]);
        c.unpin_start("b");
        assert_eq!(c.start_pins.clone().unwrap(), ["a", "c"]);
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
    fn dropped_between_two() {
        let v = |c: &Config| c.start_pins.clone().unwrap();
        let mut c = Config { start_pins: Some(vec!["a".into(), "b".into(), "c".into(), "d".into()]), ..Default::default() };
        // forward and back: it lands between the two tiles the mark was between
        c.place_start("a", Some("d"), Some("c"));
        assert_eq!(v(&c), ["b", "c", "a", "d"]);
        c.place_start("d", Some("b"), None);
        assert_eq!(v(&c), ["d", "b", "c", "a"]);
        c.place_start("d", None, Some("a"));
        assert_eq!(v(&c), ["b", "c", "a", "d"]);
        // next to itself: nothing changes
        c.place_start("c", Some("c"), Some("b"));
        c.place_start("c", Some("a"), Some("c"));
        assert_eq!(v(&c), ["b", "c", "a", "d"]);
        // out of a folder to a place in the grid; the folder keeps the rest
        let f = c.new_folder("b");
        c.add_to_folder("c", &f);
        assert_eq!(v(&c), ["folder:Folder", "a", "d"]);
        c.place_start("c", Some("d"), Some("a"));
        assert_eq!(v(&c), ["folder:Folder", "a", "c", "d"]);
        assert_eq!(c.folder_apps(&f), ["b"]);
        // the last app comes out: the folder goes, even when the app lands right next to it
        c.place_start("b", Some("folder:Folder"), None);
        assert_eq!(v(&c), ["b", "a", "c", "d"]);
        assert!(c.start_folders.is_empty());
        // a folder moves as one tile and keeps its apps
        let f = c.new_folder("a");
        c.add_to_folder("b", &f);
        c.place_start("folder:Folder", None, Some("d"));
        assert_eq!(v(&c), ["c", "d", "folder:Folder"]);
        assert_eq!(c.folder_apps(&f), ["a", "b"]);
        // a new order inside the folder
        c.place_in_folder("a", &f, None, Some("b"));
        assert_eq!(c.folder_apps(&f), ["b", "a"]);
        c.place_in_folder("a", &f, Some("b"), None);
        assert_eq!(c.folder_apps(&f), ["a", "b"]);
        c.place_in_folder("zz", &f, Some("a"), None);
        assert_eq!(c.folder_apps(&f), ["a", "b"]);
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
        // a file from before 0.4.6: only the status island could fold
        let old = Config::from_json(&json!({"status_fold": true, "left": "desktops"}));
        assert_eq!(old.autohide, [false, false, true]);
        assert_eq!(old.left, 1);
        assert!(old.hide_on_max, "on by default");
        let none = Config::from_json(&json!({}));
        assert_eq!(none.autohide, [false; 3]);
        assert!(none.hide_on_max);
        // the new keys win over the old one
        let new = Config::from_json(&json!({"status_fold": true, "left_vis": "auto", "apps_vis": "auto", "status_vis": "shown", "hide_on_max": false}));
        assert_eq!(new.autohide, [true, true, false]);
        assert!(!new.hide_on_max);
        // round trip through the saved form
        let c = Config { autohide: [true, false, true], hide_on_max: false, left: 2, left_was: 1, ..Default::default() };
        let l = Config::from_json(&c.to_json());
        assert_eq!(l.autohide, [true, false, true]);
        assert!(!l.hide_on_max);
        assert_eq!((l.left, l.left_was), (2, 1), "off, and it comes back with the desktops");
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

    #[test]
    fn default_start_layout_uses_topic_folders() {
        let apps = apps_for_topics();
        let mut c = Config::default();
        assert!(c.start_defaults(&apps));
        // two or more apps make a folder; a topic with one app leaves it loose after the folders; unknown apps
        // are not pinned
        assert_eq!(c.start_pins.clone().unwrap(), ["folder:Programming", "folder:AI", "folder:Internet & Chat", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"]);
        assert_eq!(c.folder_apps("Internet & Chat"), ["Chrome", "Telegram.TelegramDesktop"]);
        assert_eq!(c.folder_apps("AI"), ["OpenAI.ChatGPT_2p2nqsd0c76g0!App", "Claude_pzs8sxrjxfjjc!Claude"]);
        assert_eq!(c.folder_apps("Programming"), ["Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Microsoft.VisualStudioCode"]);
        assert!(!c.on_start("com.sajjad.kargah"));
        // it survives a save and a load
        let back = Config::from_json(&c.to_json());
        assert_eq!(back.start_pins, c.start_pins);
        assert_eq!(back.start_folders, c.start_folders);
    }

    #[test]
    fn default_start_layout_never_replaces_the_users() {
        let apps = apps_for_topics();
        // a layout the user made (even an empty one) stays as it is
        for pins in [vec!["Chrome".to_string(), "Microsoft.VisualStudioCode".to_string()], vec![]] {
            let mut c = Config { start_pins: Some(pins.clone()), ..Default::default() };
            assert!(!c.start_defaults(&apps));
            assert_eq!(c.start_pins.clone().unwrap(), pins);
            assert!(c.start_folders.is_empty());
        }
        // the app list not read yet: nothing is decided (the next list tries again)
        let mut c = Config::default();
        assert!(!c.start_defaults(&[]));
        assert!(c.start_pins.is_none());
        // an older bar.json with its own Start pins keeps them through a load
        let c = Config::from_json(&json!({"start_pins": ["Chrome"], "start_folders": []}));
        assert_eq!(c.start_pins.clone().unwrap(), ["Chrome"]);
    }

    #[test]
    fn sort_into_folders_moves_loose_apps_only() {
        let apps = apps_for_topics();
        let mut c = Config {
            start_pins: Some(["Chrome", "com.sajjad.kargah", "OpenAI.ChatGPT_2p2nqsd0c76g0!App", "folder:Mine", "Claude_pzs8sxrjxfjjc!Claude", "Microsoft.VisualStudioCode", "Telegram.TelegramDesktop"].map(String::from).to_vec()),
            start_folders: vec![("Mine".into(), vec!["Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into()])],
            ..Default::default()
        };
        assert_eq!(c.sort_into_folders(&apps), 4);
        // AI and Internet & Chat got folders (two apps each); VS Code is alone in its topic and stays; the user's
        // folder keeps Terminal and its place among the others
        assert_eq!(c.start_pins.clone().unwrap(), ["folder:AI", "folder:Internet & Chat", "com.sajjad.kargah", "folder:Mine", "Microsoft.VisualStudioCode"]);
        assert_eq!(c.folder_apps("Mine"), ["Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"]);
        // once more: nothing left to sort, nothing changes
        let before = (c.start_pins.clone(), c.start_folders.clone());
        assert_eq!(c.sort_into_folders(&apps), 0);
        assert_eq!((c.start_pins.clone(), c.start_folders.clone()), before);
        // a folder named like a topic takes a single app of that topic
        c.rename_folder("Mine", "Programming");
        assert_eq!(c.sort_into_folders(&apps), 1);
        assert_eq!(c.folder_apps("Programming"), ["Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Microsoft.VisualStudioCode"]);
        assert_eq!(c.start_pins.clone().unwrap(), ["folder:Programming", "folder:AI", "folder:Internet & Chat", "com.sajjad.kargah"]);
        // undone with the folder's own action
        c.ungroup("AI");
        assert_eq!(c.start_pins.clone().unwrap()[1..3], ["OpenAI.ChatGPT_2p2nqsd0c76g0!App", "Claude_pzs8sxrjxfjjc!Claude"]);
    }
    #[test]
    fn start_layout_from_an_old_file() {
        // a bar.json of 0.4.15: pins and folders, no layout. Every pin and folder stays; the sections come in the
        // default order, the folders as the pinned list had them
        let old = json!({"start_pins": ["folder:AI", "a", "folder:Work", "b"], "start_folders": [{"name": "Work", "apps": ["w1", "w2"]}, {"name": "AI", "apps": ["c1"]}]});
        let c = Config::from_json(&old);
        assert_eq!(c.start_sections(), [SEC_FREQ, SEC_RECENT, SEC_PINNED, "folder:AI", "folder:Work"]);
        assert_eq!(c.group_ids(SEC_PINNED), ["a", "b"]);
        assert_eq!(c.group_ids("folder:Work"), ["w1", "w2"]);
        assert!(!c.start_all_right && c.start_hidden.is_empty());
        // saved and read again: the same, now with its layout
        let mut c = c;
        c.move_section("folder:Work", 0);
        c.hide_section(SEC_RECENT);
        c.start_all_right = true;
        let back = Config::from_json(&c.to_json());
        assert_eq!(back.start_shown(), ["folder:Work", SEC_FREQ, SEC_PINNED, "folder:AI"]);
        assert_eq!(back.start_hidden, [SEC_RECENT]);
        assert!(back.start_all_right);
        assert_eq!(back.start_pins, c.start_pins);
        assert_eq!(back.start_folders, c.start_folders);
    }
    #[test]
    fn start_sections_follow_the_folders() {
        let mut c = Config { start_pins: Some(vec!["a".into(), "b".into(), "c".into()]), ..Default::default() };
        c.move_section(SEC_PINNED, 0);
        assert_eq!(c.start_shown(), [SEC_PINNED, SEC_FREQ, SEC_RECENT]);
        // a new group comes right after the section before it in the default order (Pinned)
        let f = c.new_folder("b");
        assert_eq!(c.start_shown(), [SEC_PINNED, "folder:Folder", SEC_FREQ, SEC_RECENT]);
        // renamed: its place and state go with it
        c.hide_section("folder:Folder");
        assert!(c.rename_folder(&f, "Work"));
        assert_eq!(c.start_hidden, ["folder:Work"]);
        c.show_section("folder:Work");
        // gone (ungrouped): out of the list
        c.ungroup("Work");
        assert_eq!(c.start_shown(), [SEC_PINNED, SEC_FREQ, SEC_RECENT]);
        c.hide_section(SEC_ALL);
        c.reset_layout();
        assert_eq!(c.start_shown(), [SEC_FREQ, SEC_RECENT, SEC_PINNED]);
        assert!(c.start_hidden.is_empty());
    }
    #[test]
    fn groups_most_used_first_until_arranged() {
        let mut c = Config { start_pins: Some(vec!["p1".into(), "p2".into(), "folder:G".into()]), start_folders: vec![("G".into(), vec!["x".into(), "y".into(), "z".into()])], ..Default::default() };
        let score: HashMap<String, f64> = [("z".to_string(), 5.0), ("y".to_string(), 1.0), ("p2".to_string(), 9.0)].into_iter().collect();
        assert_eq!(c.group_shown("folder:G", &score), ["z", "y", "x"]);
        // the Pinned row keeps the user's own order
        assert_eq!(c.group_shown(SEC_PINNED, &score), ["p1", "p2"]);
        // dragged by hand: that order stays
        c.set_group("folder:G", "x", &["x".into(), "z".into(), "y".into()]);
        assert_eq!(c.group_shown("folder:G", &score), ["x", "z", "y"]);
        // a pinned app into the group, at the second place: out of the Pinned row
        c.set_group("folder:G", "p1", &["x".into(), "p1".into(), "z".into(), "y".into()]);
        assert_eq!(c.group_ids("folder:G"), ["x", "p1", "z", "y"]);
        assert_eq!(c.group_ids(SEC_PINNED), ["p2"]);
        // and back into the Pinned row, first
        c.set_group(SEC_PINNED, "p1", &["p1".into(), "p2".into()]);
        assert_eq!(c.group_ids(SEC_PINNED), ["p1", "p2"]);
        assert_eq!(c.group_ids("folder:G"), ["x", "z", "y"]);
        assert!(c.start_pins.clone().unwrap().contains(&"folder:G".to_string()));
        // a group's last app moved out: the group goes
        let mut d = Config { start_pins: Some(vec!["folder:One".into()]), start_folders: vec![("One".into(), vec!["q".into()])], ..Default::default() };
        d.set_group(SEC_PINNED, "q", &["q".into()]);
        assert!(d.start_folders.is_empty());
        assert_eq!(d.start_pins.clone().unwrap(), ["q"]);
        // reordered inside a group of one: it stays
        let mut e = Config { start_folders: vec![("One".into(), vec!["q".into()])], start_pins: Some(vec!["folder:One".into()]), ..Default::default() };
        e.set_group("folder:One", "q", &["q".into()]);
        assert_eq!(e.group_ids("folder:One"), ["q"]);
        // "Most used first" again
        c.start_manual.retain(|k| k != "folder:G");
        assert_eq!(c.group_shown("folder:G", &score), ["z", "y", "x"]);
    }
}
