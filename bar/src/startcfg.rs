//! What the user may change about the Start page (0.4.20): its size, icons, density, names, columns, look, what search
//! looks through, his own names, icons and colours, the pinned row, hidden apps; and the way back (undo, redo, reset).
//! Everything lives in bar.json under "start_look"; a file without it (older versions) means the defaults.
use crate::model::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// A folder's size: 0 one cell; 1.. a card that many cells wide plus one; AUTO: as wide as its row has room for.
pub const AUTO: u8 = 255;
/// the widest card a user can pull (code; the card is one cell wider)
pub const SIZE_MAX: u8 = 6;
/// what search looks through beside the apps
pub const LOOK: [&str; 4] = ["files", "settings", "windows", "ai"];
/// folder and group colours (0 none)
pub const COLOURS: [u32; 8] = [0x3E8EF7, 0x19A7A0, 0x3FA65A, 0xE0A21B, 0xE8743B, 0xE05260, 0xD65FA8, 0x8B6CF0];
/// the page's size at 100 %, and how far it goes
pub const PAGE_W: f32 = 744.0;
pub const PAGE_H: f32 = 736.0;
pub const PAGE_MIN: (f32, f32) = (560.0, 420.0);
pub const PAGE_MAX: (f32, f32) = (1900.0, 1300.0);

#[derive(Clone, Debug, PartialEq)]
pub struct StartOpts {
    /// the page's size at 100 % (0: the default)
    pub w: u16,
    pub h: u16,
    /// icons: 0 small, 1 normal, 2 large
    pub icon: u8,
    /// density: 0 compact, 1 normal, 2 roomy
    pub dense: u8,
    pub names: bool,
    /// cells in a row (0: as many as fit)
    pub cols: u8,
    /// apps inside folders: 0 most used first, 1 by name, 2 the user's own order
    pub sort: u8,
    /// the Pinned section's apps
    pub favs: Vec<String>,
    /// sections that take the page's whole width, above the columns
    pub wide: Vec<String>,
    /// apps kept out of Start (search still finds them)
    pub hide: Vec<String>,
    /// own names and icons of apps (id: name, id: picture path)
    pub alias: BTreeMap<String, String>,
    pub pics: BTreeMap<String, String>,
    /// colours of folders and groups ("folder:<name>" / "group:<name>": 1..=8)
    pub colour: BTreeMap<String, u8>,
    /// the search field at the bottom of the page
    pub field_low: bool,
    pub look_in: [bool; 4],
    /// Start opens with all apps over the whole page
    pub opens_all: bool,
    /// a look of its own (None: like the bar)
    pub accent: Option<u32>,
    pub transp: Option<u8>,
    pub tint: Option<u8>,
    /// corner radius 0..=32
    pub radius: u8,
    /// Frequent's places: an app keeps its place (see `settle`)
    pub slots: Vec<String>,
    /// new apps already opened from Start (their mark is gone)
    pub seen: Vec<String>,
}

/// The page's sizes to pick from (width, height; 0: the first size): small, normal, large.
pub const PAGE_STEPS: [(u16, u16); 3] = [(720, 640), (0, 0), (1140, 960)];
/// Which of them the page has now (None: pulled to a size of its own).
pub fn page_step(st: &StartOpts) -> Option<u8> {
    PAGE_STEPS.iter().position(|x| *x == (st.w, st.h)).map(|i| i as u8)
}

impl Default for StartOpts {
    fn default() -> Self {
        StartOpts { w: 0, h: 0, icon: 1, dense: 1, names: true, cols: 0, sort: 0, favs: vec![], wide: vec![], hide: vec![], alias: BTreeMap::new(), pics: BTreeMap::new(), colour: BTreeMap::new(), field_low: false, look_in: [true; 4], opens_all: false, accent: None, transp: None, tint: None, radius: 24, slots: vec![], seen: vec![] }
    }
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}
fn map_s(v: &Value) -> BTreeMap<String, String> {
    v.as_object().map(|o| o.iter().filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_string()))).collect()).unwrap_or_default()
}

impl StartOpts {
    pub fn from_json(v: &Value) -> StartOpts {
        let d = StartOpts::default();
        let n = |k: &str, max: u64, def: u64| v[k].as_u64().map(|x| x.min(max)).unwrap_or(def);
        StartOpts {
            w: n("width", 4000, 0) as u16,
            h: n("height", 4000, 0) as u16,
            icon: n("icons", 2, 1) as u8,
            dense: n("density", 2, 1) as u8,
            names: v["names"].as_bool().unwrap_or(d.names),
            cols: match n("columns", 14, 0) {
                0 => 0,
                c => c.max(4) as u8,
            },
            sort: match v["order"].as_str() {
                Some("name") => 1,
                Some("own") => 2,
                _ => 0,
            },
            favs: strs(&v["pinned"]),
            wide: strs(&v["wide"]),
            hide: strs(&v["hidden_apps"]),
            alias: map_s(&v["names_of"]),
            pics: map_s(&v["icons_of"]),
            colour: v["colours"].as_object().map(|o| o.iter().filter_map(|(k, x)| Some((k.clone(), x.as_u64().filter(|c| (1..=8).contains(c))? as u8))).collect()).unwrap_or_default(),
            field_low: v["search"].as_str() == Some("bottom"),
            look_in: LOOK.map(|k| v["search_in"][k].as_bool().unwrap_or(true)),
            opens_all: v["opens"].as_str() == Some("all"),
            accent: v["accent"].as_str().and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok()),
            transp: v["transparency_pct"].as_u64().map(|x| x.min(100) as u8),
            tint: v["tint_pct"].as_u64().map(|x| x.min(100) as u8),
            radius: n("radius", 32, 24) as u8,
            slots: strs(&v["frequent"]),
            seen: strs(&v["seen"]),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "width": self.w, "height": self.h, "icons": self.icon, "density": self.dense, "names": self.names, "columns": self.cols,
            "order": (["use", "name", "own"][self.sort.min(2) as usize]),
            "pinned": self.favs, "wide": self.wide, "hidden_apps": self.hide, "names_of": self.alias, "icons_of": self.pics, "colours": self.colour,
            "search": if self.field_low { "bottom" } else { "top" },
            "search_in": LOOK.iter().zip(self.look_in).map(|(k, on)| (k.to_string(), json!(on))).collect::<serde_json::Map<_, _>>(),
            "opens": if self.opens_all { "all" } else { "home" },
            "accent": self.accent.map(|a| format!("#{a:06X}")), "transparency_pct": self.transp, "tint_pct": self.tint, "radius": self.radius,
            "frequent": self.slots, "seen": self.seen,
        })
    }

    /// Icon size in a cell, and the room density adds under and over it (100 % pixels).
    pub fn icon_px(&self) -> f32 {
        [32.0, 44.0, 48.0][self.icon.min(2) as usize]
    }
    pub fn air(&self) -> f32 {
        [0.0, 4.0, 9.0][self.dense.min(2) as usize]
    }
    /// A cell's least width: the icon size and density ask for it.
    pub fn cell_min(&self) -> f32 {
        let base: f32 = if self.names { [78.0, 104.0, 118.0][self.icon.min(2) as usize] } else { self.icon_px() + 24.0 };
        base + self.air() * 1.4
    }
}

/// Frequent's places: every app that still belongs to the `n` most used keeps its place, a newcomer takes the place of
/// one that dropped out (so the hand can learn where an app is). `top`: the most used, best first.
pub fn settle(slots: &[String], top: &[String], n: usize) -> Vec<String> {
    let want: Vec<&String> = top.iter().take(n).collect();
    let mut out: Vec<Option<String>> = slots.iter().take(n).map(|x| want.contains(&x).then(|| x.clone())).collect();
    out.resize(n, None);
    let mut fresh = want.iter().filter(|x| !slots.iter().take(n).any(|s| s == **x)).map(|x| (*x).clone());
    for s in out.iter_mut() {
        if s.is_none() {
            *s = fresh.next();
        }
    }
    out.into_iter().flatten().collect()
}

/// The makers and words left out when a name is too long for its cell.
const MAKERS: [&str; 5] = ["Microsoft ", "Google ", "Adobe ", "Autodesk ", "JetBrains "];

/// A shorter name for a narrow cell: without its maker, version in brackets, architecture. None: nothing to leave out.
pub fn short_name(name: &str) -> Option<String> {
    let mut n = name.trim().to_string();
    // Common display names only when a full label would be ellipsized.
    match n.as_str() {
        "Visual Studio Code" => return Some("VS Code".into()),
        "Internet Download Manager" => return Some("IDM".into()),
        "Windows PowerShell" => return Some("PowerShell".into()),
        _ => {}
    }
    if let Some(i) = n.find(" (").filter(|i| *i > 2) {
        n.truncate(i);
    }
    for m in MAKERS {
        // "Microsoft Edge" is Edge; a rest too short to know keeps the maker
        if let Some(rest) = n.strip_prefix(m).filter(|r| r.chars().count() >= 4) {
            n = rest.to_string();
            break;
        }
    }
    (n != name).then_some(n)
}

/// Everything of Start a change can touch: one step of undo.
#[derive(Clone, Debug, PartialEq)]
pub struct StartSnap {
    groups: Option<Vec<(String, Vec<String>)>>,
    folders: Vec<(String, Vec<String>)>,
    sizes: HashMap<String, u8>,
    order: Vec<String>,
    hidden: Vec<String>,
    all_right: bool,
    st: StartOpts,
}

impl Config {
    pub fn start_snap(&self) -> StartSnap {
        StartSnap { groups: self.start_groups.clone(), folders: self.start_folders.clone(), sizes: self.folder_size.clone(), order: self.start_order.clone(), hidden: self.start_hidden.clone(), all_right: self.start_all_right, st: self.st.clone() }
    }
    pub fn start_back(&mut self, x: StartSnap) {
        self.start_groups = x.groups;
        self.start_folders = x.folders;
        self.folder_size = x.sizes;
        self.start_order = x.order;
        self.start_hidden = x.hidden;
        self.start_all_right = x.all_right;
        // what Start learned by itself is no change of the user's
        let (slots, seen) = (std::mem::take(&mut self.st.slots), std::mem::take(&mut self.st.seen));
        self.st = x.st;
        self.st.slots = slots;
        self.st.seen = seen;
    }

    /// Pinned: at its end, or off it.
    pub fn is_fav(&self, id: &str) -> bool {
        self.st.favs.iter().any(|x| x == id)
    }
    pub fn set_fav(&mut self, id: &str, on: bool) {
        self.st.favs.retain(|x| x != id);
        if on {
            self.st.favs.push(id.to_string());
            self.show_section(SEC_FAVS);
        }
    }
    pub fn is_away(&self, id: &str) -> bool {
        self.st.hide.iter().any(|x| x == id)
    }

    /// The look and the layout as on the first day. Groups, folders, pins, names, icons and hidden apps stay.
    pub fn reset_look(&mut self) {
        self.reset_layout();
        let old = std::mem::take(&mut self.st);
        self.st = StartOpts { favs: old.favs, hide: old.hide, alias: old.alias, pics: old.pics, colour: old.colour, slots: old.slots, seen: old.seen, ..StartOpts::default() };
        for f in &self.start_folders {
            self.folder_size.insert(f.0.clone(), AUTO);
        }
    }

    /// A folder or group with a colour takes it along when it is renamed.
    pub fn move_colour(&mut self, old: &str, new: &str) {
        if let Some(c) = self.st.colour.remove(old) {
            self.st.colour.insert(new.to_string(), c);
        }
    }
}

/// The steps back and forward.
#[derive(Default)]
pub struct Steps {
    back: Vec<(String, StartSnap)>,
    fwd: Vec<(String, StartSnap)>,
}

impl Steps {
    /// Before a change named `what`: the state it can go back to.
    pub fn mark(&mut self, what: &str, cfg: &Config) {
        let snap = cfg.start_snap();
        // a slider or a pulled edge is one step
        if self.fwd.is_empty() && self.back.last().is_some_and(|(w, s)| w == what && *s == snap) {
            return;
        }
        self.back.push((what.to_string(), snap));
        if self.back.len() > 60 {
            self.back.remove(0);
        }
        self.fwd.clear();
    }
    /// The last mark led to no change.
    pub fn tidy(&mut self, cfg: &Config) {
        if self.back.last().is_some_and(|(_, s)| *s == cfg.start_snap()) {
            self.back.pop();
        }
    }
    pub fn undo(&mut self, cfg: &mut Config) -> Option<String> {
        self.tidy(cfg);
        let (what, snap) = self.back.pop()?;
        self.fwd.push((what.clone(), cfg.start_snap()));
        cfg.start_back(snap);
        Some(what)
    }
    pub fn redo(&mut self, cfg: &mut Config) -> Option<String> {
        let (what, snap) = self.fwd.pop()?;
        self.back.push((what.clone(), cfg.start_snap()));
        cfg.start_back(snap);
        Some(what)
    }
    pub fn len(&self) -> usize {
        self.back.len()
    }
    pub fn can(&self) -> (bool, bool) {
        (!self.back.is_empty(), !self.fwd.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(x: &[&str]) -> Vec<String> {
        x.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn frequent_keeps_its_places() {
        // the first fill is in order of use
        assert_eq!(settle(&[], &v(&["a", "b", "c", "d"]), 3), v(&["a", "b", "c"]));
        // another order among the same apps moves nothing
        assert_eq!(settle(&v(&["a", "b", "c"]), &v(&["c", "a", "b", "d"]), 3), v(&["a", "b", "c"]));
        // a newcomer takes the place of the one that dropped out
        assert_eq!(settle(&v(&["a", "b", "c"]), &v(&["d", "c", "a", "b"]), 3), v(&["a", "d", "c"]));
        // fewer apps than places
        assert_eq!(settle(&v(&["a", "b"]), &v(&["b"]), 3), v(&["b"]));
    }

    #[test]
    fn names_lose_their_maker_first() {
        assert_eq!(short_name("Microsoft Store").as_deref(), Some("Store"));
        assert_eq!(short_name("Node.js (x64)").as_deref(), Some("Node.js"));
        assert_eq!(short_name("Microsoft To Do").as_deref(), Some("To Do"));
        assert_eq!(short_name("Paint"), None);
        assert_eq!(short_name("AMD Software"), None);
    }

    #[test]
    fn look_round_trip_and_old_files() {
        let mut c = Config::default();
        c.st.w = 1000;
        c.st.icon = 2;
        c.st.names = false;
        c.st.sort = 1;
        c.st.favs = v(&["x"]);
        c.st.wide = v(&[SEC_FAVS]);
        c.st.alias.insert("x".into(), "Mine".into());
        c.st.colour.insert("folder:Dev".into(), 3);
        c.st.look_in = [false, true, true, false];
        c.st.accent = Some(0x123456);
        c.st.radius = 10;
        assert_eq!(Config::from_json(&c.to_json()).st, c.st);
        // nothing there, or nonsense: the defaults
        assert_eq!(Config::from_json(&json!({})).st, StartOpts::default());
        let odd = StartOpts::from_json(&json!({"icons": 9, "columns": 2, "colours": {"a": 99}, "radius": 400}));
        assert_eq!((odd.icon, odd.cols, odd.colour.len(), odd.radius), (2, 4, 0, 32));
    }

    #[test]
    fn steps_back_and_forward() {
        let mut c = Config::default();
        let mut s = Steps::default();
        s.mark("Icons", &c);
        c.st.icon = 2;
        c.st.slots = v(&["a"]);
        s.mark("Nothing", &c);
        assert_eq!(s.undo(&mut c).as_deref(), Some("Icons"));
        // what Start learned stays
        assert_eq!((c.st.icon, c.st.slots.len()), (1, 1));
        assert_eq!(s.redo(&mut c).as_deref(), Some("Icons"));
        assert_eq!(c.st.icon, 2);
        s.undo(&mut c);
        s.mark("Names", &c);
        c.st.names = false;
        assert_eq!(s.can(), (true, false));
    }

    #[test]
    fn reset_keeps_what_the_user_made() {
        let mut c = Config::default();
        c.start_folders = vec![("Mine".into(), v(&["a"]))];
        c.folder_size.insert("Mine".into(), 3);
        c.st.alias.insert("a".into(), "Alfa".into());
        c.st.favs = v(&["a"]);
        c.st.icon = 0;
        c.reset_look();
        assert_eq!((c.st.icon, c.st.favs.len(), c.st.alias.len(), c.fsize("Mine")), (1, 1, 1, AUTO));
        assert_eq!(c.start_folders.len(), 1);
    }
}
