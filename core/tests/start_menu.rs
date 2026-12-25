//! The Start menu's service from outside, with invented apps in a folder of its own. Always `dry`: nothing is started
//! or changed. One test, because the data folder is one for the whole process.
use rtbcore::apps::App;
use rtbcore::startmenu::installs::{self, Shortcut, Times};
use rtbcore::startmenu::service::Service;
use rtbcore::startmenu::*;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

fn app(name: &str) -> App {
    App { name: name.into(), id: format!("Example.{name}"), ..Default::default() }
}

fn dir() -> PathBuf {
    rtbcore::util::data_dir()
}
fn read(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir().join(name)).unwrap()).unwrap()
}

struct Menu {
    s: Service,
    news: Receiver<(Instant, News)>,
    last: Option<Arc<Snapshot>>,
    failed: Vec<String>,
}

impl Menu {
    fn new(apps: impl Fn() -> Option<(Vec<App>, Times)> + Send + Sync + 'static) -> Menu {
        let (tx, news) = channel();
        let tx = Mutex::new(tx);
        let s = Service::with(true, apps, move |n| {
            let _ = tx.lock().unwrap().send((Instant::now(), n));
        });
        Menu { s, news, last: None, failed: vec![] }
    }
    /// Reads the news until the snapshot is as wanted.
    fn until(&mut self, what: &str, ok: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(s) = self.last.clone().filter(|s| ok(s)) {
                return s;
            }
            match self.news.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok((_, News::Data(s))) => self.last = Some(s),
                Ok((_, News::Failed { why, .. })) => self.failed.push(why),
                Ok(_) => {}
                Err(_) => panic!("never came: {what}"),
            }
        }
    }
    fn act(&mut self, a: Act) {
        self.s.act(a);
        assert!(self.s.flush(WAIT));
    }
    fn fail(&mut self) -> String {
        loop {
            match self.news.recv_timeout(WAIT).expect("a failure is told").1 {
                News::Failed { why, .. } => return why,
                News::Data(s) => self.last = Some(s),
                _ => {}
            }
        }
    }
}

fn list(names: &[&str], new: &[&str]) -> (Vec<App>, Times) {
    let now = installs::now();
    let shortcuts = names.iter().map(|n| Shortcut { name: n.to_lowercase(), folders: vec![], made: if new.contains(n) { now - 3600 } else { now - 90 * installs::DAY } }).collect();
    (names.iter().map(|n| app(n)).collect(), Times { shortcuts, ..Default::default() })
}

#[test]
fn a_life_of_the_menu() {
    let root = std::env::temp_dir().join(format!("rtb-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    // nothing else runs in this process yet
    unsafe { std::env::set_var("RTB_DATA_DIR", &root) };
    let id = |n: &str| format!("Example.{n}");
    let names = ["Alba", "Birch", "Cedar", "Dahlia", "Elm", "Uninstall Alba"];

    // ---- the first run: the old page is taken over once, only what came in the last 7 days is new
    let bar = json!({"pins": [id("Elm")], "theme": "dark", "start_look": {"names_of": {id("Birch"): "Zebra"}},
        "start_folders": [{"name": "درس", "apps": [id("Alba"), id("Birch"), id("Later")]}, {"name": "Lone", "apps": [id("Cedar")]}, {"name": "Other", "apps": [id("Dahlia")]}]});
    std::fs::write(root.join("bar.json"), bar.to_string()).unwrap();
    let mut m = Menu::new(move || Some(list(&names, &["Cedar", "Uninstall Alba"])));
    let s = m.until("the first data", |_| true);
    assert_eq!(s.favs.len(), 3);
    assert_eq!(s.favs[0], Fav::App(id("Elm")));
    // an app that is not there now is not shown, and not forgotten
    assert!(matches!(&s.favs[1], Fav::Group(g) if g.name == "درس" && g.ids == [id("Alba"), id("Birch")] && g.size == 1));
    assert_eq!(s.favs[2], Fav::App(id("Cedar")));
    // his name for an app, and the order that follows it
    assert_eq!(s.apps.last().unwrap().app.name, "Zebra");
    let fresh: Vec<_> = s.recent.iter().filter(|r| r.fresh).map(|r| r.kind.clone()).collect();
    assert_eq!(fresh, [RecentKind::App(id("Cedar"))]);
    assert_eq!(std::fs::read(root.join("bar.json")).unwrap(), std::fs::read(root.join("bar.json.before-0.6.0")).unwrap());

    // ---- acts
    let cedar = s.recent.iter().find(|r| r.fresh).unwrap().clone();
    m.act(Act::DropRecent(cedar.clone()));
    m.until("Cedar out of Recent", |s| !s.recent.iter().any(|r| r.name == "Cedar"));
    m.act(Act::KeepRecent(cedar));
    m.until("Cedar back in Recent", |s| s.recent.iter().any(|r| r.name == "Cedar"));
    m.act(Act::MoveCat { id: id("Elm"), cat: Cat::Game });
    m.until("Elm among the games", |s| s.apps.iter().any(|i| i.app.name == "Elm" && i.cat == Cat::Game && i.hand));
    m.act(Act::AllCats(true));
    m.until("the choice of the page", |s| s.all_cats);
    let mut favs = m.last.clone().unwrap().favs.clone();
    favs.swap(0, 1);
    m.act(Act::Favs(favs.clone()));
    let kept = read("start.json");
    assert_eq!(kept["favs"][0]["apps"], json!([id("Alba"), id("Birch"), id("Later")]));

    // a start is told as failed only when it is; dry, nothing is counted
    m.act(Act::Launch(id("Elm")));
    m.act(Act::LaunchAdmin(id("Nothing")));
    assert_eq!(m.fail(), "This app is not there any more");
    m.act(Act::OpenFile(r"C:\no such folder\x.txt".into()));
    assert_eq!(m.fail(), "Moved or deleted");
    m.s.started(&id("Elm"));
    assert!(m.s.flush(WAIT) && !root.join("launches.json").exists());

    // a switch is shown at once and, dry, changes nothing in Windows
    let real = startmenu_state("dark");
    m.act(Act::Switch { id: "dark", on: real != Ctl::Switch(true) });
    m.until("the switch moved", |s| s.sets[0].ctl != real);
    assert_eq!(startmenu_state("dark"), real);
    // a fast drag never waits and ends on the last value
    let t = Instant::now();
    for i in 0..=500 {
        m.s.act(Act::Slider { id: "mspeed", v: i as f32 / 500.0 });
    }
    assert!(t.elapsed() < Duration::from_millis(50));
    let mouse = startmenu_state("mspeed");
    m.until("the slider at its end", |s| s.sets.iter().any(|x| x.id == "mspeed" && x.ctl == Ctl::Slider(1.0)));
    m.act(Act::Power("p-off"));
    m.act(Act::Page("wall"));
    m.act(Act::Web("a b".into()));
    m.act(Act::Uninstall(id("Elm")));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(startmenu_state("mspeed"), mouse);
    // the caches are written when it ends
    drop(m);

    // ---- the next start: from the kept file at once, though Windows does not answer; bar.json is not read again
    std::fs::write(root.join("bar.json"), json!({"pins": [id("Birch")]}).to_string()).unwrap();
    let t = Instant::now();
    let mut m = Menu::new(|| {
        std::thread::sleep(Duration::from_secs(4));
        None
    });
    let (at, first) = m.news.recv_timeout(WAIT).unwrap();
    println!("first data after {:.1} ms (this build)", (at - t).as_secs_f64() * 1000.0);
    assert!(at - t < Duration::from_millis(400));
    let News::Data(s) = first else { panic!("not the data") };
    assert_eq!((s.favs.clone(), s.all_cats, s.apps.len()), (favs, true, names.len()));
    // the queue goes on while Explorer hangs
    let t = Instant::now();
    m.act(Act::AllCats(false));
    assert!(t.elapsed() < Duration::from_secs(1));
    m.last = Some(s);
    m.until("the other page", |s| !s.all_cats);
    drop(m);

    // ---- a later look: an app that was not here is new, an update with another id is not
    let mut m = Menu::new(move || {
        let (mut v, t) = list(&["Alba", "Birch", "Cedar", "Dahlia", "Elm", "Later", "Fir"], &["Fir", "Dahlia"]);
        v[3].id = "Example.Dahlia.2".into();
        Some((v, t))
    });
    let s = m.until("the new app", |s| s.apps.iter().any(|i| i.app.name == "Fir"));
    let new = |n: &str| s.recent.iter().any(|r| r.name == n && r.fresh);
    assert!(new("Fir") && new("Cedar") && !new("Dahlia"));
    // the app that was away is back in its group
    assert!(matches!(&s.favs[0], Fav::Group(g) if g.ids == [id("Alba"), id("Birch"), id("Later")]));
    drop(m);

    // ---- a broken file: the last good one is used, the broken one is kept
    std::fs::write(root.join("start.json"), b"{\"favs\": [").unwrap();
    let mut m = Menu::new(move || Some(list(&names, &[])));
    let s = m.until("the copy", |_| true);
    assert_eq!(s.favs.len(), 3);
    drop(m);
    let aside = std::fs::read_dir(&root).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".broken-")).count();
    assert_eq!(aside, 1);
    assert!(read("start.json")["favs"].as_array().is_some_and(|f| f.len() == 3));

    // ---- an old file that cannot be read: nothing is taken over, nothing is lost, and it is tried again
    std::fs::remove_file(root.join("start.json")).unwrap();
    std::fs::remove_file(root.join("start.json.bak")).unwrap();
    std::fs::write(root.join("bar.json"), b"half a fi").unwrap();
    let mut m = Menu::new(move || Some(list(&names, &[])));
    assert_eq!(m.until("data without the old page", |_| true).favs, []);
    m.act(Act::Favs(vec![Fav::App(id("Dahlia"))]));
    assert!(read("start.json")["migrated"].is_null());
    std::fs::write(root.join("bar.json"), bar.to_string()).unwrap();
    m.s.refresh();
    let s = m.until("the old page taken over", |s| s.favs.len() == 4);
    assert_eq!(s.favs[0], Fav::App(id("Dahlia")));
    drop(m);
    let log = std::fs::read_to_string(root.join("guard.log")).unwrap();
    assert!(log.contains("dry: Power p-off") && log.contains("dry: Web") && !log.contains("a b"));
    let _ = std::fs::remove_dir_all(&root);
}

fn startmenu_state(id: &str) -> Ctl {
    sets::read(id).map(|x| x.1).unwrap()
}

/// By hand, on a real PC (`-- --ignored --nocapture`, RTB_DATA_DIR on a folder of its own): reads what is there and
/// prints numbers only. RTB_SHOW also prints the names of apps that no step knew.
#[test]
#[ignore]
fn a_real_look() {
    assert!(std::env::var("RTB_DATA_DIR").is_ok_and(|d| !d.is_empty()), "set RTB_DATA_DIR to a folder of your own");
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    for round in ["first run", "next start"] {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let t = Instant::now();
        let s = Service::new(true, move |n| {
            let _ = tx.lock().unwrap().send(n);
        });
        let mut last = None;
        while let Ok(n) = rx.recv_timeout(Duration::from_secs(4)) {
            if let News::Data(d) = n {
                println!("{round}: data after {:.1} ms: {} apps, {} favourites, {} recent ({} apps, {} new)", ms(t), d.apps.len(), d.favs.len(), d.recent.len(), d.recent.iter().filter(|r| matches!(r.kind, RecentKind::App(_))).count(), d.recent.iter().filter(|r| r.fresh).count());
                last = Some(d);
            }
        }
        let d = last.expect("some data");
        let kept = read("start.json");
        for (c, key, name) in CATS {
            let of: Vec<&Item> = d.apps.iter().filter(|i| i.cat == c).collect();
            let step = |i: &Item| kept["cats"][&i.app.id][1].as_u64().unwrap_or(0);
            let steps: Vec<usize> = (2..=9).map(|n| of.iter().filter(|i| step(i) == n).count()).collect();
            println!("  {key:6} {:3} apps, {:2} of them help files and the like, by step 2..9 {steps:?}  {name}", of.len(), of.iter().filter(|i| i.extra).count());
            if std::env::var("RTB_SHOW").is_ok() {
                of.iter().filter(|i| step(i) != 2).for_each(|i| println!("      {} {}", step(i), i.app.name));
            }
        }
        println!("  taken over: {}", kept["migrated"]["what"]);
        println!("  settings: {:?}", d.sets.iter().filter(|x| sets::live().any(|l| l == x.id)).map(|x| (x.id, matches!(x.ctl, Ctl::Page))).collect::<Vec<_>>());
        let t = Instant::now();
        for q in ["c", "visual", "win", "telegarm", "zzzz"] {
            find::find(&d, q, None, &[], false);
        }
        println!("  find: {:.3} ms each", ms(t) / 5.0);
        drop(s);
    }
}
