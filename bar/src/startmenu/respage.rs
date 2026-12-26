//! The page of the search's results: the row of filters, the best hits, and under them the files, a list without an end
//! of which only the rows on the screen exist.
use super::icons::{Icon, Pict};
use super::pages::{Bar, Page, Sign};
use super::parts::*;
use super::scene::*;
use super::text::{Label, Sty};
use crate::gfx::R;
use rtbcore::startmenu::files::is_picture;
use rtbcore::startmenu::find::{FileHit, KINDS, Kind, Row};
use std::cell::RefCell;
use windows::UI::Composition::VisualCollection;
use windows::core::Result;

/// The filters stand above the list, so high.
pub const HEAD: f32 = 42.0;
/// So many rows a list has at most: beyond, the numbers of the compositor are too coarse for whole pixels.
pub const MOST: usize = 200_000;

/// Mouse targets inside a single keyboard result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeroAction {
    Admin,
    Folder,
}

struct Hero {
    buttons: [Btn; 2],
    hot: Option<HeroAction>,
}

impl Hero {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<Self> {
        let look = BtnLook { h: 34.0, pad: (12.0, 14.0), gap: 7.0, sign: 17.0, weight: 600, rad: 17.0, ink: |t| (t.acc, t.tx) };
        let button = |sign, words| Btn::new(cx, Some(sign), Some(words), &look, Some(cx.t.fill2), into);
        Ok(Self { buttons: [button("shield", "Run as admin")?, button("folder", "Open folder")?], hot: None })
    }
    fn place(&mut self, cx: &Cx, right: f32, h: f32) -> f32 {
        let mut end = right;
        for b in self.buttons.iter_mut().rev() {
            b.at(cx, end - b.w, ((h - b.h) / 2.0).round());
            end = b.x - cx.z.p(8.0);
        }
        right - self.buttons[0].x
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        for (i, b) in self.buttons.iter_mut().enumerate() {
            b.tint(cx, ms);
            if let Some(back) = &mut b.back {
                let hot = self.hot.is_some_and(|a| a as usize == i);
                back.fill.go(&cx.k, if hot { cx.t.acc(0.24) } else { cx.t.fill2 }, ms);
            }
        }
    }
}

pub struct ResRow {
    pub key: String,
    pub row: Row,
    pub root: Node,
    pub wrap: Node,
    pub icon: Icon,
    label: Label,
    pub full: String,
    marks: Vec<usize>,
    sub: Option<Label>,
    hint: Option<(Node, Label, Icon)>,
    hero: Option<Hero>,
    pub knob: Option<Knob>,
    kids: VisualCollection,
    pub top: bool,
    pub y: f32,
    pub h: f32,
    on: bool,
    pub err: bool,
}

/// What a result row says, made by the menu from its data.
pub struct ResFace {
    pub key: String,
    pub row: Row,
    pub pict: Pict,
    pub words: String,
    pub marks: Vec<usize>,
    pub sub: Option<String>,
    pub hint: Option<(&'static str, &'static str)>,
    pub ctl: Option<rtbcore::startmenu::Ctl>,
    pub gap: bool,
}

impl ResRow {
    fn new(cx: &Cx, f: &ResFace, w: f32, into: &VisualCollection) -> Result<ResRow> {
        let k = &cx.k;
        let (root, rc) = Node::group(k)?;
        let (wrap, kids) = Node::group(k)?;
        rc.InsertAtTop(&wrap.v)?;
        into.InsertAtTop(&root.v)?;
        let icon = Icon::new(k, &cx.ic, f.pict.clone(), false, Some(cx.t.tx2))?;
        kids.InsertAtTop(&icon.visual())?;
        // (its letters have two colours: a whole picture, not a shape)
        let mut label = Label::new(k, cx.t.tx)?;
        label.pic = Pic::new(k, None)?;
        kids.InsertAtTop(&label.pic.sprite)?;
        let _ = w;
        Ok(ResRow { key: f.key.clone(), row: f.row.clone(), root, wrap, icon, label, full: String::new(), marks: vec![], sub: None, hint: None, hero: None, knob: None, kids, top: false, y: 0.0, h: 0.0, on: false, err: false })
    }
    fn set(&mut self, cx: &Cx, f: &ResFace, top: bool, w: f32, h: f32, fresh: bool) -> Result<()> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let was = self.top;
        self.row = f.row.clone();
        self.top = top;
        self.h = h;
        self.wrap.pivot(w / 2.0, h / 2.0);
        self.icon.change(f.pict.clone());
        let how = if fresh { How::Now } else { ease(200.0) };
        let mid = z.p(16.0) + z.p(40.0) / 2.0;
        let sign = matches!(f.pict, Pict::Sign(_));
        let side = match (sign, top) {
            (true, true) => 27.0,
            (true, false) => 21.0,
            (false, true) => 40.0,
            _ => 26.0,
        };
        self.icon.place(mid, h / 2.0, z.p(side), how);
        self.icon.ink(if top { t.acc } else { t.tx2 }, 200.0);
        // what stands at the right end first: it decides how much room the words have
        let right = w - z.p(16.0);
        let lh = |s: f32| (1.33 * s).round();
        if let (Some(c), None) = (f.ctl, &self.knob) {
            self.knob = Knob::new(cx, c, right, h, &self.kids)?;
        } else if let (Some(c), Some(n)) = (f.ctl, &mut self.knob) {
            if was != top {
                n.off();
                self.knob = Knob::new(cx, c, right, h, &self.kids)?;
            } else {
                n.set(cx, c, 200.0);
            }
        }
        let mut used = self.knob.as_ref().map(|n| n.width(cx) + z.p(14.0)).unwrap_or(0.0);
        // Rows are reused when the query changes. A promoted app trades its hint for buttons.
        if top && matches!(f.row, Row::App { .. }) {
            if let Some((n, ..)) = self.hint.take() {
                n.off();
            }
            if self.hero.is_none() {
                self.hero = Some(Hero::new(cx, &self.kids)?);
            }
            if let Some(hero) = &mut self.hero {
                used += hero.place(cx, right, h);
            }
        } else if let Some(hero) = self.hero.take() {
            for b in hero.buttons {
                b.root.off();
            }
        }
        if let Some((words, sign)) = f.hint.filter(|_| self.hero.is_none()) {
            if self.hint.is_none() {
                let (mut n, c) = Node::group(k)?;
                self.kids.InsertAtTop(&n.v)?;
                n.go(k, P::O, self.on as u8 as f32, How::Now);
                let l = Label::new(k, t.tx2)?;
                let i = Icon::new(k, &cx.ic, Pict::SignW(sign, 17), false, Some(t.tx2))?;
                c.InsertAtTop(&l.pic.sprite)?;
                c.InsertAtTop(&i.visual())?;
                self.hint = Some((n, l, i));
            }
            self.say(cx, words, sign, w);
        }
        if f.sub.is_none()
            && let Some(l) = self.sub.take()
        {
            l.pic.n.off();
        }
        if let Some(s) = &f.sub
            && !self.err
        {
            let l = match &mut self.sub {
                Some(l) => l,
                None => {
                    let l = Label::new(k, t.tx2)?;
                    self.kids.InsertAtTop(&l.pic.sprite)?;
                    self.sub.insert(l)
                }
            };
            let st = Sty::new(0.9 * z.fs, 400, lh(0.9 * z.fs));
            l.set(k, s, &st, (w * if top { 0.5 } else { 0.4 }).round());
            used += l.w + z.p(14.0);
        }
        self.sub_at(cx, w, How::Now);
        // the words
        let size = z.fs * if top { 1.3 } else { 1.06 };
        let mut st = Sty::new(size, if top { 600 } else { 400 }, lh(size));
        if top {
            st = st.display();
        }
        let left = z.p(16.0) + z.p(40.0) + z.p(14.0);
        let hint = self.hint.as_ref().map(|h| h.1.w + z.p(22.0 + 14.0)).unwrap_or(0.0);
        let room = right - left - used - hint - z.p(8.0) - z.p(14.0);
        (self.full, self.marks) = (f.words.clone(), f.marks.clone());
        self.label.set_marked(k, &f.words, &st, room, &f.marks, Some((t.tx, t.acc)));
        self.label.place(k, left, ((h - st.lh) / 2.0).round(), How::Now);
        if was != top && !fresh {
            // the letters grow out of their old size
            let (ph, r) = (self.label.pic.size.1 as f32, if top { 1.06 / 1.3 } else { 1.3 / 1.06 });
            self.label.pic.n.pivot(2.0, ph / 2.0);
            self.label.pic.n.start(k, P::S, Some(r), 1.0, ease(200.0));
        }
        Ok(())
    }
    fn say(&mut self, cx: &Cx, words: &str, sign: &'static str, w: f32) {
        let (k, z) = (&cx.k, &cx.z);
        let Some((n, l, i)) = &mut self.hint else { return };
        let size = 0.92 * z.fs;
        let lh = (1.33 * size).round();
        l.set(k, words, &Sty::new(size, 400, lh), 1e4);
        i.change(Pict::SignW(sign, 17));
        let side = z.p(16.0);
        let all = (l.w + z.p(6.0) + side).ceil();
        l.place(k, 0.0, ((self.h - lh) / 2.0).round(), How::Now);
        i.place(all - side / 2.0, ((self.h - side) / 2.0).round() + side / 2.0, side, How::Now);
        let x = w - z.p(16.0) - all;
        n.go(k, P::X, x + if self.on { 0.0 } else { z.p(6.0) }, How::Now);
    }
    fn sub_at(&mut self, cx: &Cx, w: f32, how: How) {
        let z = &cx.z;
        let hint = self.hint.as_ref().filter(|_| self.on).map(|h| (h.1.w + z.p(6.0) + z.p(16.0)).ceil() + z.p(14.0)).unwrap_or(0.0);
        if let Some(l) = &mut self.sub {
            let lh = (1.33 * 0.9 * z.fs).round();
            l.place(&cx.k, (w - z.p(16.0) - hint - l.w).round(), ((self.h - lh) / 2.0).round(), how);
        }
    }
    pub fn hover(&mut self, cx: &Cx, on: bool, w: f32) {
        self.on = on;
        if !on {
            self.hero_hover(cx, None);
        }
        let (k, z) = (&cx.k, &cx.z);
        if let Some((n, l, _)) = &mut self.hint {
            let x = w - z.p(16.0) - (l.w + z.p(6.0) + z.p(16.0)).ceil();
            n.go(k, P::O, on as u8 as f32, ease(140.0));
            n.go(k, P::X, x + if on { 0.0 } else { z.p(6.0) }, ease(220.0));
        }
        if let Some(n) = &mut self.knob {
            n.hover(cx, on);
        }
        self.sub_at(cx, w, ease(220.0));
    }
    pub fn hero_at(&self, x: f32, y: f32) -> Option<HeroAction> {
        let buttons = &self.hero.as_ref()?.buttons;
        [HeroAction::Admin, HeroAction::Folder].into_iter().find(|&a| {
            let b = &buttons[a as usize];
            R::new(b.x, b.y, b.w, b.h).has(x, y)
        })
    }
    pub fn hero_hover(&mut self, cx: &Cx, hot: Option<HeroAction>) {
        if let Some(hero) = &mut self.hero && hero.hot != hot {
            hero.hot = hot;
            hero.tint(cx, 130.0);
        }
    }
    pub fn press(&mut self, cx: &Cx, on: bool, action: Option<HeroAction>) {
        if let Some(hero) = &mut self.hero {
            if let Some(a) = action.filter(|_| on) {
                hero.buttons[a as usize].press(cx, true);
                return;
            }
            if !on {
                for b in &mut hero.buttons {
                    b.press(cx, false);
                }
            }
        }
        self.wrap.go(&cx.k, P::S, if on { 0.955 } else { 1.0 }, if on { PRESS } else { LETGO });
        if let Some(n) = &mut self.knob {
            n.press(cx, on);
        }
    }
    /// The sum was copied: the row says so for a moment.
    pub fn told(&mut self, cx: &Cx, words: &str, sign: &'static str, w: f32) {
        self.say(cx, words, sign, w);
        if let Some((n, ..)) = &mut self.hint {
            n.start(&cx.k, P::O, Some(0.0), 1.0, ease(140.0));
        }
    }
    pub fn missing(&mut self, cx: &Cx, words: &str, w: f32) {
        self.err = true;
        let size = 0.9 * cx.z.fs;
        if let Some(l) = &mut self.sub {
            l.set(&cx.k, words, &Sty::new(size, 400, (1.33 * size).round()), (w * 0.4).round());
            l.pic.color(&cx.k, cx.t.danger, 150.0);
        }
        self.sub_at(cx, w, How::Now);
        shake(cx, &mut self.wrap);
    }
    pub fn cut(&self) -> bool {
        self.label.cut
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.icon.ink(if self.top { t.acc } else { t.tx2 }, ms);
        if let Some(l) = &mut self.sub {
            l.pic.color(k, if self.err { t.danger } else { t.tx2 }, ms);
        }
        if let Some((_, l, i)) = &mut self.hint {
            l.pic.color(k, t.tx2, ms);
            i.ink(t.tx2, ms);
        }
        if let Some(hero) = &mut self.hero {
            hero.tint(cx, ms);
        }
        if let Some(n) = &mut self.knob {
            n.tint(cx, ms);
        }
    }
}


// ---------------------------------------------------------------------------------------------------------------
// one file

/// "12 KB", "3.4 MB"
pub fn size_words(b: u64) -> String {
    let (mut v, mut i) = (b as f64 / 1024.0, 0);
    while v >= 1000.0 && i < 3 {
        v /= 1024.0;
        i += 1;
    }
    let u = ["KB", "MB", "GB", "TB"][i];
    if i == 0 { format!("{} KB", v.ceil() as u64) } else if v < 10.0 { format!("{v:.1} {u}") } else { format!("{v:.0} {u}") }
}

/// Which picture a file gets: its own for programs, shortcuts, folders and images; else the one all of its kind share.
pub fn file_pict(h: &FileHit) -> Pict {
    let ext = h.name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    let own = is_picture(&h.name) || matches!(ext.as_str(), "exe" | "lnk" | "url" | "cur" | "ani" | "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v" | "wmv");
    Pict::App(if h.folder { "ext:/".into() } else if own { format!("file:{}", h.path) } else { format!("ext:{ext}") })
}

/// The folder, as long as it fits: its drive always, then its end ("D:\…\Thesis\Figures").
pub fn dir_words(k: &Kit, dir: &str, st: &Sty, room: f32) -> String {
    if super::text::width(k, dir, st) <= room {
        return dir.to_string();
    }
    let parts: Vec<&str> = dir.split('\\').filter(|p| !p.is_empty()).collect();
    for from in 2..parts.len() {
        let s = format!("{}\\\u{2026}\\{}", parts[0], parts[from..].join("\\"));
        if super::text::width(k, &s, st) <= room {
            return s;
        }
    }
    match (parts.first(), parts.last()) {
        (Some(a), Some(b)) if parts.len() > 1 => format!("{a}\\\u{2026}\\{b}"),
        _ => dir.to_string(),
    }
}

pub struct FileRow {
    pub key: String,
    /// its number among the files
    pub i: usize,
    pub hit: FileHit,
    pub root: Node,
    pub wrap: Node,
    pub icon: Icon,
    name: Label,
    dir: Label,
    size: Label,
    when: Label,
    pub y: f32,
    pub err: bool,
}

impl FileRow {
    fn new(cx: &Cx, h: &FileHit, into: &VisualCollection) -> Result<FileRow> {
        let k = &cx.k;
        let (root, rc) = Node::group(k)?;
        let (wrap, c) = Node::group(k)?;
        rc.InsertAtTop(&wrap.v)?;
        into.InsertAtTop(&root.v)?;
        let icon = Icon::new(k, &cx.ic, file_pict(h), false, None)?;
        c.InsertAtTop(&icon.visual())?;
        let mut name = Label::new(k, cx.t.tx)?;
        name.pic = Pic::new(k, None)?;
        let (dir, size, when) = (Label::new(k, cx.t.tx2)?, Label::new(k, cx.t.tx2)?, Label::new(k, cx.t.tx2)?);
        for l in [&name, &dir, &size, &when] {
            c.InsertAtTop(&l.pic.sprite)?;
        }
        Ok(FileRow { key: String::new(), i: 0, hit: FileHit::default(), root, wrap, icon, name, dir, size, when, y: -1.0, err: false })
    }
    fn set(&mut self, cx: &Cx, i: usize, key: &str, h: &FileHit, marks: &[usize], when: &str, high: f32) {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let w = z.bw;
        self.i = i;
        if self.key != key {
            self.key = key.to_string();
            self.icon.change(file_pict(h));
            if std::mem::take(&mut self.err) {
                self.when.pic.color(k, t.tx2, 0.0);
            }
        }
        self.hit = h.clone();
        self.wrap.pivot(w / 2.0, high / 2.0);
        self.icon.place(z.p(16.0) + z.p(40.0) / 2.0, (high / 2.0).round(), z.p(24.0), How::Now);
        let lh = |s: f32| (1.33 * s).round();
        let small = Sty::new(0.9 * z.fs, 400, lh(0.9 * z.fs));
        let y = ((high - small.lh) / 2.0).round();
        // three columns of their own at the right: when, how big, where
        let (end, cw, cs) = (w - z.p(16.0), z.p(80.0), z.p(62.0));
        self.when.set(k, when, &small.right(), cw);
        self.when.place(k, end - cw, y, How::Now);
        self.size.set(k, &h.size.map(size_words).unwrap_or_default(), &small.right(), cs);
        self.size.place(k, end - cw - z.p(12.0) - cs, y, How::Now);
        let cd = (w * 0.27).round();
        let dx = end - cw - z.p(12.0) - cs - z.p(18.0) - cd;
        self.dir.set(k, &dir_words(k, h.dir(), &small, cd), &small, cd);
        self.dir.place(k, dx, y, How::Now);
        let st = Sty::new(1.02 * z.fs, 400, lh(1.02 * z.fs));
        let left = z.p(16.0) + z.p(40.0) + z.p(14.0);
        self.name.set_marked(k, &h.name, &st, dx - left - z.p(16.0), marks, Some((t.tx, t.acc)));
        self.name.place(k, left, ((high - st.lh) / 2.0).round(), How::Now);
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        self.wrap.go(&cx.k, P::S, if on { 0.975 } else { 1.0 }, if on { PRESS } else { LETGO });
    }
    pub fn missing(&mut self, cx: &Cx, words: &str) {
        self.err = true;
        let small = Sty::new(0.9 * cx.z.fs, 400, (1.33 * 0.9 * cx.z.fs).round());
        let (z, w) = (&cx.z, cx.z.p(170.0));
        self.size.set(&cx.k, "", &small, 1.0);
        self.when.set(&cx.k, words, &small.right(), w);
        self.when.place(&cx.k, z.bw - z.p(16.0) - w, self.when.y, How::Now);
        self.when.pic.color(&cx.k, cx.t.danger, 150.0);
        shake(cx, &mut self.wrap);
    }
    pub fn cut(&self) -> bool {
        self.name.cut || self.dir.text.contains('\u{2026}') || self.dir.cut
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        for l in [&mut self.dir, &mut self.size] {
            l.pic.color(&cx.k, cx.t.tx2, ms);
        }
        self.when.pic.color(&cx.k, if self.err { cx.t.danger } else { cx.t.tx2 }, ms);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the filters

pub struct Chips {
    list: Vec<(Label, f32, f32)>,
    pill: Shape,
    pub on: Kind,
    count: Label,
    pub web: Sign,
    h: f32,
}

impl Chips {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<Chips> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let h = z.p(30.0);
        let mut pill = Shape::new(k, z.p(9.0), t.fill2, Some((z.hair(), t.line)))?;
        pill.n.to_wh(k, 1.0, h, How::Now);
        into.InsertAtTop(&pill.n.v)?;
        let st = Sty::new(0.94 * z.fs, 600, h);
        let mut x = 0.0;
        let mut list = vec![];
        for (_, name, _) in KINDS {
            let mut l = Label::new(k, t.tx2)?;
            l.set(k, name, &st, 1e4);
            let w = l.w.round() + 2.0 * z.p(10.0);
            l.place(k, x + z.p(10.0), 0.0, How::Now);
            into.InsertAtTop(&l.pic.sprite)?;
            list.push((l, x, w));
            x += w + z.p(1.0);
        }
        let count = Label::new(k, t.tx2)?;
        into.InsertAtTop(&count.pic.sprite)?;
        let mut web = Sign::new(cx, "globe", h, z.p(17.0), z.p(9.0), into)?;
        web.at(cx, z.bw - h, 0.0);
        let mut c = Chips { list, pill, on: Kind::Window, count, web, h };
        c.pick(cx, Kind::All, How::Now);
        Ok(c)
    }
    pub fn pick(&mut self, cx: &Cx, kind: Kind, how: How) {
        if self.on == kind {
            return;
        }
        self.on = kind;
        let Some(i) = KINDS.iter().position(|k| k.0 == kind) else { return };
        self.pill.n.go(&cx.k, P::X, self.list[i].1, how);
        self.pill.n.go(&cx.k, P::W, self.list[i].2, how);
        for (n, l) in self.list.iter_mut().enumerate() {
            l.0.pic.color(&cx.k, if n == i { cx.t.tx } else { cx.t.tx2 }, 160.0);
        }
    }
    pub fn hover(&mut self, cx: &Cx, i: usize, on: bool) {
        let me = KINDS.get(i).is_some_and(|k| k.0 == self.on);
        if let Some(l) = self.list.get_mut(i) {
            l.0.pic.color(&cx.k, if on || me { cx.t.tx } else { cx.t.tx2 }, 140.0);
        }
    }
    pub fn rects(&self) -> Vec<R> {
        self.list.iter().map(|l| R::new(l.1, 0.0, l.2, self.h)).collect()
    }
    /// How many there are.
    pub fn count(&mut self, cx: &Cx, n: Option<usize>) {
        let (k, z) = (&cx.k, &cx.z);
        let words = match n {
            None => String::new(),
            Some(0) => "Nothing".into(),
            Some(n) => grouped(n),
        };
        if self.count.text == words {
            return;
        }
        let w = z.p(90.0);
        self.count.set(k, &words, &Sty { tab: true, ..Sty::new(0.9 * z.fs, 400, self.h).right() }, w);
        self.count.place(k, z.bw - self.h - z.p(8.0) - w, 0.0, How::Now);
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        self.pill.fill.go(&cx.k, cx.t.fill2, ms);
        self.pill.line(&cx.k, cx.t.line, ms);
        for (l, k) in self.list.iter_mut().zip(KINDS) {
            l.0.pic.color(&cx.k, if k.0 == self.on { cx.t.tx } else { cx.t.tx2 }, ms);
        }
        self.count.pic.color(&cx.k, cx.t.tx2, ms);
        self.web.icon.ink(cx.t.tx2, ms);
    }
}

/// 12345 -> "12,345"
fn grouped(n: usize) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    o
}

// ---------------------------------------------------------------------------------------------------------------

/// What the page shows, made by the menu.
pub struct ResView<'a> {
    pub head: &'a [ResFace],
    /// the first one is large
    pub top: bool,
    /// how many files stand under it
    pub files: usize,
    /// the quiet line above the files
    pub words: &'a str,
    pub tail: &'a [ResFace],
    pub none: Option<&'a str>,
}

pub struct ResPage {
    pub p: Page,
    pub chips: Chips,
    pub list: Scroll,
    /// what is not a file: above the files, then (from `heads` on) below them
    pub rows: Vec<ResRow>,
    pub heads: usize,
    pub files: Vec<FileRow>,
    /// rows without work, to be used again
    spare: RefCell<Vec<FileRow>>,
    pub total: usize,
    pub fy: f32,
    pub fh: f32,
    words: Label,
    none: Label,
    pub bar: Bar,
}

impl ResPage {
    pub fn new(cx: &Cx, into: &VisualCollection) -> Result<ResPage> {
        let (k, z) = (&cx.k, &cx.z);
        let p = Page::new(cx, z.p(8.0), into)?;
        let chips = Chips::new(cx, &p.c)?;
        let top = z.p(HEAD);
        let mut list = Scroll::new(k, z.bw, z.bh - top, z.p(18.0))?;
        list.n.at(k, 0.0, top);
        p.c.InsertAtTop(&list.n.v)?;
        let none = Label::new(k, cx.t.tx2)?;
        let words = Label::new(k, cx.t.tx2)?;
        let c = list.body.Children()?;
        c.InsertAtTop(&none.pic.sprite)?;
        c.InsertAtTop(&words.pic.sprite)?;
        let bar = Bar::new(cx, &list, z.bw, top, &p.c)?;
        let big = [0.94, 1.0, 1.12][z.class as usize];
        let fh = z.p((38.0f32 * big).round());
        Ok(ResPage { p, chips, list, rows: vec![], heads: 0, files: vec![], spare: RefCell::default(), total: 0, fy: 0.0, fh, words, none, bar })
    }
    pub fn fill(&mut self, cx: &Cx, v: &ResView) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        if let Some(n) = v.none {
            let size = 1.04 * z.fs;
            let lh = (1.33 * size).round();
            self.none.set(k, n, &Sty::new(size, 400, lh), z.bw);
            self.none.place(k, z.p(16.0), ((z.p(54.0) - lh) / 2.0).round(), How::Now);
        }
        self.none.pic.n.go(k, P::O, v.none.is_some() as u8 as f32, ease(160.0));
        let into = self.list.body.Children()?;
        let all = || v.head.iter().chain(v.tail);
        let mut i = 0;
        while i < self.rows.len() {
            if all().any(|f| f.key == self.rows[i].key) {
                i += 1;
                continue;
            }
            let mut r = self.rows.remove(i);
            r.wrap.go(k, P::O, 0.0, ease(110.0));
            let root = Visual2::of(&r.root);
            let off = move || {
                let _r = r;
                root.off();
            };
            if k.motion.get() { k.later(0.12, off) } else { off() }
        }
        let big = [0.94, 1.0, 1.12][z.class as usize];
        let mut y = if v.none.is_some() { z.p(54.0) } else { 0.0 };
        self.heads = v.head.len();
        self.total = v.files;
        for (i, f) in all().enumerate() {
            let top = i == 0 && v.top && !v.head.is_empty();
            let h = z.p((if top { 64.0f32 } else { 41.0 } * big).round());
            if i == v.head.len() {
                y = self.end(cx, y, v);
            }
            if i > 0 && f.gap {
                y += z.p(8.0);
            }
            let at = self.rows[i..].iter().position(|r| r.key == f.key).map(|a| a + i);
            let fresh = at.is_none();
            let at = match at {
                Some(a) => a,
                None => {
                    self.rows.push(ResRow::new(cx, f, z.bw, &into)?);
                    self.rows.len() - 1
                }
            };
            self.rows.swap(at, i);
            let r = &mut self.rows[i];
            r.set(cx, f, top, z.bw, h, fresh)?;
            // (what stands far below only appears there)
            let far = (r.y - y).abs() > 2.0 * self.list.h;
            r.y = y;
            r.root.go(k, P::Y, y, if fresh || far { How::Now } else { bez(240.0, 0.2, 1.0, 0.35, 1.0) });
            if fresh {
                r.wrap.start(k, P::O, Some(0.0), 1.0, ease(140.0));
            }
            y += h;
        }
        if v.tail.is_empty() {
            y = self.end(cx, y, v);
        }
        self.list.len(k, y);
        self.bar.sync(cx, &self.list);
        Ok(())
    }
    /// The quiet line and the room of the files, from `y` on. The end of it.
    fn end(&mut self, cx: &Cx, mut y: f32, v: &ResView) -> f32 {
        let (k, z) = (&cx.k, &cx.z);
        let on = !v.words.is_empty();
        if on {
            let st = Sty::new(0.92 * z.fs, 600, z.p(30.0));
            self.words.set(k, v.words, &st, z.bw - 2.0 * z.p(16.0));
            if y > 0.0 {
                y += z.p(6.0);
            }
            let how = if self.words.pic.n.to(P::O) > 0.0 { bez(240.0, 0.2, 1.0, 0.35, 1.0) } else { How::Now };
            self.words.place(k, z.p(16.0), y, how);
            y += st.lh + z.p(2.0);
        } else if y > 0.0 && v.files > 0 {
            y += z.p(8.0);
        }
        self.words.pic.n.go(k, P::O, on as u8 as f32, ease(140.0));
        self.fy = y;
        y + v.files as f32 * self.fh
    }

    /// The numbers of the files that must exist now: what is seen, and as much again before and after it.
    pub fn span(&self) -> (usize, usize) {
        let (a, b) = (self.list.y.now(), self.list.y.to);
        // a long way is not drawn, only its end
        let lo = if (a - b).abs() > 3.0 * self.list.h { b } else { a.min(b) };
        let hi = if (a - b).abs() > 3.0 * self.list.h { b } else { a.max(b) };
        let more = self.list.h * 0.6;
        let at = |y: f32| ((y - self.fy) / self.fh).max(0.0) as usize;
        (at(lo - more).min(self.total), (at(hi + self.list.h + more) + 1).min(self.total))
    }
    /// Makes the rows of these files. `get`: file, marks, date of one (None: not here yet); `keep`: the row the light is
    /// on. `calm`: the list was scrolled, nothing fades.
    pub fn show(&mut self, cx: &Cx, get: &dyn Fn(usize) -> Option<(FileHit, Vec<usize>, String)>, keep: Option<&str>, calm: bool) -> Result<()> {
        let k = &cx.k;
        let (from, to) = self.span();
        let into = self.list.body.Children()?;
        let mut old: Vec<FileRow> = std::mem::take(&mut self.files);
        for i in from..to {
            let at = old.iter().position(|r| r.i == i && !r.key.is_empty());
            // while it is scrolled, what stands there already stays as it is
            if let (true, Some(a)) = (calm, at) {
                self.files.push(old.swap_remove(a));
                continue;
            }
            let Some((hit, marks, when)) = get(i) else { continue };
            let key = format!("f:{}", hit.path);
            let y = self.fy + i as f32 * self.fh;
            let at = old.iter().position(|r| r.key == key);
            let fresh = at.is_none();
            let mut r = match at {
                Some(a) => old.swap_remove(a),
                None => match self.spare.borrow_mut().pop() {
                    Some(r) => r,
                    None => FileRow::new(cx, &hit, &into)?,
                },
            };
            r.set(cx, i, &key, &hit, &marks, &when, self.fh);
            if fresh {
                r.root.show(true);
                if calm {
                    r.wrap.go(k, P::O, 1.0, How::Now);
                } else {
                    r.wrap.start(k, P::O, Some(0.0), 1.0, ease(140.0));
                }
            }
            let far = (r.y - y).abs() > 2.0 * self.list.h;
            r.y = y;
            r.root.go(k, P::Y, y, if fresh || far || calm { How::Now } else { bez(240.0, 0.2, 1.0, 0.35, 1.0) });
            self.files.push(r);
        }
        for mut r in old {
            if calm && keep == Some(r.key.as_str()) {
                self.files.push(r);
                continue;
            }
            if calm || !k.motion.get() || self.spare.borrow().len() > 40 {
                self.put_by(r);
            } else {
                // (it goes in its place, under the new ones)
                r.wrap.go(k, P::O, 0.0, ease(100.0));
                let root = Visual2::of(&r.root);
                k.later(0.11, move || {
                    let _r = r;
                    root.off();
                });
            }
        }
        Ok(())
    }
    fn put_by(&self, mut r: FileRow) {
        let mut s = self.spare.borrow_mut();
        if s.len() < 60 {
            r.root.show(false);
            r.key.clear();
            s.push(r);
        } else {
            r.root.off();
        }
    }
    /// Every title gets an empty picture that fades in while the old one fades out; `fill` paints it.
    pub fn new_titles(&mut self, cx: &Cx) -> Result<()> {
        let k = &cx.k;
        for r in &mut self.rows {
            let mut l = Label::new(k, cx.t.tx)?;
            l.pic = Pic::new(k, None)?;
            r.kids.InsertAtTop(&l.pic.sprite)?;
            l.pic.n.start(k, P::O, Some(0.0), 1.0, ease(300.0));
            let mut old = std::mem::replace(&mut r.label, l);
            old.pic.n.go(k, P::O, 0.0, ease(300.0));
            let off = move || old.pic.n.off();
            if k.motion.get() { k.later(0.32, off) } else { off() }
        }
        Ok(())
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        self.none.pic.color(&cx.k, cx.t.tx2, ms);
        self.words.pic.color(&cx.k, cx.t.tx2, ms);
        self.rows.iter_mut().for_each(|r| r.tint(cx, ms));
        self.files.iter_mut().for_each(|r| r.tint(cx, ms));
        self.spare.borrow_mut().drain(..).for_each(|r| r.root.off());
        self.chips.tint(cx, ms);
        self.bar.shape.fill.go(&cx.k, cx.t.tx2, ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_numbers_in_words() {
        assert_eq!([0, 1, 5_000, 3_400_000, 52_000_000, 7_300_000_000].map(size_words), ["0 KB", "1 KB", "5 KB", "3.2 MB", "50 MB", "6.8 GB"]);
        assert_eq!([7, 1234, 1234567].map(grouped), ["7", "1,234", "1,234,567"]);
    }
}
