//! The menu's one worker: reads, keeps and saves its data, and does what the user asked for.
//!
//! One thread owns everything and works through a queue. What may hang (Explorer, a program's file, a monitor, a
//! radio) runs on a thread beside it and posts its answer into the same queue. Between two messages nothing runs.
use super::cats::{self, Answer, Others};
use super::installs::{self, Times};
use super::recent::{self, OpenedFile};
use super::pc;
use super::sets::{self, States};
use super::store::{self, Seen, State, Store};
use super::usage::Usage;
use super::*;
use crate::settings::{self, Mode};
use crate::util::{self, Com, Res, wide};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type Tell = Arc<dyn Fn(News) + Send + Sync>;
/// Where the apps come from (None: no answer).
type Source = Arc<dyn Fn() -> Option<(Vec<App>, Times)> + Send + Sync>;

pub struct Service {
    tx: Sender<Msg>,
    files: OnceLock<Sender<super::files::Ask>>,
    dry: bool,
    tell: Tell,
    stop: Mutex<Option<Stop>>,
}

/// Ends the watcher's wait.
struct Stop(windows::Win32::Foundation::HANDLE);
unsafe impl Send for Stop {}

enum Msg {
    Act(Act),
    Started(String),
    Opened,
    Refresh,
    /// Windows says something changed there
    Changed(Look),
    /// an answer from beside: which look, its number
    Back(Look, u64, Answered),
    /// a switch or slider was set: its state now (None: as before)
    State(&'static str, Option<Ctl>),
    Flush(Sender<()>),
    Stop(Sender<()>),
}

/// What is read beside the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Look {
    Apps,
    Recent,
    Sort,
    State(&'static str),
    Facts(pc::Part),
}

enum Answered {
    Apps(Vec<App>, Times),
    Recent(Vec<OpenedFile>, Vec<(String, u64)>),
    /// (id, answer, keep it for good)
    Sort(Vec<(String, Answer, bool)>),
    State(Option<Ctl>),
    Facts(pc::Facts),
    /// it failed or broke
    Nothing,
}

impl Service {
    /// `dry`: nothing is started, changed or shut down, it is only written to the log (every test runs so). The first
    /// `News::Data` comes from the kept file within a few ms, a fresh one when Windows has answered.
    pub fn new(dry: bool, tell: impl Fn(News) + Send + Sync + 'static) -> Service {
        Self::with(dry, || crate::apps::list().ok().map(|v| (v, Times::read())), tell)
    }

    /// The same with another list of apps (tests bring invented ones).
    pub fn with(dry: bool, apps: impl Fn() -> Option<(Vec<App>, Times)> + Send + Sync + 'static, tell: impl Fn(News) + Send + Sync + 'static) -> Service {
        let apps: Source = Arc::new(apps);
        let tell: Tell = Arc::new(tell);
        let (tx, rx) = channel();
        let (t, w) = (tell.clone(), tx.clone());
        let _ = std::thread::Builder::new().name("start-menu".into()).spawn(move || Core::new(dry, apps, t, w).run(rx));
        let stop = watch(tx.clone());
        Service { tx, files: OnceLock::new(), dry, tell, stop: Mutex::new(stop) }
    }
    /// Never waits.
    pub fn act(&self, a: Act) {
        let _ = self.tx.send(Msg::Act(a));
    }
    /// An app was started from somewhere else (the bar's buttons): it is counted. Never waits.
    pub fn started(&self, id: &str) {
        let _ = self.tx.send(Msg::Started(id.to_string()));
    }
    /// Files for a text, or a later part of its list. Never waits; the parts come as `News::Files`.
    pub fn search_files(&self, a: super::files::Ask) {
        let tx = self.files.get_or_init(|| {
            let (tx, rx) = channel::<super::files::Ask>();
            let (tell, start) = (self.tell.clone(), !self.dry);
            let _ = std::thread::Builder::new().name("start-files".into()).spawn(move || {
                let mut f = super::files::Finder::default();
                let mut wait: Vec<super::files::Ask> = vec![];
                loop {
                    if wait.is_empty() {
                        match rx.recv() {
                            Ok(a) => wait.push(a),
                            Err(_) => return,
                        }
                    }
                    wait.extend(rx.try_iter());
                    // only the last text counts; of its parts, the one asked for last is on the screen
                    let no = wait.iter().map(|a| a.no).max().unwrap_or(0);
                    wait.retain(|a| a.no == no);
                    let i = wait.iter().position(|a| a.from == 0).unwrap_or(wait.len() - 1);
                    let a = wait.remove(i);
                    if a.from > 0 {
                        if let Some(p) = f.part(a.no, a.from) {
                            tell(News::Files(p));
                        }
                        continue;
                    }
                    let more = std::cell::RefCell::new(vec![]);
                    f.first(&a, start, &|p| tell(News::Files(p)), &|| {
                        more.borrow_mut().extend(rx.try_iter());
                        more.borrow().iter().any(|m: &super::files::Ask| m.no != a.no)
                    });
                    wait.extend(more.into_inner());
                }
            });
            tx
        });
        let _ = tx.send(a);
    }
    /// The menu opens: what may have changed outside is looked at again (recent files, switches), after the first frame.
    pub fn opened(&self) {
        let _ = self.tx.send(Msg::Opened);
    }
    /// Explorer came or started again: the apps are read again.
    pub fn refresh(&self) {
        let _ = self.tx.send(Msg::Refresh);
    }
    /// Waits until everything asked for before is carried out and saved (at most `limit`).
    pub fn flush(&self, limit: Duration) -> bool {
        let (tx, rx) = channel();
        self.tx.send(Msg::Flush(tx)).is_ok() && rx.recv_timeout(limit).is_ok()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        if let Some(s) = self.stop.lock().ok().and_then(|mut s| s.take()) {
            unsafe {
                let _ = windows::Win32::System::Threading::SetEvent(s.0);
            }
        }
        let (tx, rx) = channel();
        if self.tx.send(Msg::Stop(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(2));
        }
    }
}

/// Runs `f` beside and waits for it at most `limit`. A call that hangs is left behind.
pub fn timed<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(f());
        })
        .ok()?;
    rx.recv_timeout(limit).ok()
}

// ---------------------------------------------------------------------------------------------------------------
// what Windows tells by itself

/// One thread that sleeps until a Start menu folder, the Recent folder or the list of Store packages changes.
fn watch(tx: Sender<Msg>) -> Option<Stop> {
    use windows::Win32::Foundation::*;
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::*;
    let stop = unsafe { CreateEventW(None, true, false, None) }.ok()?;
    let end = stop.0 as isize;
    std::thread::Builder::new()
        .name("start-watch".into())
        .spawn(move || unsafe {
            let mut on: Vec<(HANDLE, Look)> = vec![];
            let mut dir = |p: &PathBuf, deep: bool, look: Look| {
                let w = wide(&p.to_string_lossy());
                let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
                if let Ok(h) = FindFirstChangeNotificationW(windows::core::PCWSTR(w.as_ptr()), deep, what) {
                    on.push((h, look));
                }
            };
            installs::start_folders().iter().for_each(|p| dir(p, true, Look::Apps));
            recent::folder().iter().for_each(|p| dir(p, false, Look::Recent));
            let mut key = HKEY::default();
            let packages = wide(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages");
            let told = CreateEventW(None, false, false, None).unwrap_or_default();
            let ask = |k: HKEY| RegNotifyChangeKeyValue(k, false, REG_NOTIFY_CHANGE_NAME, Some(told), true).is_ok();
            let reg = RegOpenKeyExW(HKEY_CURRENT_USER, windows::core::PCWSTR(packages.as_ptr()), Some(0), KEY_NOTIFY, &mut key).is_ok() && ask(key);
            if reg {
                on.push((told, Look::Apps));
            }
            let mut all: Vec<HANDLE> = vec![HANDLE(end as *mut _)];
            all.extend(on.iter().map(|x| x.0));
            loop {
                let r = WaitForMultipleObjects(&all, false, INFINITE);
                let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                if i == 0 || i >= all.len() || tx.send(Msg::Changed(on[i - 1].1)).is_err() {
                    break;
                }
                let again = if all[i] == told { ask(key) } else { FindNextChangeNotification(all[i]).is_ok() };
                if !again {
                    // the folder is gone: the others are still watched
                    all.remove(i);
                    on.remove(i - 1);
                    if on.is_empty() {
                        break;
                    }
                }
                // a program that writes a lot wakes this thread a few times a second at most
                std::thread::sleep(Duration::from_millis(200));
            }
            for (h, _) in on.iter().filter(|x| x.0 != told) {
                let _ = FindCloseChangeNotification(*h);
            }
            if !key.is_invalid() {
                let _ = RegCloseKey(key);
            }
            let _ = CloseHandle(told);
        })
        .ok()?;
    Some(Stop(stop))
}

// ---------------------------------------------------------------------------------------------------------------
// the worker

/// Settings are set one after the other, each on its own lane, and only the last wish of a lane counts.
type Lanes = Arc<Mutex<HashMap<&'static str, (Option<Wish>, bool)>>>;

#[derive(Clone, Copy, Debug)]
enum Wish {
    On(bool),
    To(f32),
}

struct Core {
    dry: bool,
    source: Source,
    tell: Tell,
    tx: Sender<Msg>,
    store: Store,
    state: State,
    usage: Usage,
    apps: Vec<App>,
    times: Option<Times>,
    /// answers of the category steps that are not kept (something did not answer in time)
    loose: HashMap<String, Answer>,
    files: Vec<OpenedFile>,
    starts: Vec<(String, u64)>,
    states: States,
    facts: HashMap<&'static str, Fact>,
    recents: Arc<Mutex<recent::Files>>,
    lanes: Lanes,
    last: Option<Arc<Snapshot>>,
    /// running looks: number, since when
    beside: HashMap<Look, (u64, Instant)>,
    again: HashSet<Look>,
    number: u64,
    hung: u32,
    /// looks and saves that wait for a quiet moment
    due: HashMap<Due, Instant>,
    /// tries left while Explorer gives no apps
    tries: u32,
    short: bool,
    /// something was installed or removed: the list should differ
    expect: bool,
    /// until then a list that grows is Explorer still starting, not new apps
    settling: Option<Instant>,
    save: bool,
    count: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Due {
    Look(Look),
    Cache,
    Open,
}

fn cache_path() -> PathBuf {
    util::data_dir().join("start-cache.json")
}

fn log(line: &str) {
    crate::taskbar::log(&format!("start menu: {line}"));
}

impl Core {
    fn new(dry: bool, source: Source, tell: Tell, tx: Sender<Msg>) -> Core {
        Core {
            dry,
            source,
            tell,
            tx,
            store: Store::default(),
            state: State::Locked,
            usage: Usage::read(),
            apps: vec![],
            times: None,
            loose: HashMap::new(),
            files: vec![],
            starts: vec![],
            states: States::new(),
            facts: HashMap::new(),
            recents: Default::default(),
            lanes: Default::default(),
            last: None,
            beside: HashMap::new(),
            again: HashSet::new(),
            number: 0,
            hung: 0,
            due: HashMap::new(),
            tries: 5,
            short: false,
            expect: false,
            settling: None,
            save: false,
            count: false,
        }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        let _c = Com::init();
        self.open();
        self.read_cache();
        self.states.extend(sets::quick_states());
        self.send();
        self.look(Look::Apps);
        self.look(Look::Recent);
        self.look(Look::State("bright"));
        self.look(Look::State("bt"));
        self.look_facts();
        loop {
            let next = self.due.values().min().copied();
            let first = match next {
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
            };
            let mut done = vec![];
            let mut end = false;
            match first {
                Ok(m) => {
                    // everything that waits, then one snapshot
                    let mut m = Some(m);
                    while let Some(x) = m {
                        match x {
                            Msg::Flush(t) => done.push(t),
                            Msg::Stop(t) => {
                                done.push(t);
                                end = true;
                            }
                            x => self.take(x),
                        }
                        m = if end { None } else { rx.try_recv().ok() };
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => end = true,
            }
            let now = Instant::now();
            let ready: Vec<Due> = self.due.iter().filter(|(_, t)| **t <= now || (end && self.due.contains_key(&Due::Cache))).map(|(d, _)| *d).collect();
            for d in ready {
                self.due.remove(&d);
                match d {
                    Due::Cache => self.write_cache(),
                    _ if end => {}
                    Due::Look(l) => self.look(l),
                    Due::Open => {
                        self.open();
                        self.sort_new();
                    }
                }
            }
            self.keep();
            if !end {
                self.send();
            }
            done.iter().for_each(|t| {
                let _ = t.send(());
            });
            if end {
                return;
            }
        }
    }

    /// `start.json`. Held by another program: tried again until it opens, and nothing is written before.
    fn open(&mut self) {
        if self.state != State::Locked {
            return;
        }
        let (s, state) = Store::load();
        self.state = state;
        match state {
            State::Locked => {
                self.due.insert(Due::Open, Instant::now() + Duration::from_millis(500));
            }
            State::Good => self.store = s,
            State::New => self.store = s,
            State::Backup | State::Lost => {
                log(&format!("start.json could not be read ({state:?}); it was put aside"));
                self.store = s;
                self.save = true;
            }
        }
        if state != State::Locked && self.store.table != cats::TABLE {
            // the table has learned: what no step knew is looked at again
            self.store.cats.retain(|_, a| a.step != 9);
            self.store.table = cats::TABLE;
            self.save = true;
        }
    }

    fn keep(&mut self) {
        if self.save && self.state != State::Locked {
            match self.store.save() {
                Ok(()) => self.save = false,
                Err(e) => {
                    log(&format!("not saved: {e}"));
                    self.due.insert(Due::Open, Instant::now() + Duration::from_secs(5));
                }
            }
        }
        if self.count {
            self.count = false;
            if let Err(e) = self.usage.save() {
                log(&format!("starts not saved: {e}"));
            }
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // reading

    /// Start a look beside the queue. One that runs is not started twice; one that hangs is left behind.
    fn look(&mut self, l: Look) {
        let limit = match l {
            Look::Sort => Duration::from_secs(60),
            _ => Duration::from_secs(15),
        };
        if let Some((_, since)) = self.beside.get(&l) {
            if since.elapsed() < limit {
                self.again.insert(l);
                return;
            }
            self.hung += 1;
            log(&format!("{l:?} does not answer"));
        }
        // threads that hang are never many
        if self.hung > 6 {
            return;
        }
        let work: Box<dyn FnOnce() -> Answered + Send> = match l {
            Look::Apps => {
                let s = self.source.clone();
                Box::new(move || s().map(|(v, t)| Answered::Apps(v, t)).unwrap_or(Answered::Nothing))
            }
            Look::Recent => {
                let r = self.recents.clone();
                Box::new(move || Answered::Recent(r.lock().map(|mut r| r.read()).unwrap_or_default(), recent::started()))
            }
            Look::State(id) => Box::new(move || Answered::State(sets::read(id).map(|x| x.1))),
            Look::Facts(p) => Box::new(move || Answered::Facts(pc::read(p))),
            Look::Sort => {
                let known = |a: &App| self.store.cats.contains_key(&a.id);
                let new: Vec<App> = self.apps.iter().filter(|a| !known(a)).cloned().collect();
                let moved = self.store.moved.iter().filter_map(|(id, c)| Some((self.apps.iter().find(|a| a.id == *id)?.clone(), *c))).collect();
                let (apps, answers, times) = (self.apps.clone(), self.store.cats.clone(), self.times.clone().unwrap_or_default());
                Box::new(move || Answered::Sort(sort(new, apps, answers, times, moved)))
            }
        };
        self.number += 1;
        let (n, tx) = (self.number, self.tx.clone());
        self.beside.insert(l, (n, Instant::now()));
        let _ = std::thread::Builder::new().name("start-look".into()).spawn(move || {
            let _c = Com::init();
            let a = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or(Answered::Nothing);
            let _ = tx.send(Msg::Back(l, n, a));
        });
    }

    fn later(&mut self, d: Due, ms: u64) {
        self.due.insert(d, Instant::now() + Duration::from_millis(ms));
    }

    fn look_facts(&mut self) {
        pc::PARTS.into_iter().for_each(|p| self.look(Look::Facts(p)));
    }

    /// The settings as they are now: switches, sliders, and what the page says about the PC.
    fn look_settings(&mut self) {
        let now: Vec<_> = sets::quick_states().into_iter().filter(|(id, _)| !self.dry && !self.busy(id)).collect();
        self.states.extend(now);
        self.look(Look::State("bright"));
        self.look(Look::State("bt"));
        self.look_facts();
    }

    fn take(&mut self, m: Msg) {
        match m {
            Msg::Act(a) => self.act(a),
            Msg::Started(id) => self.count_start(&id),
            Msg::Opened => {
                self.look(Look::Recent);
                self.look_settings();
                if self.apps.is_empty() {
                    self.look(Look::Apps);
                }
                // the old settings could not be read when the apps came: tried again
                if self.store.migrated.is_null() {
                    self.sort_new();
                }
            }
            Msg::Refresh => {
                self.tries = 5;
                self.look(Look::Apps);
            }
            // an installer writes several things: read once it is quiet, and again for what comes late
            Msg::Changed(Look::Apps) => {
                self.expect = true;
                self.later(Due::Look(Look::Apps), 1500);
            }
            Msg::Changed(l) => {
                if !self.due.contains_key(&Due::Look(l)) {
                    self.later(Due::Look(l), 700);
                }
            }
            Msg::Back(l, n, a) => {
                if self.beside.get(&l).is_none_or(|x| x.0 != n) {
                    // one that was given up, with an old answer
                    self.hung = self.hung.saturating_sub(1);
                    return;
                }
                self.beside.remove(&l);
                self.back(l, a);
                if self.again.remove(&l) {
                    self.look(l);
                }
            }
            Msg::State(id, c) => {
                // (told again even when it is as before: the menu may show a wish that Windows refused)
                self.last = None;
                if let Some(c) = c.filter(|_| !self.busy(id)) {
                    self.states.insert(id, c);
                    self.later(Due::Cache, 2000);
                }
                if id == "bt" {
                    self.look(Look::Facts(pc::Part::Bt));
                }
            }
            Msg::Flush(_) | Msg::Stop(_) => {}
        }
    }

    fn back(&mut self, l: Look, a: Answered) {
        match a {
            Answered::Apps(v, t) if !v.is_empty() => self.take_apps(v, t),
            Answered::Recent(files, starts) => {
                if self.files != files || self.starts != starts {
                    self.files = files;
                    self.starts = starts;
                    self.later(Due::Cache, 2000);
                }
            }
            Answered::Sort(v) => {
                for (id, a, keep) in v {
                    if keep {
                        self.store.cats.insert(id, a);
                        self.save = true;
                    } else {
                        self.loose.insert(id, a);
                    }
                }
            }
            Answered::Facts(v) => {
                for (id, f) in v {
                    match f {
                        Some(f) => self.facts.insert(id, f),
                        None => self.facts.remove(id),
                    };
                }
            }
            Answered::State(c) => {
                if let Look::State(id) = l
                    && !self.busy(id)
                    && !(self.dry && self.states.contains_key(id) && c.is_some())
                {
                    match c {
                        Some(c) => self.states.insert(id, c),
                        None => self.states.remove(id),
                    };
                    self.later(Due::Cache, 2000);
                }
            }
            // Explorer is not there yet (sign-in) or gave nothing: a few more tries, further and further apart
            _ if l == Look::Apps && self.tries > 0 => {
                self.tries -= 1;
                self.later(Due::Look(Look::Apps), 2000 << (5 - self.tries));
            }
            _ => {}
        }
    }

    fn take_apps(&mut self, mut v: Vec<App>, t: Times) {
        let mut ids = HashSet::new();
        v.retain(|a| ids.insert(a.id.clone()));
        // half of the apps gone at once is a short answer more often than the truth: asked once more
        if v.len() * 2 < self.apps.len() && !self.short {
            self.short = true;
            self.later(Due::Look(Look::Apps), 3000);
            return;
        }
        self.short = false;
        self.tries = 5;
        self.times = Some(t);
        self.pinned_files(&mut v);
        if self.apps != v {
            self.apps = v;
            self.later(Due::Cache, 500);
        } else if self.expect {
            // Explorer's own list comes a little after the shortcut
            self.later(Due::Look(Look::Apps), 6000);
        }
        self.expect = false;
        self.sort_new();
    }

    /// Favourites by a program's path: an app that starts this file takes the place, else the file stands as an app of
    /// its own.
    fn pinned_files(&mut self, v: &mut Vec<App>) {
        for id in self.store.fav_ids() {
            let Some(p) = id.strip_prefix(crate::apps::PATH) else { continue };
            let app = v.iter().filter(|a| a.id != id && a.path.eq_ignore_ascii_case(p)).min_by_key(|a| (installs::is_host(&a.path), a.name.len())).map(|a| a.id.clone());
            if let Some(app) = app {
                self.store.renamed(&id, &app);
                self.save = true;
            } else if !v.iter().any(|a| a.id == id)
                && there(p).is_ok()
                && let Some(a) = App::of_file(&id)
            {
                v.push(a);
            }
        }
    }

    /// After a new list (or the file could be opened at last): what is new, what changed its id, what has no category.
    fn sort_new(&mut self) {
        if self.times.is_none() || self.state == State::Locked || self.apps.is_empty() {
            return;
        }
        let now = installs::now();
        let before = self.store.clone();

        if self.store.migrated.is_null() {
            match migrate::old_settings() {
                Ok(bar) => {
                    let mut note = json!({"at": now, "from": Value::Null});
                    if let Some(bar) = bar {
                        let p = migrate::plan(&bar, &self.apps);
                        log(&format!("the old Start page was taken over: {}", p.note));
                        // what was made before the old file could be read stays in front
                        let mut all = self.store.favs.clone();
                        let next = favs::next_key(&all);
                        all.extend(p.favs.into_iter().map(|f| match f {
                            Fav::Group(g) => Fav::Group(Group { key: g.key + next, ..g }),
                            f => f,
                        }));
                        self.store.favs = favs::clean(all);
                        for (k, n) in p.names {
                            self.store.names.entry(k).or_insert(n);
                        }
                        if !p.kept.is_empty() {
                            self.store.rest.insert("old_start".into(), Value::Object(p.kept));
                        }
                        note = json!({"at": now, "from": "bar.json", "what": p.note});
                    }
                    self.store.migrated = note;
                }
                Err(e) => log(&format!("{e}: the old Start page is taken over later")),
            }
            let mut v = std::mem::take(&mut self.apps);
            self.pinned_files(&mut v);
            self.apps = v;
        }
        let Some(t) = self.times.as_ref() else { return };
        let there: HashSet<&str> = self.apps.iter().map(|a| a.id.as_str()).collect();

        // an update can change an app's id: the one that went and the one that came have the same name
        let first = self.store.seen.is_empty();
        let new: Vec<(String, String)> = self.apps.iter().filter(|a| !self.store.seen.contains_key(&a.id)).map(|a| (a.id.clone(), store::plain_name(&a.name))).collect();
        if !first {
            for (id, name) in &new {
                let mut old = self.store.seen.iter().filter(|(k, s)| s.name == *name && !there.contains(k.as_str())).map(|(k, _)| k.clone());
                if let (Some(old), None) = (old.next(), old.next()) {
                    self.store.renamed(&old, id);
                }
            }
        }
        if first {
            self.settling = Some(Instant::now() + Duration::from_secs(600));
        }
        let settling = self.settling.is_some_and(|t| Instant::now() < t);
        for a in &self.apps {
            if self.store.seen.contains_key(&a.id) {
                continue;
            }
            let came = t.came(a).map(|c| c.min(now)).filter(|c| now - c < recent::NEW);
            let added = if cats::extra(a) || a.id.starts_with(crate::apps::PATH) || installs::in_windows(&a.path) {
                0
            } else if first || settling || a.packaged {
                came.unwrap_or(0)
            } else {
                // it was not here at the last look: new now, unless Windows says it is older
                came.or(t.came(a).is_none().then_some(now)).unwrap_or(0)
            };
            self.store.seen.insert(a.id.clone(), Seen { name: store::plain_name(&a.name), added });
        }
        self.store.note_gone(|id| there.contains(id), now);

        let mut ask = false;
        for a in &self.apps {
            if !self.store.cats.contains_key(&a.id) {
                match cats::quick(a) {
                    Some(x) if !cats::extra(a) => {
                        self.store.cats.insert(a.id.clone(), x);
                    }
                    _ => ask = true,
                }
            }
        }
        self.save |= self.store != before;
        if ask {
            self.look(Look::Sort);
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // the snapshot

    fn build(&self) -> Snapshot {
        let now = installs::now();
        let mut apps: Vec<Item> = self
            .apps
            .iter()
            .map(|a| {
                let hand = self.store.moved.iter().find(|x| x.0 == a.id).map(|x| x.1);
                let sorted = self.store.cats.get(&a.id).or_else(|| self.loose.get(&a.id)).copied();
                let mut app = a.clone();
                if let Some(n) = self.store.names.get(&a.id) {
                    app.name = n.clone();
                }
                Item { cat: hand.or(sorted.map(|x| x.cat)).or_else(|| cats::quick(a).map(|x| x.cat)).unwrap_or(Cat::Tool), hand: hand.is_some(), extra: cats::extra(a), used: self.usage.score(&a.id, now), app }
            })
            .collect();
        apps.sort_by(|a, b| by_name(&a.app.name, &b.app.name).then_with(|| a.app.id.cmp(&b.app.id)));
        let there: HashSet<&str> = self.apps.iter().map(|a| a.id.as_str()).collect();
        let favs = store::shown(&self.store.favs, |id| there.contains(id));
        let starts = recent::last_starts(&apps, self.starts.iter().map(|(k, t)| (k.as_str(), *t)).chain(self.usage.last()));
        let recent = recent::list(&apps, &starts, &self.store.seen, &self.files, &self.store.hidden, |id| favs::has(&favs, id), now);
        Snapshot { apps, favs, recent, sets: sets::list(&self.states), facts: self.facts.clone(), all_cats: self.store.all_cats, split: self.store.split, icon: super::icon_step(self.store.icon as u64) }
    }

    /// Tell the menu when something shown changed. Before the first list of apps, or while the file is held, there is
    /// nothing true to show.
    fn send(&mut self) {
        if self.apps.is_empty() || self.state == State::Locked || (self.store.migrated.is_null() && self.times.is_none()) {
            return;
        }
        let s = self.build();
        if self.last.as_deref() != Some(&s) {
            let s = Arc::new(s);
            self.last = Some(s.clone());
            (self.tell)(News::Data(s));
        }
    }

    fn read_cache(&mut self) {
        let Some(v) = std::fs::read(cache_path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return };
        let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let s = |x: &Value| x.as_str().unwrap_or_default().to_string();
        self.apps = list("apps").iter().map(|a| App { name: s(&a[0]), id: s(&a[1]), path: s(&a[2]), packaged: a[3] == true, desktop: a[4] == true }).filter(|a| !a.id.is_empty()).collect();
        self.files = list("files").iter().map(|f| OpenedFile { path: s(&f[0]), folder: f[1] == true, when: f[2].as_u64().unwrap_or(0) }).collect();
        self.starts = list("starts").iter().map(|x| (s(&x[0]), x[1].as_u64().unwrap_or(0))).collect();
        for id in sets::live() {
            let c = match &v["states"][id] {
                Value::Bool(b) => Ctl::Switch(*b),
                x => match x.as_f64() {
                    Some(n) => Ctl::Slider(n as f32),
                    None => continue,
                },
            };
            self.states.insert(id, c);
        }
    }

    fn write_cache(&self) {
        let states: Map<String, Value> = self
            .states
            .iter()
            .filter_map(|(k, c)| Some((k.to_string(), match c { Ctl::Switch(b) => json!(b), Ctl::Slider(v) => json!(v), _ => return None })))
            .collect();
        let v = json!({
            "apps": self.apps.iter().map(|a| json!([a.name, a.id, a.path, a.packaged, a.desktop])).collect::<Vec<_>>(),
            "files": self.files.iter().map(|f| json!([f.path, f.folder, f.when])).collect::<Vec<_>>(),
            "starts": self.starts,
            "states": states,
        });
        if let Err(e) = util::write_atomic(&cache_path(), v.to_string().as_bytes()) {
            log(&format!("cache not written: {e}"));
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // acts

    fn mode(&self) -> Mode {
        if self.dry { Mode::DryRun } else { Mode::Apply }
    }

    fn busy(&self, id: &str) -> bool {
        self.lanes.lock().is_ok_and(|l| l.get(id).is_some_and(|x| x.1))
    }

    fn count_start(&mut self, id: &str) {
        if self.dry || id.is_empty() {
            return;
        }
        self.usage.count(id, installs::now());
        self.count = true;
    }

    fn act(&mut self, a: Act) {
        if self.dry {
            log(&format!("dry: {}", name_of(&a)));
        }
        let app = |id: &str| self.apps.iter().find(|x| x.id == id).cloned();
        match a.clone() {
            Act::Favs(v) => {
                if self.state == State::Locked {
                    return self.failed(a, "The menu's file is in use by another program");
                }
                // what the menu could show: an app that came back since its list was sent is still away for it
                let there: HashSet<&str> = match &self.last {
                    Some(s) => s.apps.iter().map(|i| i.app.id.as_str()).collect(),
                    None => self.apps.iter().map(|a| a.id.as_str()).collect(),
                };
                self.store.favs = store::merge(v, &self.store.favs, |id| there.contains(id));
                self.save = true;
            }
            Act::AllCats(on) => {
                self.save |= self.store.all_cats != on;
                self.store.all_cats = on;
            }
            Act::Split(w) => {
                self.save |= self.store.split != w;
                self.store.split = w;
            }
            Act::IconSize(v) => {
                let v = super::icon_step(v as u64);
                self.save |= self.store.icon != v;
                self.store.icon = v;
            }
            Act::MoveCat { id, cat } => {
                self.store.move_cat(&id, Some(cat));
                self.save = true;
            }
            Act::UnmoveCat { id, before } => {
                self.store.move_cat(&id, before);
                self.save = true;
            }
            Act::DropRecent(r) => {
                self.store.hidden.insert(recent::key(&r.kind), installs::now().max(r.when));
                // the oldest are forgotten: what they hide has long left the list
                while self.store.hidden.len() > 500 {
                    let Some(old) = self.store.hidden.iter().min_by_key(|x| *x.1).map(|x| x.0.clone()) else { break };
                    self.store.hidden.remove(&old);
                }
                self.save = true;
            }
            Act::KeepRecent(r) => self.save |= self.store.hidden.remove(&recent::key(&r.kind)).is_some(),
            Act::Launch(id) => {
                let count = self.tx.clone();
                self.beside(a, move |dry| {
                    crate::apps::launch(&id, dry)?;
                    let _ = count.send(Msg::Started(id));
                    Ok(())
                })
            }
            Act::LaunchAdmin(id) => match app(&id) {
                None => self.failed(a, "This app is not there any more"),
                Some(x) => {
                    let count = self.tx.clone();
                    // a shortcut that starts another program has its words: only Windows knows them
                    let what = if x.path.is_empty() || installs::is_host(&x.path) { x.launch_target() } else { x.path.clone() };
                    self.beside(a, move |dry| {
                        if shell("runas", &what, "", dry)? {
                            let _ = count.send(Msg::Started(id));
                        }
                        Ok(())
                    })
                }
            },
            Act::AppFolder(id) => match app(&id) {
                Some(x) if !x.path.is_empty() => self.beside(a, move |dry| show(&x.path, dry)),
                Some(_) => self.failed(a, "Windows keeps this app's files closed"),
                None => self.failed(a, "This app is not there any more"),
            },
            Act::Uninstall(id) => match app(&id) {
                Some(mut x) => self.beside(a, move |dry| {
                    // a web app or a script starts another program: that program's uninstaller is not the app's
                    if installs::is_host(&x.path) {
                        x.path.clear();
                    }
                    // Windows removes a Store app with its data and asks nothing by itself
                    if x.packaged && !dry && !sure(&x.name) {
                        return Ok(());
                    }
                    crate::apps::uninstall(&x, dry).map(|_| ())
                }),
                None => self.failed(a, "This app is not there any more"),
            },
            Act::OpenFile(path) => self.beside(a, move |dry| {
                there(&path)?;
                shell("open", &path, "", dry).map(|_| ())
            }),
            Act::ShowFile(path) => self.beside(a, move |dry| {
                there(&path)?;
                show(&path, dry)
            }),
            Act::OpenFileAdmin(path) => self.beside(a, move |dry| {
                there(&path)?;
                shell("runas", &path, "", dry).map(|_| ())
            }),
            Act::OpenWith(path) => self.beside(a, move |dry| {
                there(&path)?;
                shell("openas", &path, "", dry).map(|_| ())
            }),
            Act::Tool { id, page } => {
                let mode = self.mode();
                self.beside(a, move |_| crate::setcat::act(id, "", page, mode).map(|_| ()))
            }
            Act::CloseWindow(h) => self.beside(a, move |dry| {
                use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
                if !dry {
                    let h = windows::Win32::Foundation::HWND(h as *mut _);
                    unsafe { PostMessageW(Some(h), WM_CLOSE, Default::default(), Default::default()) }.map_err(|e| e.message())?;
                }
                Ok(())
            }),
            Act::Switch { id, on } => self.set(a, id, Wish::On(on), Ctl::Switch(on)),
            Act::Slider { id, v } => self.set(a, id, Wish::To(v), Ctl::Slider(v.clamp(0.0, 1.0))),
            Act::Facts => self.look_settings(),
            Act::Page(id) => match sets::page(id) {
                Some(p) => {
                    let mode = self.mode();
                    self.beside(a, move |_| settings::open_uri(p, mode).map(|_| ()))
                }
                None => self.failed(a, "There is no such page"),
            },
            Act::Power(id) => match sets::power_name(id) {
                Some(p) => {
                    // the PC may be off a moment later
                    self.keep();
                    let mode = self.mode();
                    self.beside(a, move |_| settings::power_action(p, mode).map(|_| ()))
                }
                None => self.failed(a, "There is no such action"),
            },
            Act::Web(text) => self.beside(a, move |dry| shell("open", &web(&text), "", dry).map(|_| ())),
        }
    }

    fn failed(&self, act: Act, why: &str) {
        (self.tell)(News::Failed { act, why: why.into() });
    }

    /// Something that may take long or hang: on its own thread.
    fn beside(&self, act: Act, f: impl FnOnce(bool) -> Res<()> + Send + 'static) {
        let (tell, dry) = (self.tell.clone(), self.dry);
        let _ = std::thread::Builder::new().name("start-act".into()).spawn(move || {
            let _c = Com::init();
            if let Err(why) = f(dry) {
                tell(News::Failed { act, why });
            }
        });
    }

    /// A switch or slider: shown at once, carried out on its lane, the last wish wins.
    fn set(&mut self, act: Act, id: &'static str, w: Wish, shown: Ctl) {
        let fits = match (self.states.get(id), w) {
            (Some(Ctl::Switch(_)), Wish::On(_)) => true,
            (Some(Ctl::Slider(_)), Wish::To(v)) => v.is_finite(),
            _ => false,
        };
        if !fits {
            // the menu showed the wish already: it gets the truth again
            self.last = None;
            return self.failed(act, "This PC does not offer it");
        }
        let before = self.states.insert(id, shown);
        let Ok(mut l) = self.lanes.lock() else { return };
        let lane = l.entry(id).or_insert((None, false));
        lane.0 = Some(w);
        if lane.1 {
            return;
        }
        lane.1 = true;
        drop(l);
        let (lanes, tell, tx, mode) = (self.lanes.clone(), self.tell.clone(), self.tx.clone(), self.mode());
        let _ = std::thread::Builder::new().name("start-set".into()).spawn(move || {
            let _c = Com::init();
            let mut bad = None;
            loop {
                let Ok(mut l) = lanes.lock() else { return };
                let Some(lane) = l.get_mut(id) else { return };
                let Some(w) = lane.0.take() else {
                    lane.1 = false;
                    break;
                };
                drop(l);
                bad = match w {
                    Wish::On(on) => sets::switch(id, on, mode),
                    Wish::To(v) => sets::slide(id, v, mode),
                }
                .err();
            }
            // what Windows made of it; a monitor answers with the old value for a moment, so it is asked only on failure
            let state = if mode == Mode::DryRun || (bad.is_none() && id == "bright") { None } else { sets::read(id).map(|x| x.1).or(before.filter(|_| bad.is_some())) };
            let _ = tx.send(Msg::State(id, state));
            if let Some(why) = bad {
                tell(News::Failed { act, why });
            }
        });
    }
}

/// The act's name for the log: no paths, no names, no text the user typed.
fn name_of(a: &Act) -> String {
    match a {
        Act::Switch { id, on } => format!("Switch {id} {on}"),
        Act::Slider { id, v } => format!("Slider {id} {v:.2}"),
        Act::Page(id) => format!("Page {id}"),
        Act::Power(id) => format!("Power {id}"),
        a => format!("{a:?}").split(['(', ' ', '{']).next().unwrap_or("").to_string(),
    }
}

/// Moved or deleted? A file on another computer is not asked for here, opening it tells.
fn there(path: &str) -> Res<()> {
    let gone = installs::drive_of(path) != installs::Drive::Far && std::fs::symlink_metadata(path).is_err();
    if gone { Err("Moved or deleted".into()) } else { Ok(()) }
}

/// Hand something to the shell. Ok(false): the user said no (the administrator question). The only place here that
/// starts anything, and not when `dry`.
fn shell(verb: &str, what: &str, args: &str, dry: bool) -> Res<bool> {
    use windows::Win32::Foundation::{ERROR_CANCELLED, GetLastError};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;
    if dry {
        return Ok(true);
    }
    let run = |verb: &str| {
        let dir = std::path::Path::new(what).parent().filter(|_| what.as_bytes().get(1) == Some(&b':')).map(|d| wide(&d.to_string_lossy()));
        let (v, w, a) = (wide(verb), wide(what), wide(args));
        let ptr = |s: &Vec<u16>| PCWSTR(s.as_ptr());
        unsafe {
            let r = ShellExecuteW(None, ptr(&v), ptr(&w), if args.is_empty() { PCWSTR::null() } else { ptr(&a) }, dir.as_ref().map(ptr).unwrap_or(PCWSTR::null()), SW_SHOWNORMAL);
            (r.0 as isize, GetLastError())
        }
    };
    let (mut r, mut e) = run(verb);
    // no program for this kind of file yet: Windows asks which one
    if r == 31 && verb == "open" {
        (r, e) = run("openas");
    }
    match r {
        33.. => Ok(true),
        _ if e == ERROR_CANCELLED => Ok(false),
        2 | 3 => Err("Moved or deleted".into()),
        5 => Err("Windows did not allow it".into()),
        _ => Err("Windows could not open it".into()),
    }
}

/// The second question before a Store app is removed; Enter alone says no.
fn sure(name: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let text = wide(&format!("Uninstall {name}?\nThe app and its data are removed from this account."));
    let how = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe { MessageBoxW(None, windows::core::PCWSTR(text.as_ptr()), windows::core::w!("Uninstall"), how) == IDYES }
}

/// Show a file in its folder, selected.
fn show(path: &str, dry: bool) -> Res<()> {
    shell("open", "explorer.exe", &format!("/select,\"{path}\""), dry).map(|_| ())
}

fn web(text: &str) -> String {
    let mut q = String::new();
    for b in text.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => q.push(b as char),
            b' ' => q.push('+'),
            b => q.push_str(&format!("%{b:02X}")),
        }
    }
    format!("https://www.google.com/search?q={q}")
}

/// Windows' own order of names: no case, numbers by their value, every script in its alphabet.
fn by_name(a: &str, b: &str) -> std::cmp::Ordering {
    use windows::Win32::Globalization::*;
    let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let r = unsafe { CompareStringEx(windows::core::w!("en-US"), COMPARE_STRING_FLAGS(NORM_IGNORECASE.0 | SORT_DIGITSASNUMBERS.0), &w(a), &w(b), None, None, Some(windows::Win32::Foundation::LPARAM(0))) };
    match r.0 {
        1 => std::cmp::Ordering::Less,
        2 => std::cmp::Ordering::Equal,
        3 => std::cmp::Ordering::Greater,
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

/// The category steps for the apps that have no answer yet.
fn sort(new: Vec<App>, apps: Vec<App>, answers: BTreeMap<String, Answer>, times: Times, moved: Vec<(App, Cat)>) -> Vec<(String, Answer, bool)> {
    const LIMIT: Duration = Duration::from_millis(1500);
    let mut answers: HashMap<String, Answer> = answers.into_iter().collect();
    let (packages, opens) = (Arc::new(installs::packages()), Arc::new(facts::opens()));
    let programs = Arc::new(times.programs);
    let read = |a: &App| {
        let (a, p, k, o) = (a.clone(), programs.clone(), packages.clone(), opens.clone());
        timed(LIMIT, move || facts::read(&a, &p, &k, &o)).unwrap_or(facts::Facts { cut: true, ..Default::default() })
    };
    let (real, extra): (Vec<App>, Vec<App>) = new.into_iter().partition(|a| !cats::extra(a));
    let found: Vec<(App, facts::Facts)> = real.into_iter().map(|a| (cats::quick(&a).map(|_| Default::default()).unwrap_or_else(|| read(&a)), a)).map(|(f, a)| (a, f)).collect();
    let mut others = Others {
        shortcuts: &times.shortcuts,
        sorted: apps.iter().filter(|a| !cats::extra(a)).filter_map(|a| Some((a.name.to_lowercase(), answers.get(&a.id).copied().or_else(|| cats::quick(a))?.cat))).collect(),
        moved: if found.is_empty() { vec![] } else { moved.iter().map(|(a, c)| (read(a).publisher, *c)).collect() },
    };
    // what an app declares itself first: a folder's other apps can go by it
    for (a, f) in &found {
        let x = cats::decide(a, f, &others);
        if x.step <= 3 {
            others.sorted.insert(a.name.to_lowercase(), x.cat);
        }
    }
    let mut out = vec![];
    for (a, f) in &found {
        let x = cats::decide(a, f, &others);
        answers.insert(a.id.clone(), x);
        // an answer worked out without everything is asked for again at the next start
        out.push((a.id.clone(), x, !f.cut));
    }
    for a in &extra {
        let x = cats::of_app(a, &apps, &answers, &times.shortcuts).map(|cat| Answer { cat, step: 4 }).or_else(|| cats::quick(a)).unwrap_or(Answer { cat: Cat::Tool, step: 9 });
        out.push((a.id.clone(), x, true));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_by_its_path_is_never_lost() {
        let me = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let app = App { name: "Editor".into(), id: "Example.Editor".into(), path: r"C:\x\editor.exe".into(), ..Default::default() };
        let mut c = Core::new(true, Arc::new(|| None), Arc::new(|_| {}), channel().0);
        c.store.favs = vec![Fav::App(format!("path:{me}")), Fav::App(r"path:c:\X\Editor.exe".into()), Fav::App(r"path:C:\gone\x.exe".into())];
        // the list is short at the first look: the file on this PC stands for itself, the others wait
        let mut v = vec![];
        c.pinned_files(&mut v);
        assert_eq!(v.iter().map(|a| a.path.clone()).collect::<Vec<_>>(), [me.clone()]);
        assert_eq!(c.store.favs.len(), 3);
        // then the app is there: it takes its pin's place
        let mut v = vec![app];
        c.pinned_files(&mut v);
        assert_eq!(c.store.favs[1], Fav::App("Example.Editor".into()));
        assert_eq!((v.len(), c.store.favs.len()), (2, 3));
    }
}
