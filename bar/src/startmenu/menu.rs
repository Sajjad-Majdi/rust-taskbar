//! What the menu knows and does: which page is open, what the mouse and the keyboard stand on, what a click, a key, a
//! line of a small menu does. The page's own code (index.html) is the measure for every rule here.
use super::icons::{Icon, Icons, Load, Pict};
use super::look::{Sz, Ton};
use super::pages::*;
use super::parts::*;
use super::popup::*;
use super::respage::{self, HeroAction, ResFace, ResView, file_pict};
use super::scene::*;
use rtbcore::startmenu::favs;
use rtbcore::startmenu::find::find;
use super::when;
use super::{Look, Place, Tell};
use crate::gfx::{C, Dev, R};
use rtbcore::startmenu::files::{Ask, PART, Part};
use rtbcore::startmenu::find::{self, FileHit, KINDS, Kind, Row, typed_kind};
use rtbcore::winlist::WinInfo;
use rtbcore::startmenu::{Act, CATS, Cat, Ctl, Fav, ICON, ICONS, News, Recent, RecentKind, Set, Snapshot, icon_step};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionBrush, VisualCollection};
use windows::core::Result;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Home,
    All,
    Rec,
    Set,
    Res,
}

#[derive(Clone, Copy)]
enum AppSource<'a> {
    Tile,
    Group(u32, bool),
    Category,
    Recent(&'a str),
    Search,
}

fn app_lines(id: &str, source: AppSource, start: bool, bar: bool, path: &str) -> Vec<Option<Line>> {
    let mut v = vec![line("Open", "open", Do::Launch(id.into()))];
    if !matches!(source, AppSource::Search) {
        v.push(line("Run as administrator", "shield", Do::Admin(id.into())));
        v.push(line("Open file location", "folder", Do::Folder(id.into())));
    }
    v.push(None);
    v.push(if start { line("Unpin from Start", "unpin", Do::RemoveApp(id.into())) } else { line("Pin to Start", "pin", Do::AddFav(id.into())) });
    v.push(if bar { line("Unpin from taskbar", "unpin", Do::PinBar(id.into(), false)) } else { line("Pin to taskbar", "pin", Do::PinBar(id.into(), true)) });
    if !path.is_empty() {
        v.push(line("Copy path", "copy", Do::CopyPath(path.into())));
    }
    match source {
        AppSource::Group(g, resize) => {
            v.push(line("Take out of the group", "ungroup", Do::TakeOut(id.into())));
            if resize {
                v.push(line("Group size", "z4", Do::Sizes(g)));
            }
        }
        AppSource::Category => v.push(line("Move to category", "grid", Do::Cats(id.into()))),
        AppSource::Recent(r) => v.push(line("Remove from this list", "x", Do::DropRecent(r.into()))),
        _ => {}
    }
    v.extend([None, line("Uninstall", "trash", Do::Uninstall(id.into()))]);
    v
}

/// Where the bar is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

/// Something the light can stand on.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Key {
    /// a tile of the favourites ("a:id", "g:key", "+")
    Tile(String),
    /// a place in a group's plate
    Place(u32, String),
    /// the name under a big group
    Name(u32),
    /// a tile on the page of a group
    Inside(String),
    Rec(String),
    RecAll(String),
    App(String),
    CPlace(Cat, String),
    CName(Cat),
    Det(String),
    Set(&'static str),
    Res(String),
    /// a filter of the search
    Chip(usize),
    /// the web search beside the filters
    Web,
    Letter(usize),
    AllBtn,
    Gear,
    Power,
    Add,
    ShowAll,
    /// 0 favourites, 1 recent, 2 categories
    Undo(u8),
    Back,
    Seg(u8),
    Done,
    Clear,
}

/// The lists that scroll.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum List {
    Fav,
    Grp,
    All,
    Det,
    Rec,
    Res,
    Set,
}

/// One thing on the screen: where (in the panel, scrolled), in which list, and to which groups it belongs: `g` the
/// light glides inside one, `b` the arrows stay in one first, `tab` the stops of the Tab key.
#[derive(Clone, Debug)]
pub struct It {
    pub key: Key,
    pub r: R,
    pub list: Option<List>,
    g: u8,
    b: u8,
    tab: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum By {
    None,
    Mouse,
    Keys,
    Auto,
}

/// What must be done outside the menu, after it has let go of itself.
#[derive(Debug)]
pub enum Out {
    Act(Act),
    Files(Ask),
    Tell(Tell),
    Show,
    /// clicks and keys go to other windows again
    Hide,
    /// nothing is seen any more
    Gone,
    /// the parts of the screen that take the mouse (in the panel), the first one is the panel
    Region(Vec<R>),
    Clip(String),
    Paste,
    /// is this file still there? (`Menu::looked`)
    Look(String),
    /// the rest of the pages is made when nothing else is to do
    Step,
}

/// What the hand holds.
pub enum Hold {
    /// text of the search field (false) or of the name (true)
    Text(bool),
    /// pressed, not yet moved
    Press { key: Key, x: f32, y: f32, hero: Option<HeroAction> },
    /// the line between Recent and the favourites: where it was taken, and how wide Recent was
    Line { x: f32, rw: f32, was: f32 },
    /// a group pressed on its bar, not yet moved
    Rim { group: u32, x: f32, y: f32 },
    /// an empty place of a group pressed
    Blank(u32),
    Slider(Key),
    Bar(List, f32, f32),
    Tile(super::drag::Carry),
    App(super::drag::CarryApp),
    /// pressed on a letter, sliding over the others
    Scrub(usize),
}

pub struct Undo {
    favs: Vec<Fav>,
    dropped: Option<Recent>,
    moved: Option<(String, Cat, bool)>,
    which: u8,
    no: u64,
}

/// The files of a search, as far as they are here.
#[derive(Default)]
struct Files {
    no: u64,
    rows: std::collections::HashMap<usize, FileHit>,
    asked: std::collections::HashSet<usize>,
    total: usize,
    done: bool,
    fit: u8,
    note: &'static str,
}

struct Fly {
    icon: Icon,
    node: Node,
    size: f32,
    x: f32,
    y: f32,
    no: u64,
}

pub struct Menu {
    pub cx: Cx,
    pub look: Look,
    pub place: Place,
    pub at: (f32, f32),
    base: VisualCollection,
    _target: DesktopWindowTarget,
    behind: Option<CompositionBrush>,
    view_wnd: windows::Win32::Foundation::HWND,
    test_glass: Option<C>,
    pub s: Stage,
    /// in the panel's place, but it does not grow with it
    top: Node,
    pub pop: Popup,
    pub tip: Tip,
    fly: Option<Fly>,
    /// pictures on their way to the bar
    flying: u32,
    fly_kids: VisualCollection,

    pub data: Arc<Snapshot>,
    pub favs: Vec<Fav>,
    pub recent: Vec<RecItem>,
    fresh_data: bool,
    pub open: bool,
    /// the page of this group
    pub group: Option<u32>,
    pub view: View,
    under: View,
    /// how wide Recent stands, in units of the page (0: as it is made)
    pub split: f32,
    pub cats: bool,
    pub cat: Option<Cat>,
    pub choose: bool,
    add_to: Option<u32>,
    late: Vec<String>,
    undo: Option<Undo>,
    pub cur: Option<Key>,
    pub by: By,
    pub last_key: bool,
    pub hold: Option<Hold>,
    swallow: bool,
    pub mouse: (f32, f32),
    pub hover_grip: Option<(u32, bool)>,
    // search
    search: u64,
    /// the magnifier opened it: the search page is its first page
    pub seek: bool,
    /// the chosen filter
    pub kind: Kind,
    files: Files,
    is_late: bool,
    /// the open windows, as they were when the menu opened
    wins: Vec<WinInfo>,
    /// what stands above and under the files
    head: Vec<ResFace>,
    tail: Vec<ResFace>,
    /// the first file stands as the best hit among the others
    lead: bool,
    /// the letters of the text files are marked by
    said: String,
    turned_key: Instant,
    /// this row is to be chosen as soon as it is there
    want: Option<usize>,
    pow: bool,
    /// the small menu belongs to the text field
    pop_text: bool,
    pop_for: Option<Key>,
    // the pages' rows still to be made
    plan: Vec<(String, String)>,
    made: usize,
    steps: u8,
    count: u64,
    pub out: Vec<Out>,
    scrolling: bool,
    pub opened_at: Instant,
    /// when another page, list or group came last: the second click of a double click is not for it
    pub turned: Instant,
    /// the wheel over a slider, not yet a whole notch
    pub notch: f32,
    /// app IDs currently pinned on the taskbar dock (synced from the bar)
    pub bar_pins: Vec<String>,
    /// the taskbar's own settings, for the settings page (the bar tells them); its two sliders as settings
    pub bar_conf: super::BarConf,
    bar_sets: Vec<Set>,
    /// the chosen icon size, its row on the settings page, and which saying of it is up
    icon: u32,
    size_set: Set,
    size_said: u64,
}

/// The id of the icon size's row on the menu's own settings page.
const SIZE: &str = "iconsize";

/// Where its slider stands for a size.
fn size_at(step: u32) -> f32 {
    ICONS.iter().position(|s| *s == step).unwrap_or(2) as f32 / 7.0
}

pub fn clamp(v: f32, a: f32, b: f32) -> f32 {
    v.min(b).max(a)
}

impl Menu {
    pub fn new(dev: &'static Dev, look: Look, place: Place, target: DesktopWindowTarget, view_wnd: windows::Win32::Foundation::HWND, load: Load, wake: impl Fn() + Send + Sync + 'static, test_glass: Option<C>) -> Result<Menu> {
        let k = Kit::new(dev)?;
        super::text::sharp(&k);
        let ic = Icons::new(&k, load, wake);
        let z = sizes(&place);
        ic.scale.set(z.s);
        ic.set_light(!look.dark);
        let cx = Cx { t: Rc::new(Ton::new(&look)), z, k: k.clone(), ic };
        let root = k.group()?;
        target.SetRoot(&root)?;
        let base = root.Children()?;
        if let Some(c) = test_glass {
            let v = k.comp.CreateSpriteVisual()?;
            v.SetSize(v2(8000.0, 5000.0))?;
            v.SetBrush(&k.comp.CreateColorBrushWithColor(color(c))?)?;
            base.InsertAtTop(&v)?;
        }
        let behind = if look.blur { behind(&cx, view_wnd, test_glass).ok() } else { None };
        // without a blurred screen behind it the glass would be a window to the sharp one
        let mut cx = cx;
        if behind.is_none() && look.blur {
            cx.t = Rc::new(Ton::new(&Look { blur: false, ..look }));
        }
        k.liquid.set(cx.t.liquid);
        let s = Stage::new(&cx, behind.as_ref(), &base)?;
        let (top, tk) = Node::group(&k)?;
        base.InsertAtTop(&top.v)?;
        let pop = Popup::new(&cx, &tk)?;
        let tip = Tip::new(&cx, &tk)?;
        let fk = k.group()?;
        tk.InsertAtTop(&fk)?;
        let mut m = Menu {
            cx,
            look,
            place,
            at: (0.0, 0.0),
            base,
            _target: target,
            behind,
            view_wnd,
            test_glass,
            s,
            top,
            pop,
            tip,
            fly: None,
            flying: 0,
            fly_kids: fk.Children()?,
            data: Arc::new(Snapshot::default()),
            favs: vec![],
            recent: vec![],
            fresh_data: false,
            open: false,
            group: None,
            view: View::Home,
            under: View::Home,
            split: 0.0,
            cats: false,
            cat: None,
            choose: false,
            add_to: None,
            late: vec![],
            undo: None,
            cur: None,
            by: By::None,
            last_key: false,
            hold: None,
            swallow: false,
            mouse: (-1.0, -1.0),
            hover_grip: None,
            search: 0,
            seek: false,
            kind: Kind::All,
            files: Files::default(),
            is_late: false,
            wins: vec![],
            head: vec![],
            tail: vec![],
            lead: false,
            said: String::new(),
            turned_key: Instant::now(),
            want: None,
            pow: false,
            pop_text: false,
            pop_for: None,
            plan: vec![],
            made: 0,
            steps: 0,
            count: 0,
            out: vec![],
            scrolling: false,
            opened_at: Instant::now(),
            turned: Instant::now(),
            notch: 0.0,
            bar_pins: vec![],
            bar_conf: super::BarConf::default(),
            bar_sets: vec![],
            icon: ICON,
            size_set: Set { id: SIZE, name: "Icon size", words: "start menu zoom اندازه آیکون", ctl: Ctl::Slider(size_at(ICON)) },
            size_said: 0,
        };
        m.stand(place);
        m.s.home.p.show(&m.cx, true);
        m.low();
        Ok(m)
    }
    pub fn set_bar_pins(&mut self, pins: Vec<String>) {
        self.bar_pins = pins;
    }
    pub fn set_bar_conf(&mut self, c: super::BarConf) {
        self.bar_conf = c;
        self.bar_sets = super::setview::BAR_SLIDERS.iter().map(|(id, nm)| super::setview::bar_set(id, nm, &c)).collect();
        let cx = self.cx.clone();
        self.s.set.bar(&cx, &c);
    }
    pub fn is_bar_pinned(&self, id: &str) -> bool {
        self.bar_pins.iter().any(|p| p == id)
    }

    /// Everything again: another scale, another size, a new graphics device, the blur switched on or off.
    fn rebuild(&mut self) -> Result<()> {
        let k = self.cx.k.clone();
        k.motion.set(false);
        self.cx.ic.clear();
        self.cx.z = sizes(&self.place);
        self.cx.z.icons(self.icon);
        self.cx.z.split(self.split * self.cx.z.s);
        self.cx.ic.scale.set(self.cx.z.s);
        // (the look first: liquid glass has another brush)
        self.cx.t = Rc::new(Ton::new(&self.look));
        self.behind = if self.look.blur { behind(&self.cx, self.view_wnd, self.test_glass).ok() } else { None };
        self.cx.t = Rc::new(Ton::new(&Look { blur: self.behind.is_some(), ..self.look }));
        k.liquid.set(self.cx.t.liquid);
        self.s.panel.root.off();
        self.top.off();
        self.s = Stage::new(&self.cx, self.behind.as_ref(), &self.base)?;
        let (top, tk) = Node::group(&k)?;
        self.base.InsertAtTop(&top.v)?;
        self.top = top;
        self.pop = Popup::new(&self.cx, &tk)?;
        self.tip = Tip::new(&self.cx, &tk)?;
        let fk = k.group()?;
        tk.InsertAtTop(&fk)?;
        self.fly_kids = fk.Children()?;
        self.fly = None;
        (self.cur, self.hold, self.hover_grip) = (None, None, None);
        self.stand(self.place);
        self.s.home.p.show(&self.cx, true);
        self.low();
        self.fill_first();
        self.start_rest();
        Ok(())
    }

    /// The edge of the monitor the bar is at: as `work` says, else the one nearest to the Start button.
    fn edge(&self) -> Edge {
        let (m, w, s) = (self.place.mon, self.place.work, self.place.start);
        let taken = [(w.left - m.left, Edge::Left), (m.right - w.right, Edge::Right), (w.top - m.top, Edge::Top), (m.bottom - w.bottom, Edge::Bottom)];
        if let Some((_, e)) = taken.into_iter().filter(|t| t.0 > 0).max_by_key(|t| t.0) {
            return e;
        }
        let far = [(m.bottom - s.bottom, Edge::Bottom), (s.top - m.top, Edge::Top), (s.left - m.left, Edge::Left), (m.right - s.right, Edge::Right)];
        far.into_iter().min_by_key(|t| t.0).map(|t| t.1).unwrap_or(Edge::Bottom)
    }
    /// How far the closed panel is moved towards the bar.
    fn away(&self) -> (f32, f32) {
        let d = self.cx.z.p(16.0);
        match self.edge() {
            Edge::Bottom => (0.0, d),
            Edge::Top => (0.0, -d),
            Edge::Left => (-d, 0.0),
            Edge::Right => (d, 0.0),
        }
    }
    /// Where the panel stands on the monitor: at the Start button, 10 units from the bar, 12 from the sides.
    fn stand(&mut self, at: Place) {
        self.place = at;
        let z = self.cx.z;
        let (l, r) = ((at.work.left - at.mon.left) as f32, (at.work.right - at.mon.left) as f32);
        let (t, b) = ((at.work.top - at.mon.top) as f32, (at.work.bottom - at.mon.top) as f32);
        let mx = (at.start.left + at.start.right) as f32 / 2.0 - at.mon.left as f32;
        let my = (at.start.top + at.start.bottom) as f32 / 2.0 - at.mon.top as f32;
        let (gap, side) = (z.p(10.0), z.p(12.0));
        let x0 = clamp(mx - z.w / 2.0, l + side, r - z.w - side).round();
        let y0 = clamp(my - z.h / 2.0, t + side, b - z.h - side).round();
        let edge = self.edge();
        let (x, y) = match edge {
            Edge::Bottom => (x0, b - gap - z.h),
            Edge::Top => (x0, t + gap),
            Edge::Left => (l + gap, y0),
            Edge::Right => (r - gap - z.w, y0),
        };
        self.at = (x, y);
        let (ox, oy) = (clamp(mx - x, 0.0, z.w), clamp(my - y, 0.0, z.h));
        let (ox, oy) = match edge {
            Edge::Bottom => (ox, z.h),
            Edge::Top => (ox, 0.0),
            Edge::Left => (0.0, oy),
            Edge::Right => (z.w, oy),
        };
        self.s.panel.grow_from(&self.cx, ox, oy);
        let (dx, dy) = if self.open { (0.0, 0.0) } else { self.away() };
        let k = &self.cx.k;
        self.s.panel.root.at(k, x + dx, y + dy);
        self.top.at(k, x, y);
    }
    /// As it is before it opens.
    fn low(&mut self) {
        self.s.panel.low(&self.cx);
        let (dx, dy) = self.away();
        self.s.panel.root.at(&self.cx.k, self.at.0 + dx, self.at.1 + dy);
        let cx = self.cx.clone();
        self.s.search.rise.low(&cx);
        self.s.home.rises().into_iter().for_each(|r| r.low(&cx));
    }

    // ---- data

    pub fn news(&mut self, n: News) {
        match n {
            News::Data(d) => {
                let old = std::mem::replace(&mut self.data, d);
                self.fresh_data = true;
                let first = old.apps.is_empty();
                let apps = old.apps != self.data.apps;
                if !self.open || first {
                    if self.favs != self.data.favs || first {
                        self.favs = self.data.favs.clone();
                    }
                    self.cats = self.data.all_cats;
                    self.apply_icons(icon_step(self.data.icon as u64));
                    self.split_to(self.data.split * self.cx.z.s);
                }
                self.fill_first();
                if apps {
                    self.start_rest();
                } else {
                    let (cx, d) = (self.cx.clone(), self.data.clone());
                    let _ = self.s.set.fill(&cx, &d, &self.size_set);
                    self.s.set.bar(&cx, &self.bar_conf);
                    if self.view == View::Rec {
                        let _ = self.s.rec.fill(&cx, &self.recent);
                    }
                }
                if self.open {
                    match self.view {
                        View::Res => self.results(),
                        v => {
                            self.whole(v);
                        }
                    }
                    self.after_change();
                }
            }
            News::Files(p) => self.files_came(p),
            News::Failed { act, why } => {
                if let Act::OpenFile(p) = &act {
                    let key = format!("f:{p}");
                    if self.open {
                        self.missing(&key);
                    }
                    return;
                }
                if self.open {
                    let z = self.cx.z;
                    let cx = self.cx.clone();
                    let (lo, hi) = self.sides();
                    // on the settings page it stands at what was refused
                    let at = match &act {
                        Act::Switch { id, .. } | Act::Slider { id, .. } if self.view == View::Set => self.item(&Key::Set(*id)).map(|i| (i.r.cx(), i.r.y - z.p(6.0))),
                        _ => None,
                    };
                    let (x, y) = at.unwrap_or((z.w / 2.0, z.h - z.ft - z.p(8.0)));
                    self.tip.show(&cx, &why, x, y, lo, hi);
                    self.later(3.0, |m| {
                        let cx = m.cx.clone();
                        m.tip.hide(&cx)
                    });
                }
            }
        }
    }
    /// Local times and names of the recent items.
    fn read_recent(&mut self) {
        let (now, off) = (when::now(), when::offset());
        let list = |r: &Recent| {
            let (w, day) = when::say(r.when, now, off);
            let key = match &r.kind {
                RecentKind::App(id) => format!("a:{id}"),
                RecentKind::File { path, .. } => format!("f:{path}"),
            };
            RecItem { key, r: r.clone(), when: w, day }
        };
        self.recent = self.data.recent.iter().map(list).collect();
    }
    /// Everything inside the menu at another icon size; what is there glides to it.
    fn apply_icons(&mut self, step: u32) {
        self.icon = step;
        self.size_set.ctl = Ctl::Slider(size_at(step));
        if step == self.cx.z.step {
            return;
        }
        self.cx.z.icons(step);
        self.cx.z.split(self.split * self.cx.z.s);
        let (cx, d) = (self.cx.clone(), self.data.clone());
        self.s.home.stand(&cx);
        self.undo_buttons();
        self.draw_favs(None);
        self.draw_recent();
        self.s.all.resize(&cx);
        if self.s.all.narrow {
            self.narrow();
        }
        if self.steps >= 2 {
            let _ = self.s.all.categories(&cx, &d, &self.late);
        }
        if self.steps >= 4 {
            let _ = self.s.rec.fill(&cx, &self.recent);
        }
        self.s.set.put(&cx, SIZE, self.size_set.ctl, &d);
    }
    /// The person chose a size: what is under the pointer stays in view, a small label says it, the file keeps it.
    pub fn set_icons(&mut self, step: u32) {
        if step != self.cx.z.step {
            self.hide_pop();
            let held = self.hit(self.mouse.0, self.mouse.1).filter(|i| i.list.is_some()).map(|i| (i.key, i.r.y));
            self.apply_icons(step);
            if let Some((key, y)) = held
                && let Some(i) = self.item(&key)
                && let Some(l) = i.list
            {
                self.scroll_by(l, i.r.y - y);
            }
            self.after_change();
            Arc::make_mut(&mut self.data).icon = step;
            self.out.push(Out::Act(Act::IconSize(step)));
        }
        // (its own line on the settings page says it)
        if self.view != View::Set {
            self.say_size();
        }
    }
    /// `by` steps larger or smaller.
    pub fn size_by(&mut self, by: i32) {
        let at = ICONS.iter().position(|s| *s == self.icon).unwrap_or(2) as i32;
        self.set_icons(ICONS[(at + by).clamp(0, ICONS.len() as i32 - 1) as usize]);
    }
    fn say_size(&mut self) {
        let (cx, z) = (self.cx.clone(), self.cx.z);
        let (lo, hi) = self.sides();
        self.tip.show(&cx, &format!("Icon size {} px", self.icon), z.w / 2.0, z.h - z.ft - z.p(8.0), lo, hi);
        self.size_said += 1;
        let no = self.size_said;
        self.later(1.1, move |m| {
            if m.size_said == no {
                let cx = m.cx.clone();
                m.tip.hide(&cx)
            }
        });
    }
    /// Recent gets this many pixels (0: as it is made), the favourites the rest.
    pub fn split_to(&mut self, rw: f32) {
        let old = (self.cx.z.rw, self.cx.z.cols);
        self.cx.z.split(rw);
        self.split = if rw > 0.0 { self.cx.z.rw / self.cx.z.s } else { 0.0 };
        if old == (self.cx.z.rw, self.cx.z.cols) {
            return;
        }
        let cx = self.cx.clone();
        self.s.home.stand(&cx);
        self.undo_buttons();
        self.draw_favs(None);
        self.after_change();
    }
    /// The first page.
    fn fill_first(&mut self) {
        self.read_recent();
        self.draw_favs(None);
        self.draw_recent();
        let mut l: Vec<String> = vec![];
        for a in &self.data.apps {
            let x = letter_of(&a.app.name);
            if !l.contains(&x) {
                l.push(x);
            }
        }
        l.sort_by(|a, b| {
            let r = |s: &str| (match s.as_bytes().first() { Some(b'#') => 0, Some(b'A'..=b'Z') => 1, _ => 2 }, s.to_string());
            r(a).cmp(&r(b))
        });
        let cx = self.cx.clone();
        let _ = self.s.foot.set_letters(&cx, &l);
    }
    /// The other pages are made in small steps.
    fn start_rest(&mut self) {
        let (cx, d) = (self.cx.clone(), self.data.clone());
        self.plan = self.s.all.plan(&cx, &d);
        self.made = 0;
        self.steps = 0;
        self.out.push(Out::Step);
    }
    /// One step (some milliseconds). True: there is more.
    pub fn step(&mut self) -> bool {
        let (cx, d) = (self.cx.clone(), self.data.clone());
        let t0 = Instant::now();
        loop {
            match self.steps {
                0 => {
                    if self.made < self.plan.len() {
                        let (id, name) = self.plan[self.made].clone();
                        let _ = self.s.all.more(&cx, self.made, &id, &name);
                        self.made += 1;
                    } else {
                        self.steps = 1;
                        self.mark_favs();
                        if self.s.all.narrow {
                            self.narrow();
                        }
                    }
                }
                1 => {
                    let _ = self.s.all.categories(&cx, &d, &self.late);
                    self.steps = 2;
                }
                2 => {
                    let _ = self.s.set.fill(&cx, &d, &self.size_set);
                    self.s.set.bar(&cx, &self.bar_conf);
                    self.steps = 3;
                }
                3 => {
                    let _ = self.s.rec.fill(&cx, &self.recent);
                    self.steps = 4;
                }
                _ => return false,
            }
            if t0.elapsed().as_micros() > 4000 {
                return self.steps < 4;
            }
        }
    }
    /// A page is needed now: what is still missing of it is made at once.
    fn whole(&mut self, v: View) {
        let need = match v {
            View::All => 2,
            View::Set => 3,
            View::Rec => 4,
            _ => return,
        };
        while self.steps < need {
            if !self.step() {
                break;
            }
        }
    }

    pub fn name(&self, id: &str) -> String {
        name_of(&self.data, id)
    }
    pub fn inside_list(&self) -> Vec<Fav> {
        self.group.and_then(|g| favs::group(&self.favs, g)).map(|g| g.ids.iter().cloned().map(Fav::App).collect()).unwrap_or_default()
    }
    pub fn draw_favs(&mut self, drop_at: Option<(f32, f32)>) {
        let (cx, d) = (self.cx.clone(), self.data.clone());
        let name = |id: &str| name_of(&d, id);
        let list = self.favs.clone();
        let _ = self.s.home.grid(&cx, false, &list, &name, true, drop_at.filter(|_| self.group.is_none()), self.open);
        if let Some(g) = self.group {
            if favs::group(&self.favs, g).is_some() {
                let list = self.inside_list();
                let _ = self.s.home.grid(&cx, true, &list, &name, false, None, true);
            } else {
                self.close_group();
            }
        }
        self.mark_favs();
    }
    fn mark_favs(&mut self) {
        let (cx, choose) = (self.cx.clone(), self.choose);
        for r in self.s.all.rows.iter_mut().chain(&mut self.s.all.drows) {
            let f = favs::has(&self.favs, &r.id);
            if r.fav != f || choose {
                r.choose(&cx, choose, f);
            }
        }
    }
    fn draw_recent(&mut self) {
        let cx = self.cx.clone();
        let _ = self.s.home.recent(&cx, &self.recent, self.open);
        self.showall_look();
        if self.view == View::Rec {
            let _ = self.s.rec.fill(&cx, &self.recent);
        }
    }
    fn showall_look(&mut self) {
        let seen = self.recent.len() > self.cx.z.rows && !self.undo.as_ref().is_some_and(|u| u.which == 1);
        self.s.home.showall.root.go(&self.cx.k, P::O, seen as u8 as f32, ease(150.0));
    }
    /// The list was changed by hand: show it, tell the service.
    pub fn change_favs(&mut self, v: Vec<Fav>, drop_at: Option<(f32, f32)>) {
        if self.favs == v {
            self.draw_favs(drop_at);
            return;
        }
        self.favs = v;
        self.tell_favs();
        self.draw_favs(drop_at);
        self.after_change();
    }
    /// The service hears of it; what it sent before is out of date.
    pub fn tell_favs(&mut self) {
        Arc::make_mut(&mut self.data).favs = self.favs.clone();
        self.fresh_data = false;
        self.out.push(Out::Act(Act::Favs(self.favs.clone())));
    }
    /// Things moved: the light follows what it stands on, or goes when that is gone.
    pub fn after_change(&mut self) {
        let Some(k) = self.cur.clone() else { return };
        match self.items().into_iter().find(|i| i.key == k) {
            Some(i) => self.aim(&i, false),
            None => self.set_cur(None, By::None),
        }
    }

    // ---- undo

    pub fn keep(&mut self, which: u8, dropped: Option<Recent>, moved: Option<(String, Cat, bool)>) {
        self.count += 1;
        let no = self.count;
        self.undo = Some(Undo { favs: self.favs.clone(), dropped, moved, which, no });
        self.undo_buttons();
        self.later(7.0, move |m| {
            if m.undo.as_ref().is_some_and(|u| u.no == no) {
                m.undo = None;
                m.undo_buttons();
            }
        });
    }
    fn undo_buttons(&mut self) {
        let w = self.undo.as_ref().map(|u| u.which);
        let cx = self.cx.clone();
        undo_look(&cx, &mut self.s.home.undo[0], w == Some(0));
        undo_look(&cx, &mut self.s.home.undo[1], w == Some(1));
        undo_look(&cx, &mut self.s.all.undo, w == Some(2));
        self.showall_look();
        if matches!(self.cur, Some(Key::Undo(n)) if Some(n) != w) {
            self.set_cur(None, By::None);
        }
    }
    fn undo(&mut self) {
        let Some(u) = self.undo.take() else { return };
        self.undo_buttons();
        self.set_cur(None, By::None);
        if let Some(r) = u.dropped {
            let d = Arc::make_mut(&mut self.data);
            let at = d.recent.iter().position(|x| x.when < r.when).unwrap_or(d.recent.len());
            d.recent.insert(at, r.clone());
            self.out.push(Out::Act(Act::KeepRecent(r)));
            self.read_recent();
            self.draw_recent();
        }
        if let Some((id, cat, hand)) = u.moved {
            self.put_cat(&id, cat, hand);
            self.out.push(Out::Act(Act::UnmoveCat { id, before: hand.then_some(cat) }));
        }
        self.change_favs(u.favs, None);
    }

    // ---- jobs

    pub fn later(&mut self, secs: f32, f: impl FnOnce(&mut Menu) + 'static) {
        self.cx.k.later(secs, move || super::win::with(f));
    }

    // ---- open and close

    pub fn open(&mut self, at: Place, key: bool) {
        self.come(at, key, false);
    }
    pub fn open_search(&mut self, at: Place, key: bool) {
        self.come(at, key, true);
    }
    /// The settings page, from the bar: the menu opens on it, or turns to it.
    pub fn open_settings(&mut self, at: Place, tab: Option<usize>) {
        if !self.open {
            self.come(at, false, false);
        }
        self.go(View::Set, false, None);
        if let Some(t) = tab {
            let cx = self.cx.clone();
            self.s.set.turn(&cx, t);
        }
    }
    /// It is open: the search page takes the place of what is there.
    pub fn go_seek(&mut self) {
        if !self.open || self.seek {
            return;
        }
        self.seek = true;
        self.go_res();
    }
    fn go_res(&mut self) {
        if self.group.is_some() {
            self.close_group();
        }
        self.under = View::Home;
        self.set_view(View::Res);
        self.typed();
    }
    fn come(&mut self, at: Place, key: bool, seek: bool) {
        if self.open {
            return;
        }
        self.opened_at = Instant::now();
        let k = self.cx.k.clone();
        let old = (self.place, sizes(&self.place));
        self.place = at;
        if k.lost.get() || old.1 != sizes(&at) || old.0.scale != at.scale {
            k.lost.set(false);
            let _ = self.rebuild();
        }
        // it was closing: it turns round where it is; else it starts from below
        // (only at the same button: at another bar's it starts anew there)
        let turning = self.s.panel.cont.to(P::O) == 0.0 && self.s.panel.cont.now(P::O) > 0.0 && old.0.mon == at.mon && old.0.start == at.start;
        if !turning {
            k.motion.set(false);
            self.reset();
            self.read_times();
        }
        self.open = true;
        self.wins = rtbcore::winlist::windows();
        self.seek = seek;
        if seek {
            // the page is there from the first frame
            let m = k.motion.replace(false);
            self.go_res();
            self.tidy();
            k.motion.set(m);
        }
        self.stand_keep(at, turning);
        k.motion.set(self.look.motion);
        self.last_key = key;
        self.by = By::None;
        // (Windows reports a resting pointer as a move when the window appears under it)
        self.mouse = (f32::NAN, f32::NAN);
        let cx = self.cx.clone();
        self.s.panel.up(&cx, self.at.0, self.at.1);
        self.s.search.rise.up(&cx);
        self.s.home.rises().into_iter().for_each(|r| r.up(&cx));
        self.s.search.edit.focus = true;
        self.sync();
        self.out.push(Out::Region(vec![R::new(0.0, 0.0, cx.z.w, cx.z.h)]));
        self.out.push(Out::Show);
        self.out.push(Out::Tell(Tell::Opened));
    }
    fn stand_keep(&mut self, at: Place, turning: bool) {
        if turning {
            self.place = at;
        } else {
            let open = std::mem::replace(&mut self.open, false);
            self.stand(at);
            self.open = open;
        }
    }
    /// The small words "8 min ago" are as old as the last time the menu was open.
    fn read_times(&mut self) {
        self.read_recent();
        let cx = self.cx.clone();
        let _ = self.s.home.recent(&cx, &self.recent, false);
        self.s.home.rises().into_iter().for_each(|r| r.low(&cx));
        self.showall_look();
    }
    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        if self.group.is_some() {
            self.commit_name();
        }
        self.stop_hold();
        self.open = false;
        let cx = self.cx.clone();
        self.hide_pop();
        self.hide_tip();
        self.set_cur(None, By::None);
        self.s.search.edit.focus = false;
        self.s.home.name.focus = false;
        self.sync();
        let (dx, dy) = self.away();
        self.s.panel.down(&cx, self.at.0 + dx, self.at.1 + dy);
        self.s.search.rise.down(&cx);
        self.s.home.rises().into_iter().for_each(|r| r.down(&cx));
        self.out.push(Out::Hide);
        self.out.push(Out::Tell(Tell::Closed));
        self.later(if self.look.motion { 0.15 } else { 0.0 }, |m| {
            if !m.open {
                m.cx.k.motion.set(false);
                m.reset();
                m.low();
                if m.fly.is_none() && m.flying == 0 {
                    m.out.push(Out::Gone);
                }
            }
        });
    }
    /// The first page, the empty field, nothing chosen.
    fn reset(&mut self) {
        let cx = self.cx.clone();
        self.s.search.edit.set(&cx, "");
        self.s.search.busy(&cx, false);
        self.search += 1;
        (self.seek, self.kind, self.want) = (false, Kind::All, None);
        self.files = Files::default();
        self.cx.ic.forget_files();
        if self.group.take().is_some() {
            self.s.home.opened(&cx, false, None);
        }
        if self.choose {
            self.choose = false;
            self.narrow();
            self.s.search.words(&cx, false);
            self.s.all.choosing(&cx, false);
            self.mark_favs();
        }
        (self.add_to, self.cat, self.hover_grip) = (None, None, None);
        self.set_view(View::Home);
        self.under = View::Home;
        self.s.home.fav.to(&cx.k, 0.0, How::Now);
        self.undo = None;
        self.undo_buttons();
        if self.favs != self.data.favs && !self.open && self.fresh_data {
            self.favs = self.data.favs.clone();
            self.draw_favs(None);
        }
        self.tidy();
        self.sync();
    }
    /// Pages that are gone are not drawn any more.
    fn tidy(&mut self) {
        let s = &self.s;
        for (p, v) in [(&s.home.p, View::Home), (&s.all.p, View::All), (&s.rec.p, View::Rec), (&s.set.p, View::Set), (&s.res.p, View::Res)] {
            p.n.show(self.view == v);
        }
        s.all.rest(self.pane());
    }

    /// Another look: only the colours change, and they glide.
    pub fn set_look(&mut self, l: Look) {
        let old = std::mem::replace(&mut self.look, l);
        if self.open {
            self.cx.k.motion.set(l.motion);
        }
        self.cx.ic.set_light(!l.dark);
        if old.blur != l.blur || old.liquid != l.liquid {
            let open = self.open;
            let _ = self.rebuild();
            if open {
                self.show_all_again();
            }
            return;
        }
        if old.dark != l.dark || old.accent != l.accent {
            self.cx.t = Rc::new(Ton::new(&Look { blur: self.behind.is_some(), ..l }));
            let cx = self.cx.clone();
            self.s.tint(&cx, 300.0);
            self.pop.tint(&cx, 300.0);
            self.tip.tint(&cx, 300.0);
            self.foot_look();
            if self.view == View::Res {
                // (their two colours are in the picture: the old one fades into the new one)
                let _ = self.s.res.new_titles(&cx);
                self.results();
            }
            let c = self.light_color();
            self.s.panel.light.color(&cx.k, c, 300.0);
        }
    }
    /// After everything was made again while the menu was open.
    fn show_all_again(&mut self) {
        self.open = true;
        self.group = None;
        let cx = self.cx.clone();
        self.stand(self.place);
        self.s.panel.up(&cx, self.at.0, self.at.1);
        self.s.search.rise.up(&cx);
        self.s.home.rises().into_iter().for_each(|r| r.up(&cx));
        let v = if self.view == View::Res { View::Home } else { self.view };
        self.whole(v);
        self.view = View::Home;
        self.set_view(v);
        self.s.search.edit.focus = true;
        self.cx.k.motion.set(self.look.motion);
        self.sync();
    }

    // ---- pages

    fn pane(&self) -> usize {
        if !self.cats { 0 } else if self.cat.is_some() { 2 } else { 1 }
    }
    pub fn set_view(&mut self, v: View) {
        self.turned = Instant::now();
        self.whole(v);
        self.view = v;
        let cx = self.cx.clone();
        self.s.home.p.show(&cx, v == View::Home);
        self.s.all.p.show(&cx, v == View::All);
        self.s.rec.p.show(&cx, v == View::Rec);
        self.s.set.p.show(&cx, v == View::Set);
        self.s.res.p.show(&cx, v == View::Res);
        self.hide_tip();
        self.foot_look();
        if cx.k.motion.get() {
            self.later(0.2, |m| m.tidy());
        }
    }
    fn foot_look(&mut self) {
        let cx = self.cx.clone();
        let az = self.view == View::All && !self.cats;
        self.s.foot.buttons(&cx, self.view == View::All, self.view == View::Set, self.pow);
        let now = self.now_letter();
        self.s.foot.stand(&cx, now, az);
    }
    /// The letter whose apps stand at the top of the list.
    fn now_letter(&self) -> Option<usize> {
        let a = &self.s.all;
        let y = a.list.y.to + self.cx.z.p(34.0);
        let i = a.secs.iter().rposition(|s| s.y <= y).unwrap_or(0);
        (!a.secs.is_empty() && !a.narrow).then_some(i)
    }

    pub fn go(&mut self, v: View, choose: bool, az: Option<bool>) {
        self.seek = false;
        self.clear_q();
        if self.group.is_some() {
            self.close_group();
        }
        let cx = self.cx.clone();
        if !choose {
            self.add_to = None;
        }
        let to = v != self.view;
        if self.choose != choose {
            self.choose = choose;
            self.whole(View::All);
            self.s.search.words(&cx, choose);
            self.s.all.choosing(&cx, choose);
            self.mark_favs();
        }
        self.cat = None;
        self.under = v;
        if v == View::All {
            let cats = if choose { false } else { az.map(|a| !a).unwrap_or(self.data.all_cats) };
            self.set_cats(cats);
            if to {
                self.s.all.list.to(&cx.k, 0.0, How::Now);
            }
        }
        self.set_view(v);
        if to {
            self.set_cur(None, By::None);
        }
        if v == View::Set && to {
            self.s.set.list.to(&cx.k, 0.0, How::Now);
            self.out.push(Out::Act(Act::Facts));
        }
        if v == View::Rec {
            let _ = self.s.rec.fill(&cx, &self.recent);
            self.s.rec.list.to(&cx.k, 0.0, How::Now);
        }
        if self.last_key && to {
            let first = match v {
                View::All => self.items().into_iter().find(|i| matches!(i.key, Key::App(_) | Key::CPlace(..))),
                View::Set => self.items().into_iter().find(|i| matches!(i.key, Key::Set(_))),
                View::Rec => self.items().into_iter().find(|i| matches!(i.key, Key::RecAll(_))),
                _ => None,
            };
            if let Some(i) = first {
                self.set_cur(Some(i.key), By::Keys);
            }
        }
        self.sync();
    }
    /// A to Z (false) or the categories.
    fn set_cats(&mut self, cats: bool) {
        self.turned = Instant::now();
        self.cats = cats;
        if !cats {
            self.cat = None;
        }
        self.set_cur(None, By::None);
        let (cx, p) = (self.cx.clone(), self.pane());
        let out_of = self.cat.and_then(|c| self.card_mid(c));
        self.s.all.pane(&cx, p, out_of);
        let title = if self.choose {
            match self.add_to.and_then(|g| favs::group(&self.favs, g)) {
                Some(g) => format!("Add to {}", g.name),
                None => "Choose favourites".into(),
            }
        } else if let Some(c) = self.cat {
            CATS.iter().find(|x| x.0 == c).map(|x| x.2).unwrap_or("").to_string()
        } else {
            "All apps".into()
        };
        self.s.all.back.say(&cx, &title, &BACK);
        self.foot_look();
        self.later(0.2, |m| m.tidy());
    }
    fn card_mid(&self, c: Cat) -> Option<(f32, f32)> {
        self.s.all.cards.iter().find(|x| x.cat == c).map(|x| (x.x + x.plate.w / 2.0, x.y + All::card_h(&self.cx) / 2.0))
    }
    pub fn open_cat(&mut self, c: Cat) {
        let (cx, d) = (self.cx.clone(), self.data.clone());
        self.cat = Some(c);
        let _ = self.s.all.detail(&cx, &d, c);
        self.mark_favs();
        self.s.all.det.to(&cx.k, 0.0, How::Now);
        self.set_cats(true);
        if self.last_key {
            self.first_of(|k| matches!(k, Key::Det(_)));
        }
    }
    pub fn close_cat(&mut self) {
        let c = self.cat;
        // it shrinks back into its card
        let (cx, out) = (self.cx.clone(), c.and_then(|c| self.card_mid(c)));
        self.cat = None;
        self.set_cats(true);
        self.s.all.pane(&cx, 1, out);
        if let (true, Some(c)) = (self.last_key, c) {
            self.set_cur(Some(Key::CName(c)), By::Keys);
        }
    }
    fn first_of(&mut self, f: impl Fn(&Key) -> bool) {
        if let Some(i) = self.items().into_iter().find(|i| f(&i.key)) {
            self.key_to(&i);
        }
    }
    fn jump(&mut self, i: usize) {
        if self.s.all.narrow {
            self.clear_q();
        }
        let was = self.view == View::All && !self.cats;
        if self.view != View::All {
            self.go(View::All, false, Some(true));
        } else if self.cats {
            self.set_cats(false);
        }
        let cx = self.cx.clone();
        let Some(y) = self.s.all.secs.get(i).map(|s| s.y) else { return };
        self.s.all.list.to(&cx.k, y, if was { bez(280.0, 0.2, 0.9, 0.3, 1.0) } else { How::Now });
        self.s.foot.stand(&cx, Some(i), true);
        self.s.all.pop(&cx, i);
        if self.last_key {
            let first = self.s.all.secs[i].first;
            if let Some(id) = self.s.all.rows.get(first).map(|r| r.id.clone()) {
                self.set_cur(Some(Key::App(id)), By::Keys);
            }
        } else {
            self.after_change();
        }
    }

    // ---- a group's page

    pub fn open_group(&mut self, g: u32, rename: bool) {
        let Some(name) = favs::group(&self.favs, g).map(|g| g.name.clone()) else { return };
        let cx = self.cx.clone();
        self.turned = Instant::now();
        self.group = Some(g);
        self.s.home.name.set(&cx, &name);
        let key = format!("g:{g}");
        let sc = self.s.home.fav.y.to;
        let mid = self.s.home.tiles.iter().find(|t| t.key == key).map(|t| (t.x + t.w / 2.0, t.y + t.h / 2.0 - sc));
        self.set_cur(None, By::None);
        let k = cx.k.clone();
        let m = k.motion.replace(false);
        self.s.home.grp.to(&k, 0.0, How::Now);
        // the tiles are there at once: the whole page opens out of the plate
        self.draw_favs(None);
        k.motion.set(m);
        self.s.home.opened(&cx, true, mid);
        if rename {
            self.focus_name(true);
            self.s.home.name.all(&cx);
        } else if self.last_key {
            self.first_of(|k| matches!(k, Key::Inside(_)));
        }
    }
    pub fn close_group(&mut self) {
        let Some(g) = self.group else { return };
        self.commit_name();
        let cx = self.cx.clone();
        self.turned = Instant::now();
        self.group = None;
        self.s.home.opened(&cx, false, None);
        self.set_cur(None, By::None);
        self.focus_name(false);
        if self.last_key
            && let Some(f) = favs::group(&self.favs, g)
        {
            let k = if favs::is_small(f.size) { Key::Tile(format!("g:{g}")) } else { Key::Name(g) };
            self.set_cur(Some(k), By::Keys);
        }
    }
    pub fn commit_name(&mut self) {
        let Some(g) = self.group else { return };
        let v = favs::rename(&self.favs, g, self.s.home.name.text());
        if v != self.favs {
            self.change_favs(v, None);
        }
        let now = favs::group(&self.favs, g).map(|g| g.name.clone()).unwrap_or_default();
        if self.s.home.name.text() != now {
            let cx = self.cx.clone();
            self.s.home.name.set(&cx, &now);
        }
    }
    /// Letters go to the name of the group (true) or to the search field.
    pub fn focus_name(&mut self, on: bool) {
        let cx = self.cx.clone();
        if self.s.home.name.focus && !on {
            self.commit_name();
        }
        self.s.home.name.focus = on;
        self.s.search.edit.focus = !on && self.open;
        self.s.home.name.show(&cx);
        self.s.home.name_look(&cx, false);
        self.sync();
    }

    // ---- where things are

    fn list(&self, l: List) -> (&Scroll, R) {
        let (h, z) = (&self.s.home, &self.cx.z);
        let page = |w: f32| R::new(z.bx, z.by + z.hd, w, z.gh);
        let favs = R::new(z.bx + z.fx, z.by + z.hd, z.gw(), z.gh);
        match l {
            List::Fav => (&h.fav, favs),
            List::Grp => (&h.grp, favs),
            List::All => (&self.s.all.list, page(z.bw)),
            List::Det => (&self.s.all.det, page(z.bw)),
            List::Rec => (&self.s.rec.list, page(z.bw)),
            List::Set => (&self.s.set.list, page(z.bw)),
            List::Res => {
                let d = z.p(respage::HEAD);
                (&self.s.res.list, R::new(z.bx, z.by + d, z.bw, z.bh - d))
            }
        }
    }
    pub fn scroll_mut(&mut self, l: List) -> &mut Scroll {
        match l {
            List::Fav => &mut self.s.home.fav,
            List::Grp => &mut self.s.home.grp,
            List::All => &mut self.s.all.list,
            List::Det => &mut self.s.all.det,
            List::Rec => &mut self.s.rec.list,
            List::Set => &mut self.s.set.list,
            List::Res => &mut self.s.res.list,
        }
    }
    /// The list's window in the panel.
    pub fn window(&self, l: List) -> R {
        self.list(l).1
    }
    /// The list that is seen now, if it has one.
    pub fn list_now(&self) -> Option<List> {
        Some(match self.view {
            View::Home => if self.group.is_some() { List::Grp } else { List::Fav },
            View::All => match self.pane() {
                0 => List::All,
                2 => List::Det,
                _ => return None,
            },
            View::Rec => List::Rec,
            View::Res => List::Res,
            View::Set => List::Set,
        })
    }

    /// Everything the light can stand on now, in the page's order.
    pub fn items(&self) -> Vec<It> {
        let (z, s) = (&self.cx.z, &self.s);
        let mut v: Vec<It> = Vec::with_capacity(64);
        let mut add = |key: Key, r: R, list: Option<List>, g: u8, b: u8, tab: u8| v.push(It { key, r, list, g, b, tab });
        let btn = |b: &Btn| R::new(z.bx + b.x, z.by + b.y, b.w, b.h);
        let undo = self.undo.as_ref().map(|u| u.which);
        let off = |l: List| {
            let (sc, r) = self.list(l);
            (r.x, r.y - sc.y.to)
        };
        if !s.search.edit.text().is_empty() {
            let c = &s.search.clear;
            add(Key::Clear, R::new(c.x, c.y, c.side, c.side), None, 1, 0, 99);
        }
        match self.view {
            View::Home => {
                let h = &s.home;
                for r in &h.rows {
                    add(Key::Rec(r.key.clone()), R::new(z.bx, z.by + z.hd + r.y, z.rw, z.fr), None, 6, 3, 0);
                }
                if undo == Some(1) {
                    add(Key::Undo(1), btn(&h.undo[1]), None, 3, 0, 10);
                } else if self.recent.len() > self.cx.z.rows {
                    add(Key::ShowAll, btn(&h.showall), None, 7, 0, 10);
                }
                if self.group.is_none() {
                    let (ox, oy) = off(List::Fav);
                    let l = Some(List::Fav);
                    for t in &h.tiles {
                        let r = R::new(ox + t.x, oy + t.y, t.w, t.h);
                        match &t.plate {
                            Some(p) if !p.grid.small => {
                                let g = t.key[2..].parse().unwrap_or(0);
                                for x in &p.places {
                                    add(Key::Place(g, x.what.key().into()), R::new(r.x + p.x + x.x, r.y + p.y + x.y, x.w, x.h), l, 2, 1, 1);
                                }
                                let y = r.y + z.gname_y(r.h) - z.p(3.0);
                                add(Key::Name(g), R::new(r.x + z.p(4.0), y, r.w - 2.0 * z.p(4.0), r.b() - y), l, 2, 1, 1);
                            }
                            _ => add(Key::Tile(t.key.clone()), r, l, 2, 1, 1),
                        }
                    }
                    let a = &h.add;
                    if undo == Some(0) {
                        add(Key::Undo(0), btn(&h.undo[0]), None, 3, 0, 10);
                    }
                    add(Key::Add, R::new(z.bx + a.x, z.by + a.y, a.side, a.side), None, 4, 0, 10);
                } else {
                    let b = btn(&h.back);
                    add(Key::Back, R::new(b.x + z.fx, b.y, b.w, b.h), None, 5, 0, 10);
                    let (ox, oy) = off(List::Grp);
                    for t in &h.inside {
                        add(Key::Inside(t.key[2..].into()), R::new(ox + t.x, oy + t.y, t.w, t.h), Some(List::Grp), 2, 2, 1);
                    }
                    if undo == Some(0) {
                        add(Key::Undo(0), btn(&h.undo[0]), None, 3, 0, 10);
                    }
                }
            }
            View::All => {
                let a = &s.all;
                add(Key::Back, btn(&a.back), None, 8, 0, 10);
                if self.choose {
                    add(Key::Done, btn(&a.done), None, 8, 0, 10);
                } else {
                    let w = z.p(204.0) / 2.0;
                    for i in 0..2 {
                        add(Key::Seg(i), R::new(z.bx + a.sx + w * i as f32, z.by + a.sy, w, z.p(32.0)), None, 8, 0, 10);
                    }
                }
                if undo == Some(2) {
                    add(Key::Undo(2), btn(&a.undo), None, 3, 0, 10);
                }
                match self.pane() {
                    0 => {
                        let (ox, oy) = off(List::All);
                        for r in a.rows.iter().filter(|r| !r.out) {
                            add(Key::App(r.id.clone()), R::new(ox + r.x, oy + r.y, r.w, z.ar), Some(List::All), 9, 4, 2);
                        }
                    }
                    1 => {
                        let (ox, oy) = (z.bx, z.by + z.hd);
                        let ch = All::card_h(&self.cx);
                        for c in &a.cards {
                            for x in &c.plate.places {
                                add(Key::CPlace(c.cat, x.what.key().into()), R::new(ox + c.x + x.x, oy + c.y + x.y, x.w, x.h), None, 10, 5, 3);
                            }
                            add(Key::CName(c.cat), R::new(ox + c.x, oy + c.y + ch - z.p(28.0), c.plate.w, z.p(27.0)), None, 10, 5, 3);
                        }
                    }
                    _ => {
                        let (ox, oy) = off(List::Det);
                        for r in &a.drows {
                            add(Key::Det(r.id.clone()), R::new(ox + r.x, oy + r.y, r.w, z.ar), Some(List::Det), 11, 6, 4);
                        }
                    }
                }
            }
            View::Rec => {
                add(Key::Back, btn(&s.rec.back), None, 12, 0, 10);
                let (ox, oy) = off(List::Rec);
                for r in &s.rec.rows {
                    add(Key::RecAll(r.key.clone()), R::new(ox + r.x, oy + r.y, r.w, z.fr), Some(List::Rec), 13, 7, 5);
                }
            }
            View::Set => {
                add(Key::Back, btn(&s.set.back), None, 14, 0, 10);
                for (id, r) in s.set.heads() {
                    add(Key::Set(id), R::new(z.bx + r.x, z.by + r.y, r.w, r.h), None, 23, 0, 10);
                }
                let (ox, oy) = off(List::Set);
                for (id, r, stop, g) in s.set.places() {
                    add(Key::Set(id), R::new(ox + r.x, oy + r.y, r.w, r.h), Some(List::Set), g, 8, 1 + stop);
                }
            }
            View::Res => {
                let (ox, oy) = off(List::Res);
                for r in &s.res.rows {
                    add(Key::Res(r.key.clone()), R::new(ox, oy + r.y, z.bw, r.h), Some(List::Res), 16, 9, 7);
                }
                for r in &s.res.files {
                    add(Key::Res(r.key.clone()), R::new(ox, oy + r.y, z.bw, s.res.fh), Some(List::Res), 16, 9, 7);
                }
                for (i, r) in s.res.chips.rects().into_iter().enumerate() {
                    add(Key::Chip(i), R::new(z.bx + r.x, z.by + r.y, r.w, r.h), None, 20, 11, 99);
                }
                if !s.search.edit.text().trim().is_empty() {
                    let c = &s.res.chips.web;
                    add(Key::Web, R::new(z.bx + c.x, z.by + c.y, c.side, c.side), None, 21, 11, 99);
                }
            }
        }
        let f = &s.foot;
        add(Key::AllBtn, R::new(f.allb.x, f.y + f.allb.y, f.allb.w, f.allb.h), None, 17, 0, 8);
        let w = f.letter_w();
        for (i, (_, _, x)) in f.letters.iter().enumerate() {
            add(Key::Letter(i), R::new(f.lx + x, f.y + z.hair(), w, z.ft - z.hair()), None, 18, 10, 8);
        }
        for (k, b) in [(Key::Gear, &f.gear), (Key::Power, &f.power)] {
            add(k, R::new(b.x, f.y + b.y, b.side, b.side), None, 19, 0, 9);
        }
        v
    }
    pub fn item(&self, k: &Key) -> Option<It> {
        self.items().into_iter().find(|i| i.key == *k)
    }
    /// What is at a point of the panel.
    pub fn hit(&self, x: f32, y: f32) -> Option<It> {
        // items() uses the scroll destination for keyboard navigation. The pointer follows the visible rows.
        let scroll = &self.s.res.list.y;
        let dy = if self.view == View::Res { scroll.to - scroll.now() } else { 0.0 };
        self.items().into_iter().rev().find_map(|mut i| {
            if i.list == Some(List::Res) {
                i.r.y += dy;
            }
            (i.r.has(x, y) && i.list.is_none_or(|l| self.window(l).has(x, y))).then_some(i)
        })
    }
    pub fn hero_at(&self, i: &It, x: f32, y: f32) -> Option<HeroAction> {
        let Key::Res(key) = &i.key else { return None };
        let row = self.s.res.rows.first().filter(|r| r.key == *key)?;
        row.hero_at(x - i.r.x, y - i.r.y)
    }
    pub fn hero_hover(&mut self, action: Option<HeroAction>) {
        if let Some(row) = self.s.res.rows.first_mut() {
            row.hero_hover(&self.cx, action);
        }
    }
    pub fn use_hero(&mut self, k: &Key, action: HeroAction) {
        if let Some(Row::App { id, .. }) = self.res_row(k) {
            match action {
                HeroAction::Admin => self.leave(Act::LaunchAdmin(id)),
                HeroAction::Folder => self.leave(Act::AppFolder(id)),
            }
        }
    }

    // ---- the light

    fn app_of(&self, k: &Key) -> Option<String> {
        Some(match k {
            Key::Tile(t) => t.strip_prefix("a:")?.to_string(),
            Key::Place(_, id) | Key::CPlace(_, id) if id != MORE && id != ADD => id.clone(),
            Key::Inside(id) | Key::App(id) | Key::Det(id) => id.clone(),
            Key::Rec(r) | Key::RecAll(r) => r.strip_prefix("a:")?.to_string(),
            Key::Res(r) => r.strip_prefix("a:")?.to_string(),
            _ => return None,
        })
    }
    fn rec_of(&self, k: &Key) -> Option<&RecItem> {
        match k {
            Key::Rec(r) | Key::RecAll(r) => self.recent.iter().find(|x| x.key == *r),
            _ => None,
        }
    }
    fn color_of(&self, k: &Key) -> Option<u32> {
        if let Some(id) = self.app_of(k) {
            return self.cx.ic.color(&id);
        }
        if let Some(r) = self.rec_of(k) {
            let folder = matches!(r.r.kind, RecentKind::File { folder: true, .. });
            return Some(file_color(&r.r.name, folder));
        }
        match self.res_row(k) {
            Some(Row::File { hit, .. }) => return Some(file_color(&hit.name, hit.folder)),
            Some(Row::Window { hwnd, .. }) => return self.cx.ic.color(&self.window_pict(hwnd)),
            _ => {}
        }
        None
    }
    fn light_color(&self) -> [C; 3] {
        let c = self.cur.as_ref().and_then(|k| self.color_of(k));
        let mut l = self.cx.t.light(c);
        if matches!(self.hold, Some(Hold::Press { .. })) {
            l.iter_mut().for_each(|c| c.3 = (c.3 * 1.2).min(1.0));
        }
        l
    }
    /// The colour of an icon came later than the light.
    pub fn icons_came(&mut self) {
        let (c, k) = (self.light_color(), self.cx.k.clone());
        if self.cur.is_some() {
            self.s.panel.light.color(&k, c, 200.0);
        }
    }
    fn aim(&mut self, i: &It, jump: bool) {
        let (cx, r) = (self.cx.clone(), i.r);
        let (sc, w) = match i.list {
            Some(l) => {
                let (s, w) = self.list(l);
                (s.y.to, Some((l, w)))
            }
            None => (0.0, None),
        };
        let r = R::new(r.x, r.y + sc, r.w, r.h);
        let p = &mut self.s;
        let list = w.map(|(l, w)| {
            let s: &Scroll = match l {
                List::Fav => &p.home.fav,
                List::Grp => &p.home.grp,
                List::All => &p.all.list,
                List::Det => &p.all.det,
                List::Rec => &p.rec.list,
                List::Set => &p.set.list,
                List::Res => &p.res.list,
            };
            (s, w.y, w.b())
        });
        p.panel.light.to(&cx.k, r, list, jump);
    }
    pub fn set_cur(&mut self, k: Option<Key>, by: By) {
        if k == self.cur {
            if by != By::None && by != By::Auto || k.is_none() {
                self.by = by;
            }
            self.sync();
            return;
        }
        let new = k.as_ref().and_then(|k| self.item(k));
        let old = self.cur.take();
        let old_g = old.as_ref().and_then(|k| self.item(k)).map(|i| i.g);
        if let Some(o) = &old {
            self.touch(o, false);
            self.press_look(o, false);
        }
        self.by = if new.is_some() { by } else { By::None };
        self.hide_tip();
        let kit = self.cx.k.clone();
        let was = self.s.panel.light.o.to(P::O) > 0.0;
        match new {
            Some(i) => {
                self.cur = Some(i.key.clone());
                self.touch(&i.key, true);
                let c = self.light_color();
                let jump = !was || old_g != Some(i.g);
                self.s.panel.light.color(&kit, c, if was { 200.0 } else { 0.0 });
                self.aim(&i, jump);
                if jump && was {
                    // at a new place it fades in, it does not fly there
                    self.s.panel.light.o.start(&kit, P::O, Some(0.0), 1.0, ease(130.0));
                } else {
                    self.s.panel.light.o.go(&kit, P::O, 1.0, ease(130.0));
                }
                if by != By::Auto {
                    self.tip_soon(&i.key);
                }
            }
            None => self.s.panel.light.o.go(&kit, P::O, 0.0, ease(130.0)),
        }
        self.sync();
    }
    /// The ring of the field and its caret: they are there while letters go into it.
    pub fn sync(&mut self) {
        let walking = self.by == By::Keys && self.cur.is_some() && self.view != View::Res;
        let cx = self.cx.clone();
        let foc = self.open && !walking && !self.s.home.name.focus;
        let has = !self.s.search.edit.text().is_empty() || self.s.search.edit.comp.is_some();
        self.s.search.look(&cx, foc, has);
        let e = &mut self.s.search.edit;
        if e.quiet != walking {
            e.quiet = walking;
            e.show(&cx);
        } else if !e.focus {
            e.show(&cx);
        }
    }

    /// The thing under the light lifts its icon, or lets it down.
    fn touch(&mut self, k: &Key, on: bool) {
        let cx = self.cx.clone();
        let w = cx.z.bw;
        let keys = self.by == By::Keys;
        let s = &mut self.s;
        match k {
            Key::Tile(t) => {
                if let Some(t) = s.home.tiles.iter_mut().find(|x| x.key == *t) {
                    t.hover(&cx, on);
                }
            }
            Key::Inside(t) => {
                let key = format!("a:{t}");
                if let Some(t) = s.home.inside.iter_mut().find(|x| x.key == key) {
                    t.hover(&cx, on);
                }
            }
            Key::Place(g, p) => {
                let key = format!("g:{g}");
                if let Some(pl) = s.home.tiles.iter_mut().find(|x| x.key == key).and_then(|t| t.plate.as_mut()) {
                    let g = pl.grid;
                    if let Some(p) = pl.place(p) {
                        p.hover(&cx, g, on);
                    }
                }
            }
            Key::CPlace(c, p) => {
                if let Some(c) = s.all.cards.iter_mut().find(|x| x.cat == *c) {
                    let g = c.plate.grid;
                    if let Some(p) = c.plate.place(p) {
                        p.hover(&cx, g, on);
                    }
                }
            }
            Key::Rec(r) => {
                if let Some(r) = s.home.rows.iter_mut().find(|x| x.key == *r) {
                    r.hover(&cx, on);
                }
            }
            Key::RecAll(r) => {
                if let Some(r) = s.rec.rows.iter_mut().find(|x| x.key == *r) {
                    r.hover(&cx, on);
                }
            }
            Key::App(id) => {
                if let Some(r) = s.all.rows.iter_mut().find(|x| x.id == *id) {
                    r.hover(&cx, on);
                }
            }
            Key::Det(id) => {
                if let Some(r) = s.all.drows.iter_mut().find(|x| x.id == *id) {
                    r.hover(&cx, on);
                }
            }
            Key::Set(id) => {
                s.set.touch(&cx, id, on, keys);
            }
            Key::Res(r) => {
                if let Some(r) = s.res.rows.iter_mut().find(|x| x.key == *r) {
                    r.hover(&cx, on, w);
                }
            }
            Key::Chip(i) => s.res.chips.hover(&cx, *i, on),
            Key::Web => s.res.chips.web.icon.ink(if on { cx.t.tx } else { cx.t.tx2 }, 150.0),
            Key::Letter(i) => s.foot.touch_letter(&cx, on.then_some(*i)),
            Key::Gear => {
                s.foot.gear.icon.turn(if on { 60.0 } else { 0.0 }, bez(350.0, 0.3, 1.5, 0.5, 1.0));
                s.foot.gear.icon.ink(if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
            }
            Key::Power => {
                let p = &s.foot.power;
                p.icon.place(p.side / 2.0, p.side / 2.0, p.size * if on { 1.12 } else { 1.0 }, bez(350.0, 0.3, 1.5, 0.5, 1.0));
                p.icon.ink(if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
            }
            Key::Add => {
                s.home.add.icon.turn(if on { 90.0 } else { 0.0 }, bez(350.0, 0.3, 1.5, 0.5, 1.0));
                s.home.add.icon.ink(if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
            }
            Key::ShowAll => {
                if let Some(l) = &mut s.home.showall.label {
                    l.pic.color(&cx.k, if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
                }
            }
            _ => {}
        }
    }
    /// It gives way under the finger.
    pub fn press_look(&mut self, k: &Key, on: bool) {
        let cx = self.cx.clone();
        let group = self.group.is_some();
        let view = self.view;
        let s = &mut self.s;
        match k {
            Key::Tile(t) => s.home.tiles.iter_mut().filter(|x| x.key == *t).for_each(|t| t.press(&cx, on)),
            Key::Inside(t) => {
                let key = format!("a:{t}");
                s.home.inside.iter_mut().filter(|x| x.key == key).for_each(|t| t.press(&cx, on))
            }
            Key::Place(g, p) => {
                let key = format!("g:{g}");
                if let Some(p) = s.home.tiles.iter_mut().find(|x| x.key == key).and_then(|t| t.plate.as_mut()).and_then(|x| x.place(p)) {
                    p.press(&cx, on);
                }
            }
            Key::CPlace(c, p) => {
                if let Some(p) = s.all.cards.iter_mut().find(|x| x.cat == *c).and_then(|c| c.plate.place(p)) {
                    p.press(&cx, on);
                }
            }
            Key::Rec(r) => s.home.rows.iter_mut().filter(|x| x.key == *r).for_each(|r| r.press(&cx, on)),
            Key::RecAll(r) => s.rec.rows.iter_mut().filter(|x| x.key == *r).for_each(|r| r.press(&cx, on)),
            Key::App(id) => s.all.rows.iter_mut().filter(|x| x.id == *id).for_each(|r| r.press(&cx, on)),
            Key::Det(id) => s.all.drows.iter_mut().filter(|x| x.id == *id).for_each(|r| r.press(&cx, on)),
            Key::Set(id) => {
                s.set.press(&cx, id, on);
            }
            Key::Res(r) => {
                let action = match &self.hold {
                    Some(Hold::Press { hero, .. }) => *hero,
                    _ => None,
                };
                s.res.rows.iter_mut().filter(|x| x.key == *r).for_each(|r| r.press(&cx, on, action));
                s.res.files.iter_mut().filter(|x| x.key == *r).for_each(|r| r.press(&cx, on));
            }
            Key::Web => s.res.chips.web.press(&cx, on),
            Key::AllBtn => s.foot.allb.press(&cx, on),
            Key::Gear => s.foot.gear.press(&cx, on),
            Key::Power => s.foot.power.press(&cx, on),
            Key::Add => s.home.add.press(&cx, on),
            Key::ShowAll => s.home.showall.press(&cx, on),
            Key::Undo(2) => s.all.undo.press(&cx, on),
            Key::Undo(i) => s.home.undo[*i as usize & 1].press(&cx, on),
            Key::Back => match view {
                View::Home if group => s.home.back.press(&cx, on),
                View::All => s.all.back.press(&cx, on),
                View::Rec => s.rec.back.press(&cx, on),
                View::Set => s.set.back.press(&cx, on),
                _ => {}
            },
            Key::Done => s.all.done.press(&cx, on),
            Key::Clear => s.search.clear.press(&cx, on),
            _ => {}
        }
        let c = self.light_color();
        self.s.panel.light.color(&cx.k, c, 60.0);
    }

    // ---- the tooltip: names that do not fit, and what a sign means

    pub fn hide_tip(&mut self) {
        let cx = self.cx.clone();
        self.tip.hide(&cx);
    }
    pub fn sides(&self) -> (f32, f32) {
        let w = (self.place.mon.right - self.place.mon.left) as f32;
        (-self.at.0, w - self.at.0)
    }
    fn tip_words(&self, k: &Key) -> Option<String> {
        let s = &self.s;
        let full = |id: &str| self.name(id);
        match k {
            Key::Gear => Some("Settings".into()),
            Key::Power => Some("Power".into()),
            Key::Add => Some("Add favourites".into()),
            Key::Tile(t) => s.home.tiles.iter().find(|x| x.key == *t).filter(|t| t.name.cut).map(|t| t.name.text.clone()),
            Key::Name(g) => {
                let t = format!("g:{g}");
                s.home.tiles.iter().find(|x| x.key == t).filter(|t| t.name.cut).map(|t| t.name.text.clone())
            }
            Key::Inside(id) => {
                let t = format!("a:{id}");
                s.home.inside.iter().find(|x| x.key == t).filter(|t| t.name.cut).map(|t| t.name.text.clone())
            }
            Key::Place(g, id) => {
                let t = format!("g:{g}");
                let p = s.home.tiles.iter().find(|x| x.key == t)?.plate.as_ref()?.places.iter().find(|p| p.what.key() == id)?;
                let n = full(id);
                (matches!(p.what, What::App(..)) && (p.label.cut || short(&n) != n)).then_some(n)
            }
            Key::CPlace(c, id) => {
                let p = s.all.cards.iter().find(|x| x.cat == *c)?.plate.places.iter().find(|p| p.what.key() == id)?;
                let n = full(id);
                (matches!(p.what, What::App(..)) && (p.label.cut || short(&n) != n)).then_some(n)
            }
            Key::Rec(r) => s.home.rows.iter().find(|x| x.key == *r).filter(|r| r.cut()).map(|r| r.name().to_string()),
            Key::RecAll(r) => s.rec.rows.iter().find(|x| x.key == *r).filter(|r| r.cut()).map(|r| r.name().to_string()),
            Key::App(id) => s.all.rows.iter().find(|x| x.id == *id).filter(|r| r.name.cut).map(|r| r.full().to_string()),
            Key::Det(id) => s.all.drows.iter().find(|x| x.id == *id).filter(|r| r.name.cut).map(|r| r.full().to_string()),
            Key::Web => Some("Search the web".into()),
            Key::Res(r) => match s.res.files.iter().find(|x| x.key == *r) {
                Some(f) => f.cut().then(|| f.hit.path.clone()),
                None => s.res.rows.iter().find(|x| x.key == *r).filter(|r| r.cut()).map(|r| r.full.clone()),
            },
            Key::Set(id) => s.set.cut(id),
            _ => None,
        }
    }
    fn tip_soon(&mut self, k: &Key) {
        let Some(words) = self.tip_words(k) else { return };
        let k = k.clone();
        let wait = if matches!(k, Key::Gear | Key::Power | Key::Add | Key::Web) { 0.26 } else { 0.48 };
        self.count += 1;
        self.later(wait, move |m| {
            if m.cur.as_ref() != Some(&k) || m.hold.is_some() || m.pop.open || !m.open || m.tip.on {
                return;
            }
            let Some(i) = m.item(&k) else { return };
            let (lo, hi) = m.sides();
            let cx = m.cx.clone();
            m.tip.show(&cx, &words, i.r.cx(), i.r.y - m.cx.z.p(8.0), lo, hi);
        });
    }

    // ---- what a click does

    pub fn act(&mut self, k: &Key) {
        match k {
            Key::Tile(t) if t == "+" => self.go(View::All, true, None),
            Key::Tile(t) => match t.split_at(2) {
                ("g:", g) => self.open_group(g.parse().unwrap_or(0), false),
                (_, id) => self.launch(&id.to_string(), Some(k)),
            },
            Key::Place(g, p) if p == MORE => self.open_group(*g, false),
            Key::Place(g, p) if p == ADD => {
                self.add_to = Some(*g);
                self.go(View::All, true, None);
            }
            Key::Name(g) => self.open_group(*g, false),
            Key::CPlace(c, p) if p == MORE => self.open_cat(*c),
            Key::CName(c) => self.open_cat(*c),
            Key::Place(_, id) | Key::CPlace(_, id) | Key::Inside(id) => self.launch(id, Some(k)),
            Key::App(id) | Key::Det(id) => {
                if self.choose {
                    self.choose_fav(k, id);
                } else {
                    self.launch(id, Some(k));
                }
            }
            Key::Rec(r) | Key::RecAll(r) => {
                let Some(i) = self.recent.iter().find(|x| x.key == *r).cloned() else { return };
                match &i.r.kind {
                    RecentKind::App(id) => self.launch(id, Some(k)),
                    RecentKind::File { path, .. } => {
                        if self.is_missing(k) {
                            self.drop_recent(r);
                        } else {
                            self.open_file(path);
                        }
                    }
                }
            }
            Key::Set(id) => self.use_set(id),
            Key::Res(_) => self.use_row(k),
            Key::Chip(i) => self.pick_kind(KINDS[*i].0),
            Key::Web => {
                let q = typed_kind(self.s.search.edit.text()).1;
                self.out.push(Out::Act(Act::Web(q)));
                self.close();
            }
            Key::Letter(i) => self.jump(*i),
            Key::AllBtn => {
                if self.view == View::All && self.cat.is_none() && !self.choose {
                    self.go(View::Home, false, None)
                } else {
                    self.go(View::All, false, None)
                }
            }
            Key::Gear => self.go(if self.view == View::Set { View::Home } else { View::Set }, false, None),
            Key::Power => self.power_menu(),
            Key::Add => self.go(View::All, true, None),
            Key::ShowAll => self.go(View::Rec, false, None),
            Key::Undo(_) => self.undo(),
            Key::Back => {
                if self.view == View::Home {
                    self.close_group();
                } else if self.view == View::All && self.cat.is_some() {
                    self.close_cat();
                } else {
                    self.go(View::Home, false, None);
                }
            }
            Key::Seg(i) => {
                let cats = *i == 1;
                if self.data.all_cats != cats {
                    Arc::make_mut(&mut self.data).all_cats = cats;
                    self.out.push(Out::Act(Act::AllCats(cats)));
                }
                self.cat = None;
                let cx = self.cx.clone();
                self.set_cats(cats);
                if !cats {
                    self.s.all.list.to(&cx.k, 0.0, How::Now);
                    self.foot_look();
                }
            }
            Key::Done => self.go(View::Home, false, None),
            Key::Clear => {
                self.clear_q();
                self.typed();
            }
        }
    }
    fn choose_fav(&mut self, k: &Key, id: &str) {
        let v = if favs::has(&self.favs, id) {
            self.keep(0, None, None);
            favs::remove_app(&self.favs, id)
        } else {
            favs::add(&self.favs, id, self.add_to)
        };
        self.change_favs(v, None);
        let cx = self.cx.clone();
        if let Key::App(id) = k
            && let Some(r) = self.s.all.rows.iter().find(|r| r.id == *id)
        {
            r.hit(&cx);
        }
        // the next name is written over this one
        if self.s.all.narrow {
            self.s.search.edit.all(&cx);
        }
    }

    /// The picture of a thing and where it stands in the panel.
    fn picture_of(&self, k: &Key) -> Option<(Pict, f32, f32, f32)> {
        let i = self.item(k)?;
        let s = &self.s;
        let of = |ic: &Icon, dx: f32, dy: f32| {
            let (x, y, n) = ic.target();
            Some((ic.what(), i.r.x + dx + x, i.r.y + dy + y, n))
        };
        match k {
            Key::Tile(t) => of(s.home.tiles.iter().find(|x| x.key == *t)?.icon.as_ref()?, 0.0, 0.0),
            Key::Inside(t) => {
                let key = format!("a:{t}");
                of(s.home.inside.iter().find(|x| x.key == key)?.icon.as_ref()?, 0.0, 0.0)
            }
            Key::Place(g, p) => {
                let key = format!("g:{g}");
                of(s.home.tiles.iter().find(|x| x.key == key)?.plate.as_ref()?.places.iter().find(|x| x.what.key() == p)?.icon()?, 0.0, 0.0)
            }
            Key::CPlace(c, p) => of(s.all.cards.iter().find(|x| x.cat == *c)?.plate.places.iter().find(|x| x.what.key() == p)?.icon()?, 0.0, 0.0),
            Key::Rec(r) => of(s.home.rows.iter().find(|x| x.key == *r)?.icon(), 0.0, 0.0),
            Key::RecAll(r) => of(s.rec.rows.iter().find(|x| x.key == *r)?.icon(), 0.0, 0.0),
            Key::App(id) => of(s.all.rows.iter().find(|x| x.id == *id)?.icon(), 0.0, 0.0),
            Key::Det(id) => of(s.all.drows.iter().find(|x| x.id == *id)?.icon(), 0.0, 0.0),
            Key::Res(r) => match s.res.files.iter().find(|x| x.key == *r) {
                Some(f) => of(&f.icon, 0.0, 0.0),
                None => of(&s.res.rows.iter().find(|x| x.key == *r)?.icon, 0.0, 0.0),
            },
            _ => None,
        }
    }
    pub fn launch(&mut self, id: &str, from: Option<&Key>) {
        let pic = from.and_then(|k| self.picture_of(k));
        self.out.push(Out::Act(Act::Launch(id.to_string())));
        if let Some((what, x, y, n)) = pic.filter(|_| self.look.motion) {
            let _ = self.take_off(what, x, y, n);
        }
        self.out.push(Out::Tell(Tell::Launched(id.to_string())));
        self.close();
    }
    pub fn open_file(&mut self, path: &str) {
        // (a worker looks whether it is still there: a sleeping disk must not stop the menu)
        self.out.push(Out::Look(path.to_string()));
    }
    /// The worker's answer.
    pub fn looked(&mut self, path: &str, there: bool) {
        if !self.open {
            return;
        }
        if there {
            self.out.push(Out::Act(Act::OpenFile(path.to_string())));
            self.close();
        } else {
            self.missing(&format!("f:{path}"));
        }
    }
    fn is_missing(&self, k: &Key) -> bool {
        match k {
            Key::Rec(r) => self.s.home.rows.iter().any(|x| x.key == *r && x.err),
            Key::RecAll(r) => self.s.rec.rows.iter().any(|x| x.key == *r && x.err),
            _ => false,
        }
    }
    fn missing(&mut self, key: &str) {
        let cx = self.cx.clone();
        let w = cx.z.bw;
        for r in self.s.home.rows.iter_mut().chain(&mut self.s.rec.rows).filter(|r| r.key == key) {
            r.missing(&cx, "Moved or deleted. Click to remove");
        }
        for r in self.s.res.rows.iter_mut().filter(|r| r.key == key) {
            r.missing(&cx, "Moved or deleted", w);
        }
        for r in self.s.res.files.iter_mut().filter(|r| r.key == key) {
            r.missing(&cx, "Moved or deleted");
        }
    }
    pub fn drop_recent(&mut self, key: &str) {
        let Some(r) = self.recent.iter().find(|r| r.key == key).map(|r| r.r.clone()) else { return };
        self.keep(1, Some(r.clone()), None);
        Arc::make_mut(&mut self.data).recent.retain(|x| *x != r);
        self.out.push(Out::Act(Act::DropRecent(r)));
        self.read_recent();
        self.draw_recent();
        self.after_change();
    }

    // ---- an opened app flies to its place in the bar

    fn take_off(&mut self, what: Pict, x: f32, y: f32, size: f32) -> Result<()> {
        let k = self.cx.k.clone();
        let (mut node, c) = Node::group(&k)?;
        self.fly_kids.InsertAtTop(&node.v)?;
        let ink = self.cx.t.acc;
        let icon = Icon::new(&k, &self.cx.ic, what, false, Some(ink))?;
        icon.place(size / 2.0, size / 2.0, size, How::Now);
        c.InsertAtTop(&icon.visual())?;
        node.at(&k, x - size / 2.0, y - size / 2.0);
        node.pivot(size / 2.0, size / 2.0);
        self.count += 1;
        let no = self.count;
        self.fly = Some(Fly { icon, node, size, x, y, no });
        // no place in the bar was told: it fades where it is
        self.later(1.2, move |m| {
            if m.fly.as_ref().is_some_and(|f| f.no == no) {
                m.fly_to(None);
            }
        });
        Ok(())
    }
    pub fn fly_to(&mut self, at: Option<windows::Win32::Foundation::RECT>) {
        let Some(mut f) = self.fly.take() else { return };
        let k = self.cx.k.clone();
        let mon = self.place.mon;
        let run = || -> Result<f32> {
            use windows::UI::Composition::*;
            use windows::core::{Interface, h};
            let Some(r) = at else {
                k.motion.set(self.look.motion);
                f.node.start(&k, P::O, None, 0.0, ease(200.0));
                return Ok(0.22);
            };
            let o: CompositionObject = f.node.v.cast()?;
            let s = self.cx.z.s;
            let (tx, ty) = ((r.left + r.right) as f32 / 2.0 - mon.left as f32 - self.at.0, (r.top + r.bottom) as f32 / 2.0 - mon.top as f32 - self.at.1);
            let small = ((r.right - r.left).min(r.bottom - r.top) as f32).max(8.0) / f.size;
            let (x0, y0, x1, y1) = (f.x - f.size / 2.0, f.y - f.size / 2.0, tx - f.size / 2.0, ty - f.size / 2.0);
            let mid = y0.min(y1) - 34.0 * s;
            let c = &k.comp;
            let (e1, e2) = (c.CreateCubicBezierEasingFunction(v2(0.2, 0.8), v2(0.4, 1.0))?, c.CreateCubicBezierEasingFunction(v2(0.5, 0.0), v2(0.8, 0.6))?);
            for (n, v) in [(h!("Offset.X"), [x0, x0 + (x1 - x0) * 0.35, x1]), (h!("Offset.Y"), [y0, mid, y1]), (h!("Scale.X"), [1.0, 1.08, small]), (h!("Scale.Y"), [1.0, 1.08, small])] {
                let a = c.CreateScalarKeyFrameAnimation()?;
                a.InsertKeyFrame(0.0, v[0])?;
                a.InsertKeyFrameWithEasingFunction(0.32, v[1], &e1)?;
                a.InsertKeyFrameWithEasingFunction(0.96, v[2], &e2)?;
                a.InsertKeyFrame(1.0, v[2])?;
                a.SetDuration(span(0.36))?;
                o.StartAnimation(n, &a)?;
            }
            let a = c.CreateScalarKeyFrameAnimation()?;
            for (t, v) in [(0.0, 1.0), (0.96, 1.0), (1.0, 0.0)] {
                a.InsertKeyFrame(t, v)?;
            }
            a.SetDuration(span(0.36))?;
            o.StartAnimation(h!("Opacity"), &a)?;
            Ok(0.4)
        };
        let secs = { let mut run = run; run() }.unwrap_or(0.0);
        self.flying += 1;
        self.later(secs, move |m| {
            f.node.off();
            let _ = &f.icon;
            m.flying -= 1;
            if !m.open && m.fly.is_none() && m.flying == 0 {
                m.out.push(Out::Gone);
            }
        });
    }

    // ---- settings

    /// Words over a line of the settings page, for a moment.
    pub fn say_at(&mut self, id: &'static str, words: &str) {
        let Some(i) = self.item(&Key::Set(id)).filter(|_| self.open) else { return };
        let (cx, (lo, hi)) = (self.cx.clone(), self.sides());
        self.tip.show(&cx, words, i.r.cx(), i.r.y - cx.z.p(6.0), lo, hi);
        self.later(3.0, |m| {
            let cx = m.cx.clone();
            m.tip.hide(&cx)
        });
    }
    fn set_of(&self, id: &str) -> Option<&rtbcore::startmenu::Set> {
        if id == SIZE {
            return Some(&self.size_set);
        }
        if id.starts_with("b:") {
            return self.bar_sets.iter().find(|s| s.id == id);
        }
        self.data.sets.iter().find(|s| s.id == id)
    }
    fn put_set(&mut self, id: &'static str, c: Ctl) {
        if let Some(s) = Arc::make_mut(&mut self.data).sets.iter_mut().find(|s| s.id == id) {
            s.ctl = c;
        }
        let cx = self.cx.clone();
        self.s.set.put(&cx, id, c, &self.data);
        let key = format!("s:{id}");
        if let Some(n) = self.s.res.rows.iter_mut().find(|r| r.key == key).and_then(|r| r.knob.as_mut()) {
            n.set(&cx, c, 200.0);
        }
    }
    pub fn use_set(&mut self, id: &str) {
        if let Some(i) = super::setview::TABS.iter().position(|t| t.0 == id) {
            let cx = self.cx.clone();
            return self.s.set.turn(&cx, i);
        }
        // one of the taskbar's own settings: the bar makes the change (the page shows it at once)
        if let Some((o, v)) = super::setview::tile_opt(id, &self.bar_conf) {
            super::setview::tile_flip(id, &mut self.bar_conf);
            let (cx, c) = (self.cx.clone(), self.bar_conf);
            self.s.set.bar(&cx, &c);
            self.out.push(Out::Tell(Tell::BarOpt(o, v)));
            return;
        }
        let Some((id, c)) = self.set_of(id).map(|s| (s.id, s.ctl)) else { return };
        match c {
            Ctl::Switch(on) => {
                self.put_set(id, Ctl::Switch(!on));
                self.out.push(Out::Act(Act::Switch { id, on: !on }));
            }
            Ctl::Page if id == rtbcore::startmenu::sets::BAR => {
                self.go(View::Set, false, None);
            }
            Ctl::Page => {
                self.out.push(Out::Act(Act::Page(id)));
                self.close();
            }
            Ctl::Power => self.power(id),
            Ctl::Slider(_) => {}
        }
    }
    pub fn slide(&mut self, id: &'static str, v: f32) {
        let v = clamp(v, 0.0, 1.0);
        // the bar's transparency and colour strength: the bar takes the value, the page follows at once
        if id == "b:transp" || id == "b:strength" {
            let v = (v * 100.0).round() / 100.0;
            let first = id == "b:transp";
            if first { self.bar_conf.transp = v } else { self.bar_conf.strength = v }
            if let Some(s) = self.bar_sets.iter_mut().find(|s| s.id == id) {
                s.ctl = Ctl::Slider(v);
            }
            let (cx, d) = (self.cx.clone(), self.data.clone());
            self.s.set.put(&cx, id, Ctl::Slider(v), &d);
            self.out.push(Out::Tell(Tell::BarSlide(if first { 0 } else { 1 }, v)));
            return;
        }
        if id == SIZE {
            return self.set_icons(ICONS[(v * 7.0).round() as usize]);
        }
        if let Some(Ctl::Slider(old)) = self.set_of(id).map(|s| s.ctl)
            && old != v
        {
            self.put_set(id, Ctl::Slider(v));
            self.out.push(Out::Act(Act::Slider { id, v }));
        }
    }
    /// One step of a slider by key or wheel.
    pub fn nudge(&mut self, id: &'static str, d: f32) {
        if id == SIZE {
            return self.size_by(if d > 0.0 { 1 } else { -1 });
        }
        if let Some(Ctl::Slider(v)) = self.set_of(id).map(|s| s.ctl) {
            self.slide(id, ((v + d) * 20.0).round() / 20.0);
        }
    }
    /// The slider a thing holds, and where it stands in the panel.
    pub fn slider_of(&self, k: &Key) -> Option<(&'static str, R)> {
        let i = self.item(k)?;
        if let Key::Set(id) = k {
            matches!(self.set_of(id)?.ctl, Ctl::Slider(_)).then_some(())?;
            let (_, w) = self.list(List::Set);
            let t = self.s.set.track(id)?;
            return Some((*id, R::new(w.x + t.x, i.r.y, t.w, t.h)));
        }
        let (id, end) = match k {
            Key::Res(r) => (self.set_of(r.strip_prefix("s:")?)?.id, self.cx.z.p(16.0)),
            _ => return None,
        };
        matches!(self.set_of(id)?.ctl, Ctl::Slider(_)).then(|| {
            let (w, h) = (self.cx.z.p(150.0), self.cx.z.p(32.0));
            (id, R::new(i.r.r() - end - w, i.r.cy() - h / 2.0, w, h))
        })
    }
    pub fn slider_look(&mut self, k: &Key, hot: u8) {
        let cx = self.cx.clone();
        let n = match k {
            Key::Set(id) => {
                self.s.set.heat(&cx, id, hot);
                None
            }
            Key::Res(key) => self.s.res.rows.iter_mut().find(|r| r.key == *key).and_then(|r| r.knob.as_mut()),
            _ => None,
        };
        if let Some(n) = n {
            n.hot(&cx, hot);
        }
    }
    fn power(&mut self, id: &'static str) {
        self.hide_pop();
        self.out.push(Out::Act(Act::Power(id)));
        self.close();
    }

    // ---- search

    pub fn clear_q(&mut self) {
        let cx = self.cx.clone();
        if !self.s.search.edit.text().is_empty() {
            self.s.search.edit.set(&cx, "");
        }
        self.s.search.busy(&cx, false);
        self.narrow();
        self.sync();
    }
    /// On the page where favourites are chosen the search looks among the apps there and nowhere else (Sajjad
    /// 2026-12-26: to find an app and set its star). The best one, if something is looked for.
    fn narrow(&mut self) -> Option<Key> {
        let cx = self.cx.clone();
        let t = self.s.search.edit.text().trim().to_string();
        if !self.choose || self.view != View::All || t.is_empty() {
            if self.s.all.narrow {
                self.s.all.look_for(&cx, None);
                self.foot_look();
            }
            return None;
        }
        // (the page is made in steps: all its rows are needed now)
        while self.steps == 0 {
            self.step();
        }
        let ids: Vec<String> = rtbcore::startmenu::find::find(&self.data, &[], &t, Kind::App)
            .rows
            .into_iter()
            .filter_map(|(r, _)| if let Row::App { id, .. } = r { Some(id) } else { None })
            .collect();
        self.s.all.look_for(&cx, Some(&ids));
        self.foot_look();
        ids.into_iter().next().map(Key::App)
    }
    /// The text of the field changed.
    pub fn typed(&mut self) {
        let cx = self.cx.clone();
        self.s.search.edit.show(&cx);
        let t = self.s.search.edit.text().to_string();
        if self.group.is_some() && !t.is_empty() {
            self.commit_name();
            self.group = None;
            self.s.home.opened(&cx, false, None);
        }
        if self.choose && self.view == View::All {
            let best = self.narrow();
            self.set_cur(best, By::Auto);
            return self.sync();
        }
        let has = !t.trim().is_empty();
        if has || self.seek {
            if self.view != View::Res {
                self.under = self.view;
                self.set_view(View::Res);
            }
            self.look_for();
            self.s.res.list.to(&cx.k, 0.0, How::Now);
            self.show_files(false);
            let f = self.first_found().filter(|_| has);
            self.set_cur(f, By::Auto);
        } else {
            self.search += 1;
            self.s.search.busy(&cx, false);
            self.files = Files::default();
            self.kind = Kind::All;
            if self.view == View::Res {
                let u = self.under;
                self.set_view(u);
                self.set_cur(None, By::None);
            }
        }
        self.sync();
    }
    /// The filter in use: a typed one (":file") goes before the chosen one; and the text without it.
    fn looks_for(&self) -> (Kind, String) {
        let (k, t) = typed_kind(self.s.search.edit.text());
        (k.unwrap_or(self.kind), t)
    }
    /// Another filter.
    pub fn pick_kind(&mut self, k: Kind) {
        let cx = self.cx.clone();
        // (a typed filter would hold it back: it goes)
        let (typed, rest) = typed_kind(self.s.search.edit.text());
        if typed.is_some() {
            self.s.search.edit.set(&cx, &rest);
        }
        self.kind = k;
        self.turned = Instant::now();
        let chip = matches!(self.cur, Some(Key::Chip(_)));
        self.look_for();
        self.s.res.list.to(&cx.k, 0.0, How::Now);
        self.show_files(false);
        if !chip {
            let f = self.first_found();
            self.set_cur(f, By::Auto);
        }
        self.sync();
    }
    pub fn next_kind(&mut self, back: bool) {
        let now = self.looks_for().0;
        let i = KINDS.iter().position(|k| k.0 == now).unwrap_or(0) + if back { KINDS.len() - 1 } else { 1 };
        self.set_cur(None, By::None);
        self.pick_kind(KINDS[i % KINDS.len()].0);
    }
    /// A new search: what is in memory at once, the files as they come.
    fn look_for(&mut self) {
        let (kind, text) = self.looks_for();
        self.search += 1;
        self.turned_key = Instant::now();
        self.is_late = false;
        self.want = None;
        let no = self.search;
        if !kind.files() {
            self.files = Files { no, done: true, ..Files::default() };
            let cx = self.cx.clone();
            self.s.search.busy(&cx, false);
            return self.results();
        }
        let used = self.data.recent.iter().filter_map(|r| match &r.kind {
            RecentKind::File { path, folder } if path.as_bytes().get(1) == Some(&b':') => Some(FileHit { path: path.clone(), name: r.name.clone(), folder: *folder, size: None, when: r.when }),
            _ => None,
        });
        self.out.push(Out::Files(Ask { no, text, kind, from: 0, used: used.take(60).collect() }));
        self.later(0.12, move |m| {
            // nobody waits for files without knowing it
            if m.search == no && m.files.no != no && m.open && m.view == View::Res {
                m.is_late = true;
                // what is seen of the text before is not of this one
                m.files = Files::default();
                m.results();
                let cx = m.cx.clone();
                m.s.search.busy(&cx, true);
            }
        });
        self.later(4.0, move |m| {
            if m.search == no && !m.files.done {
                let cx = m.cx.clone();
                m.s.search.busy(&cx, false);
            }
        });
        self.results();
    }
    /// A part of the files.
    fn files_came(&mut self, p: Part) {
        if p.no != self.search {
            return;
        }
        let cx = self.cx.clone();
        let first = p.from == 0;
        if self.files.no != p.no || first {
            self.files = Files { no: p.no, fit: p.fit, ..Files::default() };
            if std::env::var_os("RTB_TRACE_OPEN").is_some() {
                rtbcore::taskbar::log(&format!("start menu: first files {:.1} ms after the key", self.turned_key.elapsed().as_secs_f32() * 1000.0));
            }
        }
        let new = self.files.total != p.total || self.files.done != p.done || self.files.note != p.note || first;
        for i in (0..p.hits.len().max(1)).step_by(PART) {
            self.files.asked.remove(&((p.from + i) / PART));
        }
        for (i, h) in p.hits.into_iter().enumerate() {
            self.files.rows.insert(p.from + i, h);
        }
        (self.files.total, self.files.done, self.files.note) = (p.total, p.done, p.note);
        self.s.search.busy(&cx, false);
        if !self.open || self.view != View::Res {
            return;
        }
        if new {
            self.results();
            self.keep_first();
        } else {
            self.show_files(true);
        }
        if let Some(i) = self.want.take() {
            self.choose_at(i);
        }
    }
    /// The files came: the row Enter opens stays the same one, unless nothing better stood there.
    fn keep_first(&mut self) {
        if self.want.is_some() || self.s.search.edit.text().trim().is_empty() {
            self.after_change();
        } else if self.by == By::Auto || self.cur.is_none() {
            let f = self.first_found();
            self.set_cur(f, By::Auto);
        } else {
            self.after_change();
        }
    }
    /// What a row of the results is.
    fn res_row(&self, k: &Key) -> Option<Row> {
        let Key::Res(r) = k else { return None };
        if let Some(x) = self.s.res.files.iter().find(|x| x.key == *r) {
            return Some(Row::File { hit: x.hit.clone(), marks: vec![] });
        }
        self.s.res.rows.iter().find(|x| x.key == *r).map(|x| x.row.clone())
    }
    /// The picture of an open window's app.
    fn window_pict(&self, h: isize) -> String {
        let Some(w) = self.wins.iter().find(|w| w.hwnd == h) else { return String::new() };
        let app = self.data.apps.iter().find(|a| a.app.id.eq_ignore_ascii_case(&w.aumid) && !w.aumid.is_empty() || a.app.path.eq_ignore_ascii_case(&w.exe) && !w.exe.is_empty());
        app.map(|a| a.app.id.clone()).unwrap_or_else(|| format!("{}{}", rtbcore::apps::PATH, w.exe))
    }
    fn face(&self, r: &Row, gap: bool, now: u64, off: i64) -> ResFace {
        let d = &self.data;
        let face = |key: String, pict: Pict, words: String, marks: &[usize]| ResFace { key, row: r.clone(), pict, words, marks: marks.to_vec(), sub: None, hint: None, ctl: None, gap };
        match r {
            Row::Sum { shown, .. } => ResFace { hint: Some(("Copy", "ret")), ..face("calc".into(), Pict::Sign("sum"), shown.clone(), &[]) },
            Row::Day { title, sub } => ResFace { sub: Some(sub.clone()), hint: Some(("Calendar", "ret")), ..face("day".into(), Pict::Sign("clock"), title.clone(), &[]) },
            Row::App { id, marks } => ResFace { hint: Some(("Open", "ret")), ..face(format!("a:{id}"), Pict::App(id.clone()), name_of(d, id), marks) },
            Row::Set { id, marks } => {
                let s = d.sets.iter().find(|s| s.id == *id);
                let ctl = s.map(|s| s.ctl);
                let hint = match ctl {
                    Some(Ctl::Page) => Some(("Open", "ret")),
                    Some(Ctl::Power) => Some(("Enter", "ret")),
                    _ => None,
                };
                let ctl = ctl.filter(|c| matches!(c, Ctl::Switch(_) | Ctl::Slider(_)));
                let sub = if ctl.is_some() || s.is_some_and(|s| s.ctl == Ctl::Power) { None } else { Some("Settings".to_string()) };
                ResFace { hint, ctl, sub, ..face(format!("s:{id}"), Pict::Sign(set_sign(id)), s.map(|s| s.name).unwrap_or("").into(), marks) }
            }
            Row::Page { id, title, marks } => {
                let ctl = rtbcore::setcat::toggle_state(id).map(Ctl::Switch);
                let sub = if id.starts_with("run:") { "Windows tool".to_string() } else { format!("Settings, {}", rtbcore::setcat::section(id)) };
                ResFace { hint: ctl.is_none().then_some(("Open", "ret")), sub: ctl.is_none().then_some(sub), ctl, ..face(format!("t:{id}"), Pict::Sign(page_sign(id)), title.clone(), marks) }
            }
            Row::Window { hwnd, title, marks, .. } => ResFace { sub: Some("Open window".into()), hint: Some(("Switch to", "ret")), ..face(format!("w:{hwnd}"), Pict::App(self.window_pict(*hwnd)), title.clone(), marks) },
            Row::File { hit, marks } => {
                let w = when::say(hit.when, now, off).0;
                let z = &self.cx.z;
                let small = super::text::Sty::new(0.9 * z.fs, 400, (1.33 * 0.9 * z.fs).round());
                let dir = respage::dir_words(&self.cx.k, hit.dir(), &small, z.bw * 0.32);
                let sub = match (dir.is_empty(), w.is_empty()) {
                    (_, true) => dir,
                    (true, _) => w,
                    _ => format!("{dir}  \u{b7}  {w}"),
                };
                ResFace { sub: Some(sub), hint: Some(("Open", "ret")), ..face(format!("f:{}", hit.path), file_pict(hit), hit.name.clone(), marks) }
            }
            Row::Web(q) => ResFace { hint: Some(("Search", "ret")), ..face("web".into(), Pict::Sign("globe"), format!("Search the web for \u{201c}\u{2068}{q}\u{2069}\u{201d}"), &[]) },
        }
    }
    pub fn results(&mut self) {
        let (cx, d) = (self.cx.clone(), self.data.clone());
        let (kind, t) = self.looks_for();
        let t = t.trim().to_string();
        let f = find(&d, &self.wins, &t, kind);
        let (now, off) = (when::now(), when::offset());
        // (until the first files of a new text come, those of the text before stay: nothing blinks)
        let mine = self.files.no == self.search;
        let total = if kind.files() { self.files.total.min(respage::MOST) } else { 0 };
        let mut rows = f.rows;
        let top = kind == Kind::All && !t.is_empty();
        // a file whose name begins so goes before an app that only sounds like it
        self.lead = top && total > 0 && self.files.rows.contains_key(&0) && (rows.is_empty() || f.weak && mine && self.files.fit <= 4);
        if self.lead
            && let Some(h) = self.files.rows.get(&0)
        {
            let marks = find::marks(&h.name, &t);
            if let Some(r) = rows.first_mut() {
                r.1 = true;
            }
            rows.insert(0, (Row::File { hit: h.clone(), marks }, false));
        }
        // what only a hidden word found: under the files, or here when there are none (until that is known, nowhere)
        let under = total > 0 && mine;
        if !under && (mine && self.files.done || self.is_late) {
            let gap = !rows.is_empty();
            rows.extend(f.hidden.iter().enumerate().map(|(i, r)| (r.clone(), gap && i == 0)));
        }
        let mut head: Vec<ResFace> = rows.iter().map(|(r, gap)| self.face(r, *gap, now, off)).collect();
        // (the same key twice would take each other's place)
        let mut have = std::collections::HashSet::new();
        head.retain(|f| have.insert(f.key.clone()));
        self.head = head;
        self.tail = if t.is_empty() { vec![] } else { {
            let mut v: Vec<ResFace> = if under { f.hidden.iter().enumerate().map(|(i, r)| self.face(r, i == 0, now, off)).collect() } else { vec![] };
            v.retain(|f| have.insert(f.key.clone()));
            v.push(self.face(&Row::Web(t.clone()), true, now, off));
            v
        } };
        let nothing = self.head.is_empty() && total == 0 && (mine && self.files.done);
        let files = total - (self.lead as usize).min(total);
        let words = if !self.files.note.is_empty() && kind.files() {
            self.files.note
        } else if files == 0 {
            ""
        } else if t.is_empty() {
            match kind {
                Kind::All | Kind::File => "Last used",
                _ => "Changed last",
            }
        } else if kind == Kind::All {
            "Files and folders"
        } else {
            ""
        };
        let none = nothing.then_some(if t.is_empty() { "Nothing here" } else { "Nothing on this PC matches" });
        self.said = t;
        self.s.res.chips.pick(&cx, kind, bez(260.0, 0.2, 1.0, 0.35, 1.0));
        if mine && !self.files.done || self.is_late && !mine {
            self.s.res.chips.count(&cx, None);
        } else if mine {
            let n = f.count + self.files.total;
            self.s.res.chips.count(&cx, (!self.said.is_empty() || !kind.files() || !matches!(kind, Kind::All | Kind::File)).then_some(n));
        }
        self.s.res.chips.web.root.go(&cx.k, P::O, !self.said.is_empty() as u8 as f32, ease(150.0));
        let v = ResView { head: &self.head, top, files, words, tail: &self.tail, none };
        let _ = self.s.res.fill(&cx, &v);
        self.show_files(false);
        self.after_change();
    }
    /// The rows of the files that are seen now; what is missing of them is asked for. `calm`: the list was scrolled.
    fn show_files(&mut self, calm: bool) {
        let cx = self.cx.clone();
        let (now, off) = (when::now(), when::offset());
        let skip = self.lead as usize;
        let keep = match &self.cur {
            Some(Key::Res(k)) => Some(k.clone()),
            _ => None,
        };
        let (rows, said) = (&self.files.rows, &self.said);
        let get = |i: usize| rows.get(&(i + skip)).map(|h| (h.clone(), find::marks(&h.name, said), when::say(h.when, now, off).0));
        let _ = self.s.res.show(&cx, &get, keep.as_deref(), calm);
        if self.files.no != self.search || self.files.total == 0 {
            return;
        }
        let (a, b) = self.s.res.span();
        for part in (a + skip) / PART..=(b + skip).max(1).min(self.files.total).saturating_sub(1) / PART {
            let from = part * PART;
            let whole = (from..(from + PART).min(self.files.total)).all(|i| self.files.rows.contains_key(&i));
            if !whole && self.files.done && self.files.asked.insert(part) {
                self.out.push(Out::Files(Ask { no: self.search, from: from.max(1), ..Ask::default() }));
            }
        }
    }

    // ---- the results by number: above the files, the files, under them

    pub fn res_len(&self) -> usize {
        self.head.len() + self.s.res.total + self.tail.len()
    }
    fn key_at(&self, i: usize) -> Option<Key> {
        let (h, n) = (self.head.len(), self.s.res.total);
        Some(Key::Res(if i < h {
            self.head[i].key.clone()
        } else if i < h + n {
            format!("f:{}", self.files.rows.get(&(i - h + self.lead as usize))?.path)
        } else {
            self.tail.get(i - h - n)?.key.clone()
        }))
    }
    pub fn number_of(&self, k: &Key) -> Option<usize> {
        let Key::Res(r) = k else { return None };
        let (h, n) = (self.head.len(), self.s.res.total);
        if let Some(i) = self.head.iter().position(|f| f.key == *r) {
            return Some(i);
        }
        if let Some(f) = self.s.res.files.iter().find(|f| f.key == *r) {
            return Some(h + f.i);
        }
        self.tail.iter().position(|f| f.key == *r).map(|i| h + n + i)
    }
    /// The light goes to this row, wherever it is; one that is not here yet is waited for.
    pub fn choose_at(&mut self, i: usize) {
        let i = i.min(self.res_len().saturating_sub(1));
        let (h, n) = (self.head.len(), self.s.res.total);
        let r = &self.s.res;
        let (y, high) = if i >= h && i < h + n {
            (r.fy + (i - h) as f32 * r.fh, r.fh)
        } else {
            let at = if i < h { i } else { i - n };
            r.rows.get(at).map(|x| (x.y, x.h)).unwrap_or((0.0, 0.0))
        };
        let pad = self.cx.z.p(22.0);
        let (at, view) = (r.list.y.to, r.list.h);
        let to = if i == 0 { 0.0 } else if y < at + pad { y - pad } else if y + high > at + view - pad { y + high - view + pad } else { at };
        if to != at {
            let cx = self.cx.clone();
            // a long way: only its last part is seen
            let how = if (to - at).abs() > 1.5 * view { How::Now } else { bez(170.0, 0.2, 0.9, 0.3, 1.0) };
            self.s.res.list.to(&cx.k, to, how);
            self.show_files(true);
            self.moving();
        }
        match self.key_at(i) {
            Some(k) => {
                self.want = None;
                self.set_cur(Some(k), By::Keys);
            }
            None => self.want = Some(i),
        }
    }
    /// So many rows are one page.
    pub fn res_page(&self) -> usize {
        ((self.s.res.list.h / self.s.res.fh) as usize).max(2) - 1
    }
    pub fn res_now(&self) -> Option<usize> {
        self.want.or_else(|| self.cur.as_ref().and_then(|k| self.number_of(k)))
    }

    /// (pictures and tests) what the search page holds, in numbers
    pub fn said_now(&self) -> String {
        format!("view {:?} kind {:?} head {} files {} rows {} light {:?} scroll {}", self.view, self.looks_for().0, self.head.len(), self.files.total, self.s.res.files.len(), self.res_now(), self.s.res.list.y.to)
    }

    fn use_row(&mut self, k: &Key) {
        self.use_row_as(k, false, false);
    }
    /// Enter; with Ctrl the place of the thing, with Shift as administrator.
    pub fn use_row_as(&mut self, k: &Key, ctrl: bool, shift: bool) {
        let Some(row) = self.res_row(k) else { return };
        match row {
            Row::App { id, .. } if ctrl => self.leave(Act::AppFolder(id)),
            Row::App { id, .. } if shift => self.leave(Act::LaunchAdmin(id)),
            Row::App { id, .. } => self.launch(&id, Some(k)),
            Row::File { hit, .. } if ctrl => self.leave(Act::ShowFile(hit.path)),
            Row::File { hit, .. } if shift && runs(&hit.path) => self.leave(Act::OpenFileAdmin(hit.path)),
            Row::File { hit, .. } => self.open_file(&hit.path),
            Row::Set { id, .. } if ctrl && rtbcore::startmenu::sets::page(id).is_some() => self.leave(Act::Page(id)),
            Row::Set { id, .. } => self.use_set(id),
            Row::Page { id, .. } => match rtbcore::setcat::toggle_state(id).filter(|_| !ctrl) {
                Some(on) => {
                    let key = format!("t:{id}");
                    let cx = self.cx.clone();
                    if let Some(n) = self.s.res.rows.iter_mut().find(|r| r.key == key).and_then(|r| r.knob.as_mut()) {
                        n.set(&cx, Ctl::Switch(!on), 200.0);
                    }
                    self.out.push(Out::Act(Act::Tool { id, page: false }));
                }
                None => self.leave(Act::Tool { id, page: true }),
            },
            Row::Window { hwnd, .. } => self.to_window(hwnd),
            Row::Day { .. } => {
                self.close();
                self.out.push(Out::Tell(Tell::Calendar));
            }
            Row::Web(q) => self.leave(Act::Web(q)),
            Row::Sum { copy, .. } => {
                self.out.push(Out::Clip(copy));
                let cx = self.cx.clone();
                let w = cx.z.bw;
                if let Some(r) = self.s.res.rows.iter_mut().find(|r| r.key == "calc") {
                    r.told(&cx, "Copied", "apps", w);
                }
                self.later(1.4, move |m| {
                    let cx = m.cx.clone();
                    if let Some(r) = m.s.res.rows.iter_mut().find(|r| r.key == "calc") {
                        r.told(&cx, "Copy", "ret", w);
                    }
                });
            }
        }
    }
    fn to_window(&mut self, h: isize) {
        self.close();
        self.out.push(Out::Tell(Tell::Window(h)));
    }

    // ---- small menus

    pub fn hide_pop(&mut self) {
        let was = self.pop.open;
        let cx = self.cx.clone();
        self.pop.hide(&cx);
        if self.pow {
            self.pow = false;
            self.foot_look();
        }
        self.pop_text = false;
        if was && self.open {
            self.region();
        }
    }
    fn region(&mut self) {
        let z = self.cx.z;
        let mut v = vec![R::new(0.0, 0.0, z.w, z.h)];
        if self.pop.open {
            v.push(self.pop.r);
        }
        self.out.push(Out::Region(v));
    }
    fn power_menu(&mut self) {
        if self.pop.open {
            return self.hide_pop();
        }
        let by = self.by;
        self.set_cur(Some(Key::Power), by);
        self.hide_tip();
        let items = [line("Lock", "lock", Do::Power("p-lock")), line("Sleep", "moon", Do::Power("p-sleep")), line("Restart", "restart", Do::Power("p-restart")), line("Shut down", "power", Do::Power("p-off"))];
        let cx = self.cx.clone();
        let (w, h) = Popup::size(&cx, &items, true);
        let f = &self.s.foot;
        let r = R::new((f.power.x + f.power.side - w).round(), (f.y + f.power.y - h - cx.z.p(8.0)).round(), w, h);
        if self.pop.show(&cx, &items, r, (0.9, 1.0)).is_ok() {
            self.pow = true;
            self.pop_for = Some(Key::Power);
            self.foot_look();
            if self.last_key {
                self.pop.pick(&cx, 0);
            }
            self.region();
        }
    }
    /// A small menu at a point; it turns to the other side where the screen ends.
    fn pop_at(&mut self, items: Vec<Option<Line>>, x: f32, y: f32) {
        // no line at the start or the end, never two
        let mut v: Vec<Option<Line>> = vec![];
        for i in items {
            if i.is_some() || v.last().is_some_and(|l| l.is_some()) {
                v.push(i);
            }
        }
        while v.last().is_some_and(|l| l.is_none()) {
            v.pop();
        }
        if v.is_empty() {
            return;
        }
        let cx = self.cx.clone();
        let (w, h) = Popup::size(&cx, &v, false);
        let (lo, hi) = self.sides();
        let edge = cx.z.p(8.0);
        let (up, down) = (-self.at.1 + edge, (self.place.mon.bottom - self.place.mon.top) as f32 - self.at.1 - edge);
        let (fx, fy) = (x + w > hi - edge, y + h > down);
        let r = R::new((if fx { x - w } else { x }).max(lo + edge).round(), (if fy { y - h } else { y }).max(up).round(), w, h);
        self.pop.at = (x, y);
        self.hide_tip();
        if self.pop.show(&cx, &v, r, (fx as u8 as f32, fy as u8 as f32)).is_ok() {
            if self.last_key {
                self.pop.pick(&cx, 0);
            }
            self.region();
        }
    }
    fn app_menu(&self, id: &str, source: AppSource) -> Vec<Option<Line>> {
        let path = self.data.apps.iter().find(|a| a.app.id == id).map_or("", |a| a.app.path.as_str());
        app_lines(id, source, favs::has(&self.favs, id), self.is_bar_pinned(id), path)
    }
    /// The one line a group's size is chosen on: a little picture of each.
    fn size_menu(&self, g: u32) -> Vec<Option<Line>> {
        let Some(x) = favs::group(&self.favs, g) else { return vec![] };
        let n = favs::size_now(x);
        vec![line("Size", "z4", Do::Grid(g, (n % favs::GRID.0 + 1, n / favs::GRID.0 + 1)))]
    }
    /// The cells a group covers on this page.
    pub fn span_of(&self, g: u32) -> Option<(usize, usize)> {
        favs::index_of_group(&self.favs, g).map(|i| favs::span_in(&self.favs[i], self.cx.z.cols))
    }
    fn group_menu(&self, g: u32) -> Vec<Option<Line>> {
        let mut v = vec![line("Open", "open", Do::OpenGroup(g)), line("Rename", "pen", Do::Rename(g)), None];
        v.extend(self.size_menu(g));
        v.extend([None, line("Ungroup", "ungroup", Do::Ungroup(g)), line("Remove from favourites", "starx", Do::RemoveGroup(g))]);
        v
    }
    /// The right-click menu of a thing; None: it has none.
    fn menu_of(&self, k: &Key) -> Option<Vec<Option<Line>>> {
        let file = |p: &str, rec: Option<&str>| {
            let mut v = vec![line("Open", "open", Do::OpenFile(p.into(), rec.unwrap_or("").into())), line("Show in folder", "folder", Do::ShowFile(p.into())), line("Copy path", "copy", Do::CopyPath(p.into()))];
            if rec.is_none() {
                v.insert(1, if runs(p) { line("Run as administrator", "shield", Do::AdminFile(p.into())) } else { line("Open with", "apps", Do::OpenWith(p.into())) });
            }
            if let Some(r) = rec {
                v.push(None);
                v.push(line("Remove from this list", "x", Do::DropRecent(r.into())));
            }
            v
        };
        Some(match k {
            Key::Tile(t) if t == "+" => return None,
            Key::Tile(t) => match t.split_at(2) {
                ("g:", g) => self.group_menu(g.parse().ok()?),
                (_, id) => self.app_menu(id, AppSource::Tile),
            },
            Key::Name(g) => self.group_menu(*g),
            Key::Place(g, p) if p == MORE || p == ADD => self.group_menu(*g),
            Key::Place(g, id) => self.app_menu(id, AppSource::Group(*g, self.view == View::Home && self.group.is_none())),
            Key::Inside(id) => self.app_menu(id, AppSource::Group(self.group?, false)),
            Key::CPlace(_, p) if p == MORE => return None,
            Key::CPlace(_, id) | Key::Det(id) => self.app_menu(id, AppSource::Category),
            Key::App(id) => self.app_menu(id, AppSource::Tile),
            Key::Rec(r) | Key::RecAll(r) => match &self.recent.iter().find(|x| x.key == *r)?.r.kind {
                RecentKind::App(id) => self.app_menu(id, AppSource::Recent(r)),
                RecentKind::File { path, .. } => file(path, Some(r)),
            },
            Key::Res(_) => match &self.res_row(k)? {
                Row::App { id, .. } => self.app_menu(id, AppSource::Search),
                Row::File { hit, .. } if hit.folder => vec![line("Open", "open", Do::OpenFile(hit.path.clone(), String::new())), line("Show in folder", "folder", Do::ShowFile(hit.path.clone())), line("Copy path", "copy", Do::CopyPath(hit.path.clone()))],
                Row::File { hit, .. } => file(&hit.path, None),
                Row::Window { hwnd, .. } => vec![line("Switch to", "open", Do::Window(*hwnd)), line("Close window", "x", Do::CloseWindow(*hwnd))],
                Row::Page { id, .. } => vec![line(if rtbcore::setcat::is_toggle(id) { "Open its page" } else { "Open" }, "open", Do::Tool(id))],
                Row::Set { id, .. } if rtbcore::startmenu::sets::page(id).is_some() => vec![line("Open its page", "open", Do::Page(id))],
                _ => return None,
            },
            _ => return None,
        })
    }
    /// `at`: the pointer; None: the middle of the thing (by key).
    pub fn context(&mut self, k: &Key, at: Option<(f32, f32)>) -> bool {
        let Some(m) = self.menu_of(k) else {
            self.hide_pop();
            return false;
        };
        let by = if at.is_some() { By::Mouse } else { By::Keys };
        self.set_cur(Some(k.clone()), by);
        self.pop_for = Some(k.clone());
        let (x, y) = at.or_else(|| self.item(k).map(|i| (i.r.cx(), i.r.cy()))).unwrap_or((0.0, 0.0));
        self.pop_at(m, x, y);
        true
    }
    /// The menu of a text field.
    pub fn text_menu(&mut self, x: f32, y: f32, can_paste: bool) {
        let e = if self.s.home.name.focus { &self.s.home.name } else { &self.s.search.edit };
        let (sel, any, un) = (e.f.has_sel(), !e.text().is_empty(), e.can_undo());
        let one = |w: &str, s: &'static str, a: Do, on: bool| Some(Line { words: w.into(), sign: s, act: a, tick: false, off: !on });
        let v = vec![one("Undo", "undo", Do::Undo, un), None, one("Cut", "cut", Do::Cut, sel), one("Copy", "copy", Do::Copy, sel), one("Paste", "paste", Do::Paste, can_paste), None, one("Select all", "all", Do::All, any)];
        self.pop_at(v, x, y);
        self.pop_text = true;
    }
    /// A line of the small menu was chosen.
    pub fn run_line(&mut self, i: usize) {
        let Some(l) = self.pop.lines.get(i).cloned() else { return };
        if l.off {
            return;
        }
        let at = self.pop.at;
        let from = self.pop_for.clone();
        let chosen = self.pop.chosen();
        self.hide_pop();
        match l.act {
            Do::Launch(id) => self.launch(&id, from.as_ref()),
            Do::Admin(id) => self.leave(Act::LaunchAdmin(id)),
            Do::Folder(id) => self.leave(Act::AppFolder(id)),
            Do::Uninstall(id) => self.leave(Act::Uninstall(id)),
            Do::ShowFile(p) => self.leave(Act::ShowFile(p)),
            Do::CopyPath(p) => self.out.push(Out::Clip(p)),
            Do::AdminFile(p) => self.leave(Act::OpenFileAdmin(p)),
            Do::OpenWith(p) => self.leave(Act::OpenWith(p)),
            Do::Tool(id) => self.leave(Act::Tool { id, page: true }),
            Do::Page(id) => self.leave(Act::Page(id)),
            Do::Window(h) => self.to_window(h),
            Do::CloseWindow(h) => {
                self.out.push(Out::Act(Act::CloseWindow(h)));
                self.wins.retain(|w| w.hwnd != h);
                self.results();
            }
            Do::OpenFile(p, _) => self.open_file(&p),
            Do::DropRecent(r) => self.drop_recent(&r),
            Do::TakeOut(id) => {
                self.keep(0, None, None);
                let v = favs::take_out(&self.favs, &id);
                self.change_favs(v, None);
            }
            Do::RemoveApp(id) => {
                self.keep(0, None, None);
                let v = favs::remove_app(&self.favs, &id);
                self.change_favs(v, None);
            }
            Do::AddFav(id) => {
                let v = favs::add(&self.favs, &id, None);
                self.change_favs(v, None);
            }
            Do::PinBar(id, pin) => {
                if pin {
                    if !self.is_bar_pinned(&id) {
                        self.bar_pins.push(id.clone());
                    }
                } else {
                    self.bar_pins.retain(|p| p != &id);
                }
                self.out.push(Out::Tell(Tell::PinBar(id, pin)));
            }
            Do::Sizes(g) => {
                let m = self.size_menu(g);
                self.pop_at(m, at.0, at.1);
            }
            Do::Cats(id) => {
                let now = self.data.apps.iter().find(|a| a.app.id == id).map(|a| a.cat);
                let v = CATS.iter().map(|(c, _, n)| Some(Line { words: (*n).into(), sign: "folder", act: Do::SetCat(id.clone(), *c), tick: now == Some(*c), off: false })).collect();
                self.pop_at(v, at.0, at.1);
            }
            Do::SetCat(id, c) => self.move_cat(&id, c),
            Do::OpenGroup(g) => self.open_group(g, false),
            Do::Rename(g) => self.open_group(g, true),
            Do::Grid(g, _) => {
                if let Some(to) = chosen {
                    let v = favs::set_size(&self.favs, g, (to.1 - 1) * favs::GRID.0 + to.0 - 1, self.cx.z.cols);
                    if v != self.favs {
                        self.keep(0, None, None);
                        self.change_favs(v, None);
                    }
                }
            }
            Do::Ungroup(g) => {
                self.keep(0, None, None);
                let v = favs::ungroup(&self.favs, g);
                self.change_favs(v, None);
            }
            Do::RemoveGroup(g) => {
                self.keep(0, None, None);
                let v = favs::remove_group(&self.favs, g);
                self.change_favs(v, None);
            }
            Do::Power(id) => self.power(id),
            Do::Undo => self.edit(|e| e.undo(true)),
            Do::Cut => {
                let s = self.field().f.selected();
                self.out.push(Out::Clip(s));
                self.edit(|e| e.insert("", false));
            }
            Do::Copy => {
                let s = self.field().f.selected();
                self.out.push(Out::Clip(s));
            }
            Do::Paste => self.out.push(Out::Paste),
            Do::All => {
                let cx = self.cx.clone();
                self.field().all(&cx);
            }
        }
    }
    fn leave(&mut self, a: Act) {
        self.out.push(Out::Act(a));
        self.close();
    }
    pub fn resize(&mut self, g: u32, to: (usize, usize)) {
        let v = favs::set_span(&self.favs, g, to, false, self.cx.z.cols);
        if v != self.favs {
            self.keep(0, None, None);
            self.change_favs(v, None);
        }
    }
    /// The field letters go to.
    pub fn field(&mut self) -> &mut super::edit::Edit {
        if self.s.home.name.focus { &mut self.s.home.name } else { &mut self.s.search.edit }
    }
    /// A change of the text; the page follows it.
    pub fn edit(&mut self, f: impl FnOnce(&mut super::edit::Edit) -> bool) {
        let name = self.s.home.name.focus;
        let new = f(self.field());
        let cx = self.cx.clone();
        self.field().show(&cx);
        if new && !name {
            if self.by == By::Keys {
                self.set_cur(None, By::None);
            }
            self.typed();
        }
    }

    // ---- categories

    fn put_cat(&mut self, id: &str, c: Cat, hand: bool) {
        if let Some(a) = Arc::make_mut(&mut self.data).apps.iter_mut().find(|a| a.app.id == id) {
            (a.cat, a.hand) = (c, hand);
        }
        self.late.retain(|x| x != id);
        if hand {
            self.late.push(id.to_string());
        }
        let (cx, d) = (self.cx.clone(), self.data.clone());
        let _ = self.s.all.categories(&cx, &d, &self.late);
        if let Some(c) = self.cat {
            let _ = self.s.all.detail(&cx, &d, c);
            self.mark_favs();
        }
        self.after_change();
    }
    pub fn move_cat(&mut self, id: &str, c: Cat) {
        let Some((old, hand)) = self.data.apps.iter().find(|a| a.app.id == id).map(|a| (a.cat, a.hand)) else { return };
        if old == c {
            return;
        }
        self.keep(2, None, Some((id.to_string(), old, hand)));
        self.put_cat(id, c, true);
        self.out.push(Out::Act(Act::MoveCat { id: id.to_string(), cat: c }));
        // the card shows that it took it
        let cx = self.cx.clone();
        if let Some(x) = self.s.all.cards.iter_mut().find(|x| x.cat == c) {
            x.root.go(&cx.k, P::S, 1.03, bez(300.0, 0.3, 1.5, 0.5, 1.0));
        }
        self.later(0.42, move |m| {
            let cx = m.cx.clone();
            if let Some(x) = m.s.all.cards.iter_mut().find(|x| x.cat == c) {
                x.root.go(&cx.k, P::S, 1.0, bez(300.0, 0.3, 1.5, 0.5, 1.0));
            }
        });
    }

    // ---- scrolling

    pub fn scroll_by(&mut self, l: List, d: f32) {
        let cx = self.cx.clone();
        let y = self.list(l).0.y.to + d;
        self.scroll_mut(l).to(&cx.k, y, How::Spring(30.0, 1.0));
        if l == List::Res {
            self.show_files(true);
        }
        self.hide_tip();
        self.moving();
    }
    /// While a list moves, what is under the mouse and the letter follow it.
    fn moving(&mut self) {
        if self.scrolling {
            return;
        }
        self.scrolling = true;
        self.later(0.04, |m| {
            m.scrolling = false;
            if m.view == View::Res {
                m.show_files(true);
            }
            m.under_mouse();
            m.foot_look();
            if m.list_now().is_some_and(|l| m.list(l).0.y.moving()) {
                m.moving();
            }
        });
    }
    fn under_mouse(&mut self) {
        if self.last_key || self.by == By::Keys || self.hold.is_some() || self.pop.open || !self.open {
            return;
        }
        let Some(l) = self.list_now() else { return };
        let (x, y) = self.mouse;
        if !self.window(l).has(x, y) {
            return;
        }
        // where the list is at this moment, not where it goes
        let d = self.list(l).0.y.to - self.list(l).0.y.now();
        let Some(i) = self.items().into_iter().rev().find(|i| i.list == Some(l) && i.r.has(x, y - d)) else { return };
        if l == List::Res {
            self.hero_hover(self.hero_at(&i, x, y - d));
        }
        if self.cur.as_ref() != Some(&i.key) {
            self.set_cur(Some(i.key), By::Mouse);
        }
    }
    pub fn reveal(&mut self, i: &It) {
        let Some(l) = i.list else { return };
        let (w, pad) = (self.window(l), self.cx.z.p(22.0));
        let y = self.list(l).0.y.to;
        let to = if i.r.y < w.y + pad { y + i.r.y - w.y - pad } else if i.r.b() > w.b() - pad { y + i.r.b() - w.b() + pad } else { return };
        let cx = self.cx.clone();
        self.scroll_mut(l).to(&cx.k, to, bez(170.0, 0.2, 0.9, 0.3, 1.0));
        self.foot_look();
    }
    pub fn key_to(&mut self, i: &It) {
        self.set_cur(Some(i.key.clone()), By::Keys);
        self.reveal(i);
    }

    /// The first result, what Enter opens.
    pub fn first_found(&self) -> Option<Key> {
        self.key_at(0)
    }
    pub fn take_swallow(&mut self) -> bool {
        std::mem::take(&mut self.swallow)
    }
    pub fn swallow(&mut self) {
        self.swallow = true;
    }
}

/// A file that can run as administrator.
fn runs(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|x| ["exe", "msi", "bat", "cmd", "lnk", "com", "msc"].iter().any(|e| x.1.eq_ignore_ascii_case(e)))
}
/// The sign of a page of Windows Settings.
fn page_sign(id: &str) -> &'static str {
    match rtbcore::setcat::section(id) {
        "System" => "display",
        "Bluetooth and devices" => "bt",
        "Network and internet" => "wifi",
        "Personalization" => "image",
        "Apps" => "apps",
        "Accounts" => "user",
        "Time and language" => "clock",
        "Windows Update" => "update",
        "Accessibility" => "eye",
        "Privacy and security" => "shield",
        _ => "gear",
    }
}

/// The sizes for this place.
pub fn sizes(p: &Place) -> Sz {
    Sz::new((p.work.right - p.work.left) as f32, (p.work.bottom - p.work.top) as f32, p.scale)
}

impl It {
    pub fn group(&self) -> u8 {
        self.g
    }
    pub fn block(&self) -> u8 {
        self.b
    }
    pub fn stop(&self) -> u8 {
        self.tab
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_menus_keep_pin_states_and_source_actions_separate() {
        let path = r"C:\Apps\app.exe";
        let search = app_lines("app", AppSource::Search, true, false, path);
        assert_eq!(search, [
            line("Open", "open", Do::Launch("app".into())),
            None,
            line("Unpin from Start", "unpin", Do::RemoveApp("app".into())),
            line("Pin to taskbar", "pin", Do::PinBar("app".into(), true)),
            line("Copy path", "copy", Do::CopyPath(path.into())),
            None,
            line("Uninstall", "trash", Do::Uninstall("app".into())),
        ]);
        for (source, extra) in [
            (AppSource::Tile, None),
            (AppSource::Category, Some(Do::Cats("app".into()))),
            (AppSource::Recent("r"), Some(Do::DropRecent("r".into()))),
            (AppSource::Group(7, true), Some(Do::Sizes(7))),
            (AppSource::Group(7, false), Some(Do::TakeOut("app".into()))),
        ] {
            let lines: Vec<_> = app_lines("app", source, false, true, "").into_iter().flatten().map(|l| l.act).collect();
            assert!(lines.contains(&Do::Admin("app".into())) && lines.contains(&Do::Folder("app".into())));
            assert!(lines.contains(&Do::AddFav("app".into())) && lines.contains(&Do::PinBar("app".into(), false)));
            assert!(!lines.iter().any(|l| matches!(l, Do::CopyPath(_))));
            assert!(extra.is_none_or(|a| lines.contains(&a)));
        }
    }

    // A real compositor on a never-shown window. Inspect the outgoing actions without executing them.
    #[test]
    fn best_match_buttons_and_keyboard_share_one_search_result() {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::core::{Interface, w};

        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let dev = Box::leak(Box::new(Dev::new().unwrap()));
        let comp = crate::gfx::compositor().unwrap().cast::<ICompositorDesktopInterop>().unwrap();
        for (dark, scale) in [(false, 1.0), (true, 1.5)] {
            let wnd = unsafe { CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap() };
            let target = unsafe { comp.CreateDesktopWindowTarget(wnd, true).unwrap() };
            let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
            let place = Place { mon, work: mon, scale, start: RECT::default() };
            let look = Look { dark, accent: 0x387BDF, blur: false, motion: false, liquid: false };
            let mut m = Menu::new(dev, look, place, target, wnd, Arc::new(|_, _| None), || {}, None).unwrap();
            m.open = true;
            m.view = View::Res;
            m.head = ["app", "second"].map(|id| m.face(&Row::App { id: id.into(), marks: vec![] }, false, 0, 0)).into();
            m.head[0].words = "Very long name ".repeat(15);
            m.s.res.fill(&m.cx, &ResView { head: &m.head, top: true, files: 0, words: "", tail: &[], none: None }).unwrap();
            let first = Key::Res("a:app".into());
            let row = m.item(&first).unwrap();
            assert!(m.s.res.rows[0].cut());
            let y = row.r.cy();
            let point = |a| {
                let xs: Vec<_> = (0..row.r.w as i32).map(|x| row.r.x + x as f32).filter(|&x| m.hero_at(&row, x, y) == Some(a)).collect();
                assert!(xs.len() as f32 > 100.0 * scale);
                xs[xs.len() / 2]
            };
            let (admin, folder) = (point(HeroAction::Admin), point(HeroAction::Folder));
            assert!(admin > row.r.cx() && admin < folder);
            assert_eq!(m.hero_at(&row, admin, row.r.y), None);
            assert_eq!(m.s.res.rows[1].hero_at(admin - row.r.x, m.s.res.rows[1].h / 2.0), None);
            // Reusing the same app row in the Apps filter removes both buttons. Returning restores them.
            for top in [false, true] {
                m.s.res.fill(&m.cx, &ResView { head: &m.head, top, files: 0, words: "", tail: &[], none: None }).unwrap();
                let current = m.item(&first).unwrap();
                assert_eq!(m.hero_at(&current, admin, current.r.cy()), top.then_some(HeroAction::Admin));
            }
            for pin in [true, false] {
                m.right_up(admin, y, false);
                assert!(m.pop.open);
                assert!(!m.pop.lines.iter().any(|l| matches!(l.act, Do::Admin(_) | Do::Folder(_))));
                let i = m.pop.lines.iter().position(|l| l.act == Do::PinBar("app".into(), pin)).unwrap();
                m.run_line(i);
                assert_eq!(m.is_bar_pinned("app"), pin);
                assert!(matches!(m.out.last(), Some(Out::Tell(Tell::PinBar(id, p))) if id == "app" && *p == pin));
            }
            m.mouse_down(admin, y, 1, false);
            m.mouse_up(folder, y);
            assert!(!m.out.iter().any(|o| matches!(o, Out::Act(_))));
            for (x, expected) in [(admin, Act::LaunchAdmin("app".into())), (folder, Act::AppFolder("app".into())), (row.r.cx(), Act::Launch("app".into()))] {
                m.open = true;
                m.out.clear();
                m.mouse_move(x, y);
                m.mouse_down(x, y, 1, false);
                assert_eq!(m.cur, Some(first.clone()));
                m.mouse_up(x, y);
                assert!(!m.open);
                assert_eq!(m.out.iter().filter_map(|o| if let Out::Act(a) = o { Some(a) } else { None }).collect::<Vec<_>>(), [&expected]);
            }
            m.open = true;
            m.out.clear();
            m.choose_at(0);
            for (key, i) in [(0x28, 1), (0x26, 0)] {
                assert!(m.key(key, false, false, false));
                assert_eq!(m.res_now(), Some(i));
            }
            assert!(m.key(0x0D, false, false, false));
            assert!(m.out.iter().any(|o| matches!(o, Out::Act(Act::Launch(id)) if id == "app")));
            drop(m);
            unsafe { DestroyWindow(wnd).unwrap() };
        }
    }
}
