//! `start.json`: what the person made (favourites, groups, moves, names) and what the menu keeps about apps.
//! Written through a temp file and a rename, the last good one stays as `start.json.bak`, and a file that cannot be
//! read is put aside, never written over.
use super::cats::{self, Answer};
use super::{Cat, Fav, Group, favs};
use crate::util::{self, Res};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// An app the menu has seen: never new again, also when an update gives it another id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    /// its name without version numbers (`plain_name`)
    pub name: String,
    /// when it came as a new app, Unix seconds (0: it was there before)
    pub added: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub favs: Vec<Fav>,
    /// moved by hand, the last one first
    pub moved: Vec<(String, Cat)>,
    pub all_cats: bool,
    pub split: f32,
    /// the icons' size (0: the default)
    pub icon: u32,
    pub cats: BTreeMap<String, Answer>,
    /// the table of known names the answers come from
    pub table: u32,
    pub seen: BTreeMap<String, Seen>,
    /// taken out of Recent: item ("a:<id>", "f:<path>") -> when
    pub hidden: BTreeMap<String, u64>,
    /// his names for apps
    pub names: BTreeMap<String, String>,
    /// favourites whose app is not there now -> since when
    pub gone: BTreeMap<String, u64>,
    /// how the old Start page was taken over (null: not yet)
    pub migrated: Value,
    /// what a newer version may have written
    pub rest: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// there is no file yet
    New,
    Good,
    /// the file was broken, the copy of the last good one is used
    Backup,
    /// both were broken and are put aside: nothing is known, and the old page is not taken over again
    Lost,
    /// the file is there and cannot be opened now: try again, write nothing
    Locked,
}

pub fn path() -> PathBuf {
    util::data_dir().join("start.json")
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

impl Store {
    pub fn load() -> (Store, State) {
        let (main, bak) = (path(), path().with_extension("json.bak"));
        let read = |p: &PathBuf| match std::fs::read(p) {
            Ok(b) => Ok(serde_json::from_slice::<Value>(&b).ok().filter(Value::is_object)),
            Err(e) => Err(e.kind() == std::io::ErrorKind::NotFound),
        };
        let first = read(&main);
        if let Ok(Some(v)) = &first {
            return (Store::from_json(v), State::Good);
        }
        if first == Err(false) {
            return (Store::default(), State::Locked);
        }
        let second = read(&bak);
        if second == Err(false) {
            return (Store::default(), State::Locked);
        }
        if let Ok(Some(v)) = &second {
            aside(&main);
            return (Store::from_json(v), State::Backup);
        }
        if first == Err(true) && second == Err(true) {
            return (Store::default(), State::New);
        }
        aside(&main);
        aside(&bak);
        (Store { migrated: json!({"lost": true}), ..Default::default() }, State::Lost)
    }

    pub fn save(&self) -> Res<()> {
        let p = path();
        let new = serde_json::to_vec_pretty(&self.to_json()).map_err(|e| e.to_string())?;
        if let Ok(old) = std::fs::read(&p) {
            if old == new {
                return Ok(());
            }
            // only a file that can be read again is worth keeping
            if serde_json::from_slice::<Value>(&old).is_ok_and(|v| v.is_object()) {
                util::write_atomic(&p.with_extension("json.bak"), &old)?;
            } else {
                aside(&p);
            }
        }
        util::write_atomic(&p, &new)
    }

    pub fn from_json(v: &Value) -> Store {
        let map = |k: &str| v[k].as_object().cloned().unwrap_or_default();
        let favs = v["favs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| match f {
                Value::String(id) => Some(Fav::App(id.clone())),
                g if g["apps"].is_array() => Some(Fav::Group(Group {
                    key: g["key"].as_u64().unwrap_or(0) as u32,
                    name: text(&g["name"]),
                    size: g["size"].as_u64().and_then(|z| u8::try_from(z).ok()).unwrap_or(1),
                    grid: g["grid"].as_u64().filter(|z| (1..=6).contains(&(z / 10)) && (1..=4).contains(&(z % 10))).unwrap_or(0) as u8,
                    ids: g["apps"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
                })),
                _ => None,
            })
            .collect();
        let mut rest = v.as_object().cloned().unwrap_or_default();
        for k in ["v", "favs", "moved", "all_cats", "split", "icon", "cats", "table", "seen", "hidden", "names", "gone", "migrated"] {
            rest.remove(k);
        }
        let times = |k: &str| map(k).into_iter().filter_map(|(k, x)| Some((k, x.as_u64()?))).collect();
        Store {
            favs: favs::clean(favs),
            moved: v["moved"].as_array().into_iter().flatten().filter_map(|x| Some((x[0].as_str()?.to_string(), cats::from_key(x[1].as_str()?)?))).collect(),
            all_cats: v["all_cats"].as_bool().unwrap_or(false),
            split: v["split"].as_f64().filter(|w| (0.0..2000.0).contains(w)).unwrap_or(0.0) as f32,
            icon: v["icon"].as_u64().filter(|v| *v > 0).map(super::icon_step).unwrap_or(0),
            cats: map("cats").into_iter().filter_map(|(k, x)| Some((k, Answer { cat: cats::from_key(x[0].as_str()?)?, step: x[1].as_u64()? as u8 }))).collect(),
            table: v["table"].as_u64().unwrap_or(0) as u32,
            seen: map("seen").into_iter().map(|(k, x)| (k, Seen { name: text(&x[0]), added: x[1].as_u64().unwrap_or(0) })).collect(),
            hidden: times("hidden"),
            names: map("names").into_iter().filter_map(|(k, x)| Some((k, x.as_str()?.to_string()))).collect(),
            gone: times("gone"),
            migrated: v["migrated"].clone(),
            rest,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v = self.rest.clone();
        let favs: Vec<Value> = self
            .favs
            .iter()
            .map(|f| match f {
                Fav::App(id) => json!(id),
                Fav::Group(g) => json!({"key": g.key, "name": g.name, "size": g.size, "grid": g.grid, "apps": g.ids}),
            })
            .collect();
        v.insert("v".into(), json!(1));
        v.insert("favs".into(), json!(favs));
        if self.icon > 0 {
            v.insert("icon".into(), json!(self.icon));
        }
        v.insert("moved".into(), self.moved.iter().map(|(id, c)| json!([id, cats::key(*c)])).collect());
        v.insert("all_cats".into(), json!(self.all_cats));
        v.insert("split".into(), json!(self.split));
        v.insert("cats".into(), Value::Object(self.cats.iter().map(|(k, a)| (k.clone(), json!([cats::key(a.cat), a.step]))).collect()));
        v.insert("table".into(), json!(self.table));
        v.insert("seen".into(), Value::Object(self.seen.iter().map(|(k, s)| (k.clone(), json!([s.name, s.added]))).collect()));
        v.insert("hidden".into(), json!(self.hidden));
        v.insert("names".into(), json!(self.names));
        v.insert("gone".into(), json!(self.gone));
        v.insert("migrated".into(), self.migrated.clone());
        Value::Object(v)
    }
}

/// A broken file under another name, so nothing in it is lost.
fn aside(p: &PathBuf) {
    if p.exists() {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let to = p.with_file_name(format!("{name}.broken-{}", super::installs::now()));
        let _ = std::fs::rename(p, to);
    }
}

/// An app's name without version numbers and brackets: the same before and after an update.
pub fn plain_name(name: &str) -> String {
    let n = name.to_lowercase();
    let base = n.split(" (").next().unwrap_or(&n);
    let words: Vec<&str> = base.split_whitespace().filter(|w| !w.trim_start_matches('v').chars().all(|c| c.is_ascii_digit() || c == '.')).collect();
    if words.is_empty() { n } else { words.join(" ") }
}

// ---------------------------------------------------------------------------------------------------------------
// favourites whose app is not there now

const KEEP_GONE: u64 = 30 * super::installs::DAY;

/// The favourites as the menu shows them: without apps that are not installed now.
pub fn shown(all: &[Fav], there: impl Fn(&str) -> bool) -> Vec<Fav> {
    favs::tidy(
        all.iter()
            .filter_map(|f| match f {
                Fav::App(id) => there(id).then(|| f.clone()),
                Fav::Group(g) => Some(Fav::Group(Group { ids: g.ids.iter().filter(|x| there(x)).cloned().collect(), ..g.clone() })),
            })
            .collect(),
    )
}

/// The list the menu sends holds only what it showed: an app that is away for a moment (an update, a drive that is not
/// plugged in, a short answer of Explorer) goes back to its place.
pub fn merge(new: Vec<Fav>, old: &[Fav], there: impl Fn(&str) -> bool) -> Vec<Fav> {
    let mut out = new;
    let before = shown(old, &there);
    // the item before this one that is still in the list
    let mut prev: Option<Fav> = None;
    let same = |a: &Fav, b: &Fav| match (a, b) {
        (Fav::App(x), Fav::App(y)) => x == y,
        (Fav::Group(x), Fav::Group(y)) => x.key == y.key,
        _ => false,
    };
    let after = |out: &[Fav], prev: &Option<Fav>| prev.as_ref().and_then(|p| out.iter().position(|f| same(f, p))).map(|i| i + 1).unwrap_or(if prev.is_none() { 0 } else { out.len() });
    for f in old {
        match f {
            Fav::App(id) => {
                if !there(id) && !favs::has(&out, id) {
                    let i = after(&out, &prev);
                    out.insert(i, f.clone());
                }
                prev = Some(f.clone());
            }
            Fav::Group(g) => {
                let away: Vec<String> = g.ids.iter().filter(|x| !there(x) && !favs::has(&out, x)).cloned().collect();
                if !away.is_empty() {
                    if let Some(i) = favs::index_of_group(&out, g.key) {
                        if let Fav::Group(h) = &mut out[i] {
                            h.ids.extend(away);
                        }
                    } else if favs::group(&before, g.key).is_none() {
                        // the menu showed its one app alone, or nothing: the group is still his
                        let one = g.ids.iter().find(|x| there(x));
                        match one {
                            None => {
                                let i = after(&out, &prev);
                                out.insert(i, f.clone());
                            }
                            Some(one) => {
                                if let Some(i) = out.iter().position(|x| matches!(x, Fav::App(y) if y == one)) {
                                    out[i] = f.clone();
                                }
                            }
                        }
                    } else if g.ids.iter().any(|x| there(x) && favs::has(&out, x)) {
                        // ungrouped: they stand alone too
                        out.extend(away.into_iter().map(Fav::App));
                    }
                }
                prev = Some(f.clone());
            }
        }
    }
    favs::clean(out)
}

impl Store {
    pub fn fav_ids(&self) -> Vec<String> {
        self.favs.iter().flat_map(|f| match f { Fav::App(id) => vec![id.clone()], Fav::Group(g) => g.ids.clone() }).collect()
    }

    /// After a good look at the apps: a favourite that is away for 30 days goes.
    pub fn note_gone(&mut self, there: impl Fn(&str) -> bool, now: u64) {
        let ids = self.fav_ids();
        self.gone.retain(|id, _| ids.contains(id) && !there(id));
        for id in ids.iter().filter(|id| !there(id)) {
            let since = *self.gone.entry(id.clone()).or_insert(now);
            if now.saturating_sub(since) > KEEP_GONE {
                self.favs = favs::remove_app(&self.favs, id);
                self.gone.remove(id);
            }
        }
    }

    /// An update gave the app another id: everything kept about it goes along.
    pub fn renamed(&mut self, old: &str, new: &str) {
        for f in &mut self.favs {
            match f {
                Fav::App(id) if id == old => *id = new.into(),
                Fav::Group(g) => g.ids.iter_mut().filter(|x| *x == old).for_each(|x| *x = new.into()),
                _ => {}
            }
        }
        self.favs = favs::clean(std::mem::take(&mut self.favs));
        self.moved.iter_mut().filter(|x| x.0 == old).for_each(|x| x.0 = new.into());
        if let Some(a) = self.cats.remove(old) {
            self.cats.insert(new.into(), a);
        }
        if let Some(n) = self.names.remove(old) {
            self.names.insert(new.into(), n);
        }
        if let Some(s) = self.seen.remove(old) {
            self.seen.insert(new.into(), s);
        }
        self.gone.remove(old);
    }

    pub fn move_cat(&mut self, id: &str, cat: Option<Cat>) {
        self.moved.retain(|x| x.0 != id);
        if let Some(c) = cat {
            self.moved.insert(0, (id.to_string(), c));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(n: &str) -> Fav {
        Fav::App(n.into())
    }
    fn g(key: u32, ids: &[&str]) -> Fav {
        Fav::Group(Group { key, name: "G".into(), size: 1, grid: 0, ids: ids.iter().map(|x| x.to_string()).collect() })
    }

    #[test]
    fn everything_comes_back_from_the_file() {
        let mut s = Store { favs: vec![a("x"), g(3, &["y", "z"])], all_cats: true, split: 180.5, table: 1, migrated: json!({"at": 5}), ..Default::default() };
        // a big dense group is as big when it is read again
        let Fav::Group(mut big) = g(9, &["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14"]) else { unreachable!() };
        (big.size, big.grid) = (favs::size_of(2, 2), 32);
        s.favs.push(Fav::Group(big));
        s.move_cat("x", Some(Cat::Game));
        s.move_cat("y", Some(Cat::Net));
        s.cats.insert("x".into(), Answer { cat: Cat::Dev, step: 6 });
        s.seen.insert("x".into(), Seen { name: "ex".into(), added: 9 });
        s.hidden.insert("f:c:\\a".into(), 7);
        s.names.insert("x".into(), "برنامه".into());
        s.gone.insert("z".into(), 8);
        s.rest.insert("later".into(), json!([1]));
        assert_eq!(Store::from_json(&s.to_json()), s);
        assert_eq!(s.moved[0].0, "y");
        s.move_cat("y", None);
        assert_eq!(s.moved.len(), 1);
        // the sizes of an older version
        let old = Store::from_json(&json!({"favs": [{"key": 1, "size": 12, "apps": ["a", "b"]}, {"key": 2, "size": 900, "apps": ["c", "d"]}]}));
        assert_eq!([1, 2].map(|k| favs::group(&old.favs, k).unwrap().size), [favs::size_of(2, 2), 1]);
        // nonsense in parts never costs the rest
        let odd = Store::from_json(&json!({"favs": ["a", 5, {"apps": ["b", "c", 7]}], "moved": [["a", "nothing"], 3], "cats": {"a": "x"}, "seen": []}));
        assert_eq!((odd.favs.len(), odd.moved.len(), odd.cats.len()), (2, 0, 0));
    }

    #[test]
    fn the_icon_size_is_kept_and_old_files_get_the_default() {
        let size = |v: serde_json::Value| super::super::icon_step(Store::from_json(&v).icon as u64);
        assert_eq!(size(json!({"favs": []})), 32);
        assert_eq!(size(json!({"icon": 48})), 48);
        assert_eq!(size(json!({"icon": 61})), 64);
        assert_eq!(Store::from_json(&Store { icon: 56, ..Default::default() }.to_json()).icon, 56);
    }

    #[test]
    fn an_app_that_is_away_keeps_its_place() {
        let old = vec![a("1"), a("away"), a("2"), g(1, &["p", "q", "far"]), g(2, &["r", "off"])];
        let there = |id: &str| !["away", "far", "off"].contains(&id);
        assert_eq!(shown(&old, there), [a("1"), a("2"), g(1, &["p", "q"]), a("r")]);
        // the menu only moved "2" to the front
        let new = vec![a("2"), a("1"), g(1, &["p", "q"]), a("r")];
        assert_eq!(merge(new, &old, there), [a("2"), a("1"), a("away"), g(1, &["p", "q", "far"]), g(2, &["r", "off"])]);
        // a group taken away by hand takes its missing app along; an ungrouped one leaves it alone in the list
        assert_eq!(merge(vec![a("1"), a("2"), a("r")], &old, there), [a("1"), a("away"), a("2"), g(2, &["r", "off"])]);
        assert_eq!(merge(vec![a("p"), a("q")], &old, there), [a("p"), a("q"), a("away"), a("far")]);
        // nothing away: the menu's list is the list
        assert_eq!(merge(vec![a("2")], &old, |_| true), [a("2")]);
    }

    #[test]
    fn gone_for_a_month_and_updated_ids() {
        let mut s = Store { favs: vec![a("x"), g(1, &["y", "z"])], ..Default::default() };
        let day = 86400;
        s.note_gone(|id| id != "z", 100 * day);
        assert_eq!((s.gone.len(), s.favs.len()), (1, 2));
        s.note_gone(|id| id != "z", 129 * day);
        assert_eq!(favs::group(&s.favs, 1).unwrap().ids.len(), 2);
        s.note_gone(|id| id != "z", 131 * day);
        assert_eq!((s.favs.clone(), s.gone.len()), (vec![a("x"), a("y")], 0));
        s.renamed("x", "x2");
        assert_eq!(s.favs[0], a("x2"));
        assert_eq!((plain_name("Python 3.13 (64-bit)"), plain_name("7-Zip"), plain_name("2048"), plain_name("Tool v2.1")), ("python".into(), "7-zip".into(), "2048".into(), "tool".into()));
    }
}
