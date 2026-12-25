//! The settings page. One grid of four columns and three shapes: a filled tile switches, a line slides, a plain cell
//! opens a page and says under its name what is so now. What a click does is in `menu.rs`.
use super::icons::{Icon, sign_icon};
use super::pages::{BACK, Bar, Page, SHOWALL, set_sign};
use super::parts::*;
use super::scene::*;
use super::text::{Label, Sty};
use crate::gfx::{C, R};
use rtbcore::startmenu::sets::{BAR, CELLS, SLIDERS, TILES};
use rtbcore::startmenu::{Ctl, Fact, ICONS, Set, Snapshot};
use windows::UI::Composition::VisualCollection;
use windows::core::Result;

/// Where the signs and the words of the whole page stand in their tile, line or cell.
const IN: f32 = 14.0;
const SIGN: f32 = 20.0;
const WORDS: f32 = IN + SIGN + 12.0;
/// between two columns
const GAP: f32 = 8.0;
/// the dot of a slider
const DOT: f32 = 18.0;

/// The page's vertical sizes for this screen: they share what the panel has.
#[derive(Clone, Copy)]
struct Rows {
    top: f32,
    tile: f32,
    line: f32,
    head: f32,
    cell: f32,
    gap: f32,
}

impl Rows {
    fn new(cx: &Cx) -> Rows {
        let z = &cx.z;
        // the type of this screen beside the middle one's
        let f = z.fs / (13.5 * z.s);
        let all = 4.0 + 66.0 + 48.0 + 48.0 + 2.0 * 32.0 + 2.0 * 62.0 + 3.0 * 14.0;
        let k = f * (z.gh / z.s / (all * f)).clamp(1.0, 1.25);
        let p = |v: f32| z.p(v * k);
        Rows { top: z.p(4.0), tile: p(66.0), line: p(48.0), head: p(32.0), cell: p(62.0), gap: p(14.0) }
    }
}

/// The small words under a name.
fn small(cx: &Cx) -> Sty {
    let s = 0.88 * cx.z.fs;
    Sty::new(s, 400, (1.36 * s).round())
}
fn big(cx: &Cx, weight: u32) -> Sty {
    Sty::new(cx.z.fs, weight, (1.33 * cx.z.fs).round())
}

/// A name with one line under it, in the middle of a height; without the line the name stands there alone.
struct Two {
    name: Label,
    line: Label,
    x: f32,
    h: f32,
    room: f32,
}

impl Two {
    fn new(cx: &Cx, name: &str, weight: u32, x: f32, h: f32, room: f32, into: &VisualCollection) -> Result<Two> {
        let k = &cx.k;
        let mut t = Two { name: Label::new(k, cx.t.tx)?, line: Label::new(k, cx.t.tx2)?, x, h, room };
        t.name.set(k, name, &big(cx, weight), room);
        into.InsertAtTop(&t.name.pic.sprite)?;
        into.InsertAtTop(&t.line.pic.sprite)?;
        t.line.pic.n.go(k, P::O, 0.0, How::Now);
        t.stand(cx, How::Now);
        Ok(t)
    }
    fn tops(&self, cx: &Cx) -> (f32, f32) {
        let (a, b) = (big(cx, 400).lh, small(cx).lh);
        let y = ((self.h - a - b) / 2.0).round();
        (y, y + a)
    }
    fn stand(&mut self, cx: &Cx, how: How) {
        let y = if self.line.text.is_empty() { ((self.h - big(cx, 400).lh) / 2.0).round() } else { self.tops(cx).0 };
        self.name.place(&cx.k, self.x, y, how);
    }
    fn say(&mut self, cx: &Cx, s: &str) {
        if self.line.text == s {
            return;
        }
        let k = &cx.k;
        let first = self.line.text.is_empty();
        if s.is_empty() {
            self.line.pic.n.go(k, P::O, 0.0, ease(120.0));
            self.line.text.clear();
            return self.stand(cx, TILE);
        }
        self.line.set(k, s, &small(cx), self.room);
        let y = self.tops(cx).1;
        if first {
            // it comes from a little below while the name makes room
            self.line.place(k, self.x, y + cx.z.p(6.0), How::Now);
        }
        self.line.place(k, self.x, y, TILE);
        self.line.pic.n.start(k, P::O, Some(0.0), 1.0, ease(200.0));
        self.stand(cx, TILE);
    }
    /// The words that did not fit.
    fn cut(&self) -> Option<String> {
        (self.name.cut || self.line.cut && !self.line.text.is_empty()).then(|| if self.line.cut { self.line.text.clone() } else { self.name.text.clone() })
    }
}

/// Shrinks under the finger.
fn give(cx: &Cx, root: &mut Node, on: bool) {
    root.go(&cx.k, P::S, if on { 0.97 } else { 1.0 }, if on { PRESS } else { LETGO });
}

fn root(cx: &Cx, r: R, into: &VisualCollection) -> Result<(Node, VisualCollection)> {
    let (mut n, c) = Node::group(&cx.k)?;
    n.at(&cx.k, r.x, r.y);
    n.pivot(r.w / 2.0, r.h / 2.0);
    into.InsertAtTop(&n.v)?;
    Ok((n, c))
}
fn sign(cx: &Cx, name: &'static str, h: f32, into: &VisualCollection) -> Result<Icon> {
    let z = &cx.z;
    let i = sign_icon(&cx.k, &cx.ic, name, cx.t.tx2)?;
    i.place(z.p(IN) + z.p(SIGN) / 2.0, (h / 2.0).round(), z.p(SIGN), How::Now);
    into.InsertAtTop(&i.visual())?;
    Ok(i)
}

// ---------------------------------------------------------------------------------------------------------------

/// A switch: the whole tile is the button, its fill and its words say the state.
struct Tile {
    id: &'static str,
    root: Node,
    r: R,
    back: Shape,
    /// round it for the keyboard: the accent fill hides the light
    ring: Shape,
    icon: Icon,
    two: Two,
    ctl: Ctl,
    hot: bool,
}

impl Tile {
    fn new(cx: &Cx, id: &'static str, name: &str, r: R, into: &VisualCollection) -> Result<Tile> {
        let (k, z) = (&cx.k, &cx.z);
        let (root, c) = root(cx, r, into)?;
        let none = C(0.0, 0.0, 0.0, 0.0);
        let mut back = Shape::new(k, z.p(12.0), cx.t.fill, None)?;
        back.n.to_wh(k, r.w, r.h, How::Now);
        c.InsertAtTop(&back.n.v)?;
        let mut ring = Shape::new(k, z.p(12.0), none, Some((z.p(2.0), cx.t.tx)))?;
        ring.n.to_wh(k, r.w, r.h, How::Now);
        ring.n.go(k, P::O, 0.0, How::Now);
        c.InsertAtTop(&ring.n.v)?;
        let icon = sign(cx, set_sign(id), r.h, &c)?;
        let two = Two::new(cx, name, 600, z.p(WORDS), r.h, r.w - z.p(WORDS) - z.p(IN - 2.0), &c)?;
        Ok(Tile { id, root, r, back, ring, icon, two, ctl: Ctl::Page, hot: false })
    }
    /// `device`: what is connected.
    fn set(&mut self, cx: &Cx, c: Ctl, device: Option<&Fact>) {
        self.ctl = c;
        self.two.say(cx, match (c, device) {
            (Ctl::Switch(true), Some(d)) => &d.line,
            (Ctl::Switch(true), None) => "On",
            (Ctl::Switch(false), _) => "Off",
            _ => "",
        });
        self.look(cx, 200.0);
    }
    fn look(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        let on = self.ctl == Ctl::Switch(true);
        let hot = if self.hot { 0.14 } else { 0.0 };
        self.back.fill.go(k, if on { t.acc.mix(t.tx, hot) } else { t.fill }, ms);
        self.icon.ink(if on { t.acc_ink } else if self.hot { t.tx } else { t.tx2 }, ms);
        self.two.name.pic.color(k, if on { t.acc_ink } else { t.tx }, ms);
        self.two.line.pic.color(k, if on { t.acc_ink.a(0.82) } else { t.tx2 }, ms);
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// A slider in one line: sign, name, the track right after it, the value at its end.
struct Slide {
    id: &'static str,
    _root: Node,
    r: R,
    icon: Icon,
    name: Label,
    num: Label,
    all: Shape,
    part: Shape,
    dot: Shape,
    halo: Shape,
    /// one for each step, where the steps count
    marks: Vec<Shape>,
    /// the track: where it begins in the line, how long it is
    x: f32,
    w: f32,
    v: f32,
    hot: u8,
}

impl Slide {
    /// `x`: where the tracks of all lines begin.
    fn new(cx: &Cx, s: &Set, r: R, x: f32, steps: usize, into: &VisualCollection) -> Result<Slide> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let (root, c) = root(cx, r, into)?;
        let icon = sign(cx, set_sign(s.id), r.h, &c)?;
        let mut name = Label::new(k, t.tx)?;
        let st = big(cx, 400);
        name.set(k, s.name, &st, r.w);
        name.place(k, z.p(WORDS), ((r.h - st.lh) / 2.0).round(), How::Now);
        c.InsertAtTop(&name.pic.sprite)?;
        let w = r.w - x - z.p(IN) - Self::num_w(cx) - z.p(8.0);
        let mid = (r.h / 2.0).round();
        let bar = |fill: C, line: Option<(f32, C)>, len: f32| -> Result<Shape> {
            let mut s = Shape::new(k, z.p(2.0), fill, line)?;
            s.n.at(k, x, mid - z.p(2.0));
            s.n.to_wh(k, len, z.p(4.0), How::Now);
            c.InsertAtTop(&s.n.v)?;
            Ok(s)
        };
        let all = bar(t.fill2, Some((z.hair(), t.line)), w)?;
        let part = bar(t.acc, None, 1.0)?;
        let d = z.p(DOT);
        let mut marks = vec![];
        for i in 0..steps {
            let m = z.p(3.0);
            let mut s = Shape::new(k, m / 2.0, t.tx2.a(0.6), None)?;
            s.n.at(k, (x + d / 2.0 + (w - d) * i as f32 / (steps - 1) as f32 - m / 2.0).round(), mid + z.p(12.0));
            s.n.to_wh(k, m, m, How::Now);
            c.InsertAtTop(&s.n.v)?;
            marks.push(s);
        }
        let round = |side: f32, fill: C| -> Result<Shape> {
            let mut s = Shape::new(k, side / 2.0, fill, None)?;
            s.n.to_wh(k, side, side, How::Now);
            s.n.pivot(side / 2.0, side / 2.0);
            s.n.at(k, 0.0, mid - side / 2.0);
            c.InsertAtTop(&s.n.v)?;
            Ok(s)
        };
        let halo = round(d + z.p(8.0), t.pop)?;
        let dot = round(d, t.acc)?;
        let num = Label::new(k, t.tx2)?;
        c.InsertAtTop(&num.pic.sprite)?;
        Ok(Slide { id: s.id, _root: root, r, icon, name, num, all, part, dot, halo, marks, x, w, v: -1.0, hot: 0 })
    }
    fn num_w(cx: &Cx) -> f32 {
        (3.1 * cx.z.fs).round()
    }
    fn set(&mut self, cx: &Cx, c: Ctl) {
        // (nothing to slide here: the line stays and opens its page)
        let known = matches!(c, Ctl::Slider(_));
        let first = self.v < 0.0;
        for s in [&mut self.all, &mut self.part, &mut self.dot, &mut self.halo] {
            s.n.go(&cx.k, P::O, known as u8 as f32, ease(160.0));
        }
        self.num.pic.n.go(&cx.k, P::O, known as u8 as f32, ease(160.0));
        if let Ctl::Slider(v) = c
            && v != self.v
        {
            self.v = v;
            self.show(cx, if first { How::Now } else if self.hot == 2 && self.marks.is_empty() { How::Now } else { ease(130.0) });
        }
    }
    fn show(&mut self, cx: &Cx, how: How) {
        let (k, z) = (&cx.k, &cx.z);
        let d = z.p(DOT);
        let v = self.v.max(0.0);
        let x = ((self.w - d) * v).round();
        self.part.n.go(k, P::W, d / 2.0 + x, how);
        self.dot.n.go(k, P::X, self.x + x, how);
        self.halo.n.go(k, P::X, self.x + x - z.p(4.0), how);
        let words = match self.id {
            "bright" => format!("{:.0} %", v * 100.0),
            // Windows counts it from 1 to 20
            "mspeed" => format!("{:.0}", v * 19.0 + 1.0),
            _ => {
                let i = ((v * 7.0).round() as usize).min(7);
                // the sign is as large as the icons will be, beside each other
                self.icon.place(z.p(IN) + z.p(SIGN) / 2.0, (self.r.h / 2.0).round(), z.p(12.0 + 1.6 * i as f32), if how == How::Now { how } else { LETGO });
                format!("{} px", ICONS[i])
            }
        };
        let mut st = big(cx, 400).right();
        st.tab = true;
        let w = Self::num_w(cx);
        self.num.set(k, &words, &st, w);
        self.num.place(k, self.r.w - z.p(IN) - w, ((self.r.h - st.lh) / 2.0).round(), How::Now);
    }
    fn heat(&mut self, cx: &Cx, h: u8) {
        if self.hot != h {
            self.hot = h;
            let s = [0.8, 0.95, 1.08][h as usize];
            for n in [&mut self.dot, &mut self.halo] {
                n.n.go(&cx.k, P::S, s, bez(200.0, 0.3, 1.6, 0.5, 1.0));
            }
        }
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.icon.ink(t.tx2, ms);
        self.name.pic.color(k, t.tx, ms);
        self.num.pic.color(k, t.tx2, ms);
        self.all.fill.go(k, t.fill2, ms);
        self.all.line(k, t.line, ms);
        self.part.fill.go(k, t.acc, ms);
        self.dot.fill.go(k, t.acc, ms);
        self.halo.fill.go(k, t.pop, ms);
        self.marks.iter_mut().for_each(|m| m.fill.go(k, t.tx2.a(0.6), ms));
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// Opens a page; its line says what is so now.
struct Cell {
    id: &'static str,
    root: Node,
    r: R,
    icon: Icon,
    kids: VisualCollection,
    /// the wallpaper, in the place of the sign
    pic: Option<Pic>,
    two: Two,
    /// how full the disk is
    bar: Option<[Shape; 2]>,
    fact: Option<Fact>,
}

impl Cell {
    fn new(cx: &Cx, id: &'static str, name: &str, r: R, into: &VisualCollection) -> Result<Cell> {
        let z = &cx.z;
        let (root, kids) = root(cx, r, into)?;
        let icon = sign(cx, set_sign(id), r.h, &kids)?;
        let two = Two::new(cx, name, 400, z.p(WORDS), r.h, r.w - z.p(WORDS) - z.p(2.0), &kids)?;
        Ok(Cell { id, root, r, icon, kids, pic: None, two, bar: None, fact: None })
    }
    fn set(&mut self, cx: &Cx, f: Option<&Fact>) -> Result<()> {
        if self.fact.as_ref() == f {
            return Ok(());
        }
        let k = &cx.k;
        self.fact = f.cloned();
        self.two.say(cx, f.map(|f| f.line.as_str()).unwrap_or(""));
        if let Some(part) = f.and_then(|f| f.part) {
            if self.bar.is_none() {
                self.bar = Some(self.full(cx)?);
            }
            if let Some([a, b]) = &mut self.bar {
                a.n.go(k, P::O, 1.0, ease(200.0));
                b.n.go(k, P::W, (a.n.to(P::W) * part.clamp(0.0, 1.0)).round().max(cx.z.p(3.0)), bez(500.0, 0.2, 0.9, 0.3, 1.0));
            }
        }
        let pic = f.and_then(|f| f.pic.clone());
        self.icon.fade(if pic.is_some() { 0.0 } else { 1.0 }, ease(160.0));
        match pic {
            Some(p) => {
                if self.pic.is_none() {
                    let mut n = Pic::new(k, None)?;
                    n.n.go(k, P::O, 0.0, How::Now);
                    self.kids.InsertAtTop(&n.sprite)?;
                    self.pic = Some(n);
                }
                let side = cx.z.p(30.0);
                let rad = cx.z.p(7.0);
                if let Some(n) = &mut self.pic {
                    n.paint(k, side as i32, side as i32, key_of(&*p), &|cv| {
                        let r = R::new(0.0, 0.0, side, side);
                        if let Some(b) = cv.make_bitmap(p.0, p.1, &p.2) {
                            let round = cv.clip_round(r, rad);
                            cv.bitmap(&b, r, 1.0);
                            if round {
                                cv.pop_layer();
                            }
                        }
                    });
                    n.n.at(k, cx.z.p(IN) + cx.z.p(SIGN) / 2.0 - (side / 2.0).round(), ((self.r.h - side) / 2.0).round());
                    n.n.go(k, P::O, 1.0, ease(200.0));
                }
            }
            None => {
                if let Some(n) = &mut self.pic {
                    n.n.go(k, P::O, 0.0, ease(160.0));
                }
            }
        }
        self.tint(cx, 0.0);
        Ok(())
    }
    fn full(&self, cx: &Cx) -> Result<[Shape; 2]> {
        let (k, z) = (&cx.k, &cx.z);
        let (_, y) = self.two.tops(cx);
        let y = y + small(cx).lh + z.p(4.0);
        let mut v = [Shape::new(k, z.p(3.0) / 2.0, cx.t.fill2, None)?, Shape::new(k, z.p(3.0) / 2.0, cx.t.acc, None)?];
        for (s, w) in v.iter_mut().zip([z.p(128.0), z.p(3.0)]) {
            s.n.at(k, z.p(WORDS), y);
            s.n.to_wh(k, w, z.p(3.0), How::Now);
            self.kids.InsertAtTop(&s.n.v)?;
        }
        v[0].n.go(k, P::O, 0.0, How::Now);
        Ok(v)
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.icon.ink(t.tx2, ms);
        self.two.name.pic.color(k, t.tx, ms);
        // the one line that asks for something
        let asks = self.fact.as_ref().is_some_and(|f| f.line == "Restart needed");
        self.two.line.pic.color(k, if asks { t.acc } else { t.tx2 }, ms);
        if let Some([a, b]) = &mut self.bar {
            a.fill.go(k, t.fill2, ms);
            let low = self.fact.as_ref().and_then(|f| f.part).is_some_and(|p| p > 0.92);
            b.fill.go(k, if low { t.danger } else { t.acc }, ms);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------

pub struct SetPage {
    pub p: Page,
    pub back: Btn,
    pub list: Scroll,
    pub bar: Bar,
    tiles: Vec<Tile>,
    slides: Vec<Slide>,
    cells: Vec<Cell>,
    heads: Vec<Label>,
    all: Option<Btn>,
}

impl SetPage {
    pub fn new(cx: &Cx, into: &VisualCollection) -> Result<SetPage> {
        let z = &cx.z;
        let p = Page::new(cx, z.p(16.0), into)?;
        let mut back = Btn::new(cx, Some("back"), Some("Settings"), &BACK, None, &p.c)?;
        back.at(cx, 0.0, ((z.hd - z.p(30.0)) / 2.0).round());
        let mut list = Scroll::new(&cx.k, z.bw, z.gh, z.p(18.0))?;
        list.n.at(&cx.k, 0.0, z.hd);
        p.c.InsertAtTop(&list.n.v)?;
        let bar = Bar::new(cx, &list, z.bw, z.hd, &p.c)?;
        Ok(SetPage { p, back, list, bar, tiles: vec![], slides: vec![], cells: vec![], heads: vec![], all: None })
    }

    /// Made once; then only what is new changes. `size`: the menu's own icon size.
    pub fn fill(&mut self, cx: &Cx, d: &Snapshot, size: &Set) -> Result<()> {
        if d.sets.is_empty() {
            return Ok(());
        }
        if self.cells.is_empty() {
            self.make(cx, d, size)?;
        }
        let ctl = |id: &str| d.sets.iter().find(|s| s.id == id).map(|s| s.ctl).unwrap_or(Ctl::Page);
        for t in &mut self.tiles {
            t.set(cx, ctl(t.id), d.facts.get(t.id));
        }
        // (what the hand holds follows the hand)
        for s in self.slides.iter_mut().filter(|s| s.hot < 2) {
            s.set(cx, if s.id == size.id { size.ctl } else { ctl(s.id) });
        }
        self.cells.iter_mut().try_for_each(|c| c.set(cx, d.facts.get(c.id)))
    }

    fn make(&mut self, cx: &Cx, d: &Snapshot, size: &Set) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        let into = self.list.body.Children()?;
        let h = Rows::new(cx);
        let gap = z.p(GAP);
        let name = |id: &str| d.sets.iter().find(|s| s.id == id).map(|s| s.name).unwrap_or("");
        // four columns on whole pixels, `n` of them wide
        let at = |c: usize| ((z.bw + gap) * c as f32 / 4.0).round();
        let col = |c: usize, n: usize, y: f32, h: f32| R::new(at(c), y, at(c + n) - gap - at(c), h);
        let head = |s: &str, y: f32| -> Result<Label> {
            let mut l = Label::new(k, cx.t.tx)?;
            let st = big(cx, 600);
            l.set(k, s, &st, z.bw);
            l.place(k, z.p(IN), y + ((h.head - st.lh) / 2.0).round(), How::Now);
            into.InsertAtTop(&l.pic.sprite)?;
            Ok(l)
        };
        let mut y = h.top;
        for (i, id) in TILES.into_iter().enumerate() {
            self.tiles.push(Tile::new(cx, id, name(id), col(i, 1, y, h.tile), &into)?);
        }
        y += h.tile + h.gap;
        // all tracks begin at one place: after the longest name
        let lines: Vec<&Set> = SLIDERS.iter().filter_map(|id| d.sets.iter().find(|s| s.id == *id)).chain([size]).collect();
        let x = z.p(WORDS) + lines.iter().map(|s| super::text::width(k, s.name, &big(cx, 400))).fold(0.0, f32::max).ceil() + z.p(16.0);
        for (i, s) in lines.iter().take(2).enumerate() {
            self.slides.push(Slide::new(cx, s, col(2 * i, 2, y, h.line), x, 0, &into)?);
        }
        y += h.line + h.gap;
        self.heads.push(head("Menu and taskbar", y)?);
        y += h.head;
        self.slides.push(Slide::new(cx, size, col(0, 2, y, h.line), x, ICONS.len(), &into)?);
        self.cells.push(Cell::new(cx, BAR, name(BAR), col(2, 2, y, h.line), &into)?);
        y += h.line + h.gap;
        self.heads.push(head("Windows", y)?);
        let mut all = Btn::new(cx, None, Some(name("all")), &SHOWALL, None, &into)?;
        // (its words end where the values end)
        all.at(cx, z.bw - all.w - z.p(IN - SHOWALL.pad.1), y + ((h.head - all.h) / 2.0).round());
        self.all = Some(all);
        y += h.head;
        for (i, id) in CELLS.into_iter().enumerate() {
            self.cells.push(Cell::new(cx, id, name(id), col(i % 4, 1, y + (i / 4) as f32 * h.cell, h.cell), &into)?);
        }
        y += CELLS.len().div_ceil(4) as f32 * h.cell;
        for s in &mut self.slides {
            s.hot = 1;
            s.heat(cx, 0);
        }
        self.list.len(k, y);
        self.bar.sync(cx, &self.list);
        Ok(())
    }

    /// Everything the light can stand on, in reading order: what, where in the list, which stop of the Tab key.
    pub fn places(&self) -> Vec<(&'static str, R, u8)> {
        let mut v: Vec<_> = self.tiles.iter().map(|t| (t.id, t.r, 0)).collect();
        // (a slider keeps the arrows left and right for itself, so each is a stop of its own)
        v.extend(self.slides.iter().enumerate().map(|(i, s)| (s.id, s.r, 1 + i as u8)));
        v.extend(self.cells.iter().take(1).map(|c| (c.id, c.r, 4)));
        v.extend(self.all.iter().map(|b| ("all", R::new(b.x, b.y, b.w, b.h), 5)));
        v.extend(self.cells.iter().skip(1).map(|c| (c.id, c.r, 6)));
        v
    }
    /// The track of a slider, in the list.
    pub fn track(&self, id: &str) -> Option<R> {
        let s = self.slides.iter().find(|s| s.id == id)?;
        Some(R::new(s.r.x + s.x, s.r.y, s.w, s.r.h))
    }
    /// What does not fit in its place.
    pub fn cut(&self, id: &str) -> Option<String> {
        self.tiles.iter().filter(|t| t.id == id).map(|t| &t.two).chain(self.cells.iter().filter(|c| c.id == id).map(|c| &c.two)).find_map(|t| t.cut())
    }

    pub fn put(&mut self, cx: &Cx, id: &str, c: Ctl, d: &Snapshot) {
        if let Some(t) = self.tiles.iter_mut().find(|t| t.id == id) {
            t.set(cx, c, d.facts.get(id));
        }
        if let Some(s) = self.slides.iter_mut().find(|s| s.id == id) {
            s.set(cx, c);
        }
    }
    /// The light came or went. `keys`: by the keyboard.
    pub fn touch(&mut self, cx: &Cx, id: &str, on: bool, keys: bool) {
        if let Some(t) = self.tiles.iter_mut().find(|t| t.id == id) {
            t.hot = on;
            t.look(cx, 150.0);
            t.ring.n.go(&cx.k, P::O, (on && keys) as u8 as f32, ease(120.0));
        }
        if let Some(s) = self.slides.iter_mut().find(|s| s.id == id) {
            s.icon.ink(if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
            s.heat(cx, on as u8);
        }
        if let Some(c) = self.cells.iter_mut().find(|c| c.id == id) {
            c.icon.ink(if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
        }
        if let Some(l) = self.all.as_mut().filter(|_| id == "all").and_then(|b| b.label.as_mut()) {
            l.pic.color(&cx.k, if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
        }
    }
    pub fn press(&mut self, cx: &Cx, id: &str, on: bool) {
        if let Some(t) = self.tiles.iter_mut().find(|t| t.id == id) {
            give(cx, &mut t.root, on);
        }
        if let Some(c) = self.cells.iter_mut().find(|c| c.id == id) {
            give(cx, &mut c.root, on);
        }
        if let Some(b) = self.all.as_mut().filter(|_| id == "all") {
            b.press(cx, on);
        }
    }
    /// A slider: 0 at rest, 1 under the mouse, 2 held.
    pub fn heat(&mut self, cx: &Cx, id: &str, h: u8) {
        if let Some(s) = self.slides.iter_mut().find(|s| s.id == id) {
            s.heat(cx, h);
        }
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        self.back.tint(cx, ms);
        if let Some(b) = &mut self.all {
            b.tint(cx, ms);
        }
        self.heads.iter_mut().for_each(|h| h.pic.color(&cx.k, cx.t.tx, ms));
        for t in &mut self.tiles {
            t.ring.line(&cx.k, cx.t.tx, ms);
            t.look(cx, ms);
        }
        self.slides.iter_mut().for_each(|s| s.tint(cx, ms));
        self.cells.iter_mut().for_each(|c| c.tint(cx, ms));
        self.bar.tint(cx, ms);
    }
}
