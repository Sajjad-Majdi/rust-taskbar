//! Once: the old Start page's pins and folders become favourites and groups. `bar.json` is only read; a copy of it is
//! made before anything else.
use super::installs;
use super::{Fav, Group, favs};
use crate::apps::App;
use crate::catalog;
use crate::util;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const FOLDER: &str = "folder:";
pub const COPY: &str = "bar.json.before-0.6.0";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub favs: Vec<Fav>,
    pub names: BTreeMap<String, String>,
    /// what the new menu has no place for, kept as it was
    pub kept: Map<String, Value>,
    /// what was decided, in numbers (for the log and the file)
    pub note: Value,
}

/// The old settings: the file, else the bar's own copy of the last good one. `Ok(None)`: there is none (a new PC).
/// `Err`: it is there and cannot be read now, so nothing is taken over yet.
pub fn old_settings() -> util::Res<Option<Value>> {
    let p = util::data_dir().join("bar.json");
    let mut there = false;
    for f in [p.clone(), p.with_extension("json.bak")] {
        match std::fs::read(&f) {
            Ok(b) => match serde_json::from_slice::<Value>(&b) {
                Ok(v) if v.is_object() => {
                    let copy = util::data_dir().join(COPY);
                    if !copy.exists() {
                        util::write_atomic(&copy, &b)?;
                    }
                    return Ok(Some(v));
                }
                _ => there = true,
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => there = true,
        }
    }
    if there { Err("bar.json cannot be read".into()) } else { Ok(None) }
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

/// The names the old page gave to the sections itself.
fn own_section(name: &str) -> bool {
    let n = name.trim();
    !catalog::GROUPS.iter().any(|g| g.0.eq_ignore_ascii_case(n)) && !["My apps", "New group", "Pinned", "Groups"].iter().any(|x| n.eq_ignore_ascii_case(x)) && !n.to_lowercase().starts_with("new group ")
}

pub fn plan(bar: &Value, apps: &[App]) -> Plan {
    let find = |id: &str| apps.iter().find(|a| a.id == id);
    let look = &bar["start_look"];
    let unknown = std::cell::RefCell::new(std::collections::BTreeSet::new());
    // a pinned program file is the app that starts it; one that no app starts (or not yet: the list may be short at a
    // first start) stays a favourite by its path
    let real = |id: &str| -> Option<String> {
        let Some(p) = id.strip_prefix(crate::apps::PATH) else { return Some(id.to_string()) };
        let hit = apps.iter().filter(|a| a.path.eq_ignore_ascii_case(p)).min_by_key(|a| (installs::is_host(&a.path), a.name.len())).map(|a| a.id.clone());
        if hit.is_none() {
            unknown.borrow_mut().insert(p.to_lowercase());
        }
        hit.or_else(|| Some(id.to_string()))
    };
    let mut out: Vec<Fav> = vec![];
    let own = strs(&look["pinned"]);
    let from_bar = own.is_empty();
    let pins = if from_bar { strs(&bar["pins"]) } else { own };
    out.extend(pins.iter().filter_map(|id| real(id)).map(Fav::App));
    let pinned = out.len();

    let folders: Vec<(String, Vec<String>)> = bar["start_folders"].as_array().into_iter().flatten().filter_map(|f| Some((f["name"].as_str()?.to_string(), strs(&f["apps"])))).collect();
    let own_order = look["order"].as_str() == Some("own");
    let (mut made, mut left, mut loose) = (vec![], vec![], 0);
    let mut key = 0;
    let mut add_folder = |name: &str, ids: &[String], out: &mut Vec<Fav>| match his(name, ids, own_order, find) {
        Some(why) => {
            key += 1;
            made.push(json!([ids.len(), why]));
            out.push(Fav::Group(Group { key, name: name.trim().to_string(), size: favs::fit(ids.len()), grid: 0, ids: ids.to_vec() }));
        }
        None => left.push(json!(ids.len())),
    };

    // the sections in their order; before 0.4.17 there was one list
    let sections: Vec<(String, Vec<String>)> = match bar["start_groups"].as_array() {
        Some(a) => a.iter().map(|g| (g["name"].as_str().unwrap_or("").to_string(), strs(&g["items"]))).collect(),
        None => vec![(String::new(), strs(&bar["start_pins"]))],
    };
    let mut placed: Vec<String> = vec![];
    for (name, items) in &sections {
        let single: Vec<String> = items.iter().filter(|x| !x.starts_with(FOLDER)).filter_map(|x| real(x)).collect();
        loose += single.len();
        // apps he put side by side under a name of his own
        let together = !name.trim().is_empty() && own_section(name) && single.len() > 1;
        if together {
            add_folder(name, &single, &mut out);
        }
        for i in items {
            match i.strip_prefix(FOLDER) {
                Some(n) => {
                    if let Some(f) = folders.iter().find(|f| f.0 == n).filter(|_| !placed.iter().any(|p| p == n)) {
                        placed.push(n.to_string());
                        add_folder(&f.0, &f.1, &mut out);
                    }
                }
                None if !together => out.extend(real(i).map(Fav::App)),
                None => {}
            }
        }
    }
    for f in folders.iter().filter(|f| !placed.contains(&f.0)) {
        add_folder(&f.0, &f.1, &mut out);
    }

    let mut kept = Map::new();
    for k in ["hidden_apps", "icons_of", "colours"] {
        let v = &look[k];
        if v.as_array().is_some_and(|a| !a.is_empty()) || v.as_object().is_some_and(|o| !o.is_empty()) {
            kept.insert(k.into(), v.clone());
        }
    }
    let names = look["names_of"].as_object().into_iter().flatten().filter_map(|(k, x)| Some((k.clone(), x.as_str().filter(|s| !s.trim().is_empty())?.to_string()))).collect();
    let note = json!({"pins": pinned, "from_bar": from_bar, "single_apps": loose, "folders": made, "topic_folders_left": left, "unknown_pins": unknown.borrow().len()});
    Plan { favs: favs::clean(out), names, kept, note }
}

/// Is this folder the person's own work, and how does it show? The old program made folders by topic itself, and they
/// hold nearly every app.
fn his<'a>(name: &str, ids: &[String], own_order: bool, find: impl Fn(&str) -> Option<&'a App>) -> Option<&'static str> {
    if !catalog::is_topic_name(name) {
        return Some("own name");
    }
    let apps: Vec<&App> = ids.iter().filter_map(|id| find(id)).collect();
    // by name is how the program filled them; the order is only his where the page showed his order
    if own_order && apps.windows(2).any(|w| w[0].name.to_lowercase() > w[1].name.to_lowercase()) {
        return Some("own order");
    }
    // the topics of the first versions were sorted by other rules: their content says nothing
    // (and Other is where the program put whatever was left)
    let topic = catalog::topic_order().into_iter().find(|t| t.eq_ignore_ascii_case(name.trim()) && *t != catalog::OTHER)?;
    let moved = apps
        .iter()
        .filter(|a| match catalog::topic(a) {
            Some(t) => t != topic,
            None => true,
        })
        .count();
    // one or two of many can come from a table that has learned since; a hand that sorts moves more
    (moved > 0 && moved * 4 >= apps.len()).then_some("moved apps")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> App {
        App { name: name.into(), id: format!("id.{name}"), path: format!(r"C:\x\{name}.exe"), ..Default::default() }
    }
    fn ids(n: &[&str]) -> Vec<String> {
        n.iter().map(|x| format!("id.{x}")).collect()
    }
    fn one(n: &str) -> Fav {
        Fav::App(format!("id.{n}"))
    }
    fn all() -> Vec<App> {
        ["Audacity", "Blender", "Cubase", "Discord", "Eclipse", "Firefox", "GIMP", "Krita", "Opera", "Slack", "Spotify", "Vivaldi", "Zorb"].iter().map(|n| app(n)).collect()
    }

    #[test]
    fn pins_then_his_folders_and_none_of_the_topics() {
        let bar = json!({
            "pins": ["id.Slack"],
            "start_look": {"pinned": ids(&["Firefox", "Zorb"]), "order": "use", "names_of": {"id.Zorb": "Zed"}, "hidden_apps": ["id.Opera"]},
            "start_groups": [{"name": "Work", "items": ["folder:Uni", "folder:Browsers", "id.Slack"]}, {"name": "Weekend", "items": ids(&["Cubase", "Krita"])}],
            "start_folders": [
                {"name": "Browsers", "apps": ids(&["Firefox", "Opera", "Vivaldi"])},
                {"name": "Uni", "apps": ids(&["GIMP", "Eclipse"])},
                {"name": "Folder 2", "apps": ids(&["Discord"])},
            ],
        });
        let p = plan(&bar, &all());
        let g = |key, name: &str, n: &[&str]| Fav::Group(Group { key, name: name.into(), size: 1, grid: 0, ids: ids(n) });
        assert_eq!(p.favs, [one("Firefox"), one("Zorb"), g(1, "Uni", &["GIMP", "Eclipse"]), one("Slack"), g(2, "Weekend", &["Cubase", "Krita"]), one("Discord")]);
        assert_eq!(p.names["id.Zorb"], "Zed");
        assert_eq!(p.kept["hidden_apps"], json!(["id.Opera"]));
        assert_eq!(p.note["topic_folders_left"], json!([3]));
    }

    #[test]
    fn no_own_pins_take_the_bars() {
        let bar = json!({"pins": ["path:c:\\X\\opera.EXE", "id.Slack", "path:C:\\no.exe"]});
        let p = plan(&bar, &all());
        // none is lost: a file that no app starts stays by its path
        assert_eq!(p.favs, [one("Opera"), one("Slack"), Fav::App("path:C:\\no.exe".into())]);
        assert_eq!((p.note["from_bar"] == true, p.note["unknown_pins"].as_u64()), (true, Some(1)));
        assert_eq!(plan(&json!({}), &all()).favs, []);
    }

    #[test]
    fn a_topic_folder_he_changed_is_his() {
        let folder = |name: &str, n: &[&str], order: &str| json!({"start_look": {"order": order}, "start_folders": [{"name": name, "apps": ids(n)}]});
        let made = |b: Value| plan(&b, &all()).favs.len();
        assert_eq!(made(folder("Browsers", &["Firefox", "Opera", "Vivaldi"], "own")), 0);
        assert_eq!(made(folder("Browsers", &["Vivaldi", "Firefox", "Opera"], "use")), 0);
        assert_eq!(made(folder("Browsers", &["Vivaldi", "Firefox", "Opera"], "own")), 1);
        // two of four do not belong to the topic
        assert_eq!(made(folder("Browsers", &["Firefox", "Opera", "Slack", "Zorb"], "use")), 1);
        // the old topics had other rules
        assert_eq!(made(folder("Internet & Chat", &["Firefox", "Opera", "Slack", "Zorb"], "use")), 0);
        // lone apps of a topic and unknown ones belong into Other
        assert_eq!(made(folder("Other", &["Eclipse", "Zorb"], "use")), 0);
    }

    #[test]
    fn the_one_list_of_the_first_versions() {
        let bar = json!({"start_pins": ["id.Slack", "folder:Music", "id.Opera"], "start_folders": [{"name": "Music", "apps": ids(&["Spotify", "Audacity"])}]});
        let p = plan(&bar, &all());
        assert_eq!(p.favs.len(), 3);
        assert!(matches!(&p.favs[1], Fav::Group(g) if g.name == "Music"));
    }
}
