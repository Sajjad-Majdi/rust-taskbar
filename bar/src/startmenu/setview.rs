//! The settings page of the menu: everything of the taskbar that can be set, in one place (Sajjad 2026-12-26: the bar's
//! own Settings window is gone, there was the same thing in two places). Four parts, chosen at the top; in each part
//! cards with one line for each setting: what it is at the left, its control at the right. A choice between a few
//! things shows them all, a switch looks like a switch, the look and the bar's shape are pictures. A line that means
//! nothing now is not there. What a click does is in `menu.rs`; the bar tells the page what is set (`BarConf`).
use super::BarConf;
use super::icons::{Icon, sign_icon};
use super::pages::{BACK, Bar, Page, set_sign};
use super::parts::*;
use super::scene::*;
use super::text::{Label, Sty};
use crate::gfx::{C, Canvas, R};
use crate::model::MAX_RESERVE;
use rtbcore::startmenu::{Ctl, ICONS, Set, Snapshot};
use windows::UI::Composition::VisualCollection;
use windows::core::Result;

/// One thing of a choice: id, name, the bar's option and its value.
pub type Choice = (&'static str, &'static str, u8, u8);

/// The small pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Art {
    /// 0 half and half, 1 dark, 2 light
    Theme(u8),
    Islands,
    Full,
}

pub enum Kind {
    /// pictures beside each other, as wide as the page
    Cards(&'static [(Choice, Art)], f32),
    Seg(&'static [Choice]),
    /// the bar's option
    Switch(u8),
    Slider,
    /// the accent colours: 0 is Windows' own
    Dots(&'static [Choice]),
    /// words of a button
    Button(&'static str),
}

pub struct Def {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
}

pub struct Card {
    pub name: &'static str,
    /// 0 the left half of the page, 1 the right one, 2 all of it (no plate)
    pub col: u8,
    pub rows: &'static [Def],
}

const fn d(id: &'static str, name: &'static str, kind: Kind) -> Def {
    Def { id, name, kind }
}

/// The parts of the page.
pub const TABS: [Choice; 4] = [("t:0", "Look", 0, 0), ("t:1", "Taskbar", 0, 1), ("t:2", "Clock and signs", 0, 2), ("t:3", "Tools", 0, 3)];
/// The part with the AI settings (an AI wallpaper error opens the page there).
pub const TOOLS: usize = 3;
/// The option that puts the key from the clipboard in, and the one that takes it away.
pub const KEY_IN: u8 = 90;
pub const KEY_OUT: u8 = 91;

pub const PARTS: [&[Card]; 4] = [
    &[
        Card { name: "Theme", col: 2, rows: &[d("theme", "Theme", Kind::Cards(&[(("b:th0", "Same as Windows", 0, 0), Art::Theme(0)), (("b:th1", "Dark", 0, 1), Art::Theme(1)), (("b:th2", "Light", 0, 2), Art::Theme(2))], 142.0))] },
        Card { name: "Glass", col: 0, rows: &[d("b:liquid", "Liquid Glass", Kind::Switch(81)), d("b:transp", "Transparency", Kind::Slider)] },
        Card { name: "Colour", col: 1, rows: &[d("accent", "Accent", Kind::Dots(&[("b:ac0", "", 1, 0), ("b:ac1", "", 1, 1), ("b:ac2", "", 1, 2), ("b:ac3", "", 1, 3), ("b:ac4", "", 1, 4), ("b:ac5", "", 1, 5), ("b:ac6", "", 1, 6)])), d("b:strength", "Strength", Kind::Slider)] },
        Card { name: "Start menu", col: 0, rows: &[d("iconsize", "Icon size", Kind::Slider)] },
    ],
    &[
        Card { name: "Shape", col: 2, rows: &[d("shape", "Shape", Kind::Cards(&[(("b:isl", "Islands", 35, 0), Art::Islands), (("b:full", "Full width", 35, 1), Art::Full)], 104.0))] },
        Card {
            name: "Bar",
            col: 0,
            rows: &[
                d("fullpos", "Position", Kind::Seg(&[("b:bottom", "Bottom", 42, 0), ("b:top", "Top", 42, 1)])),
                d("apps", "Apps", Kind::Seg(&[("b:mid", "Centre", 36, 0), ("b:left", "Left", 36, 1)])),
                d("barsize", "Icon size", Kind::Seg(&[("b:sz0", "Small", 44, 0), ("b:sz1", "Normal", 44, 1), ("b:sz2", "Large", 44, 2)])),
                d("combine", "Windows of an app", Kind::Seg(&[("b:one", "Together", 43, 0), ("b:each", "Separate", 43, 1)])),
                d("isl", "Left island", Kind::Seg(&[("b:ws", "Workspaces", 12, 0), ("b:desk", "Desktops", 12, 1), ("b:noleft", "Off", 30, 2)])),
                d("b:mag", "Magnify icons", Kind::Switch(14)),
            ],
        },
        Card {
            name: "Behaviour",
            col: 1,
            rows: &[
                d("b:autohide", "Always auto-hide", Kind::Switch(41)),
                d("max", "Maximized apps", Kind::Seg(&[("b:cover", "Auto-hide bar", 39, 0), ("b:above", "Reserve space", 39, 1)])),
                d("b:calls", "Show the bar when an app calls", Kind::Switch(75)),
                d("b:showdesk", "Show desktop strip", Kind::Switch(40)),
                d("b:places", "Moved islands", Kind::Button("Put back")),
                d("b:power", concat!("Rust Taskbar ", env!("CARGO_PKG_VERSION")), Kind::Switch(8)),
            ],
        },
    ],
    &[
        Card {
            name: "Clock",
            col: 0,
            rows: &[
                d("hours", "Hours", Kind::Seg(&[("b:h24", "24", 45, 0), ("b:h12", "12", 45, 1)])),
                d("digits", "Digits", Kind::Seg(&[("b:fa", "Persian", 46, 0), ("b:en", "Latin", 46, 1)])),
                d("cal", "Calendar", Kind::Seg(&[("b:jal", "Persian", 47, 0), ("b:greg", "Gregorian", 47, 1)])),
                d("b:secs", "Seconds", Kind::Switch(48)),
            ],
        },
        Card {
            name: "Signs",
            col: 1,
            rows: &[
                d("b:bell", "Unread notifications", Kind::Switch(70)),
                d("b:dnd", "Do not disturb", Kind::Switch(74)),
                d("b:media", "Microphone and camera in use", Kind::Switch(76)),
                d("b:usb", "USB drives", Kind::Switch(71)),
                d("b:print", "Printer at work", Kind::Switch(73)),
                d("b:restart", "Restart for updates", Kind::Switch(72)),
            ],
        },
        Card {
            name: "Meter",
            col: 0,
            rows: &[d("b:net", "Internet speed", Kind::Switch(2)), d("b:cpu", "Processor", Kind::Switch(20)), d("b:ram", "Memory", Kind::Switch(21)), d("b:gpu", "Graphics card", Kind::Switch(3))],
        },
    ],
    &[
        Card { name: "Keys", col: 0, rows: &[d("b:clip", "Win+V: clipboard list", Kind::Switch(77)), d("b:switch", "Alt+Tab: live windows", Kind::Switch(78))] },
        Card {
            name: "AI wallpapers",
            col: 1,
            rows: &[
                d("b:ai", "Make wallpapers with AI", Kind::Switch(7)),
                d("maker", "Made with", Kind::Seg(&[("b:free", "Free service", 9, 0), ("b:own", "My Gemini key", 9, 1)])),
                d("b:key", "Gemini key", Kind::Button("Paste")),
            ],
        },
        Card { name: "On the bar", col: 0, rows: &[d("b:codes", "Login codes from notifications", Kind::Switch(79)), d("b:shots", "Screenshots wait on the bar", Kind::Switch(80))] },
    ],
];
/// The bar's sliders: id, name.
pub const BAR_SLIDERS: [(&str, &str); 2] = [("b:transp", "Transparency"), ("b:strength", "Strength")];

fn defs() -> impl Iterator<Item = &'static Def> {
    PARTS.iter().flat_map(|p| p.iter()).flat_map(|c| c.rows.iter())
}
/// Every choice of the page.
fn choices() -> impl Iterator<Item = &'static Choice> {
    defs().flat_map(|d| -> Vec<&'static Choice> {
        match &d.kind {
            Kind::Cards(v, _) => v.iter().map(|x| &x.0).collect(),
            Kind::Seg(v) | Kind::Dots(v) => v.iter().collect(),
            _ => vec![],
        }
    })
}
/// Where the value of an option stands (the left island is chosen with one and taken off with another).
fn slot(o: u8) -> usize {
    if o == 30 { 12 } else { o as usize }
}
fn chosen(c: &Choice, b: &BarConf) -> bool {
    b.v[slot(c.2)] == c.3
}

/// What a click asks the bar: its option and value.
pub fn tile_opt(id: &str, b: &BarConf) -> Option<(u8, u8)> {
    match id {
        "b:places" => return Some((37, 1)),
        "b:key" => return Some((if b.v[KEY_IN as usize] == 0 { KEY_IN } else { KEY_OUT }, 0)),
        _ => {}
    }
    if let Some(c) = choices().find(|c| c.0 == id) {
        return Some((c.2, c.3));
    }
    defs().find(|d| d.id == id).and_then(|d| if let Kind::Switch(o) = d.kind { Some((o, 0)) } else { None })
}

/// The same change made at once in the page's own copy (the bar's answer comes a moment later). (Whether a key was in
/// the clipboard only the bar knows.)
pub fn tile_flip(id: &str, b: &mut BarConf) {
    match id {
        "b:places" => b.v[37] = 0,
        "b:key" => {}
        _ => match choices().find(|c| c.0 == id) {
            Some(c) => b.v[slot(c.2)] = c.3,
            None => {
                if let Some((o, _)) = tile_opt(id, b) {
                    b.v[o as usize] ^= 1;
                }
            }
        },
    }
}

/// Does this line mean anything as the others are set?
fn there(id: &str, b: &BarConf) -> bool {
    let (full, hides, moved) = (b.v[35] == 1, b.v[41] == 1, b.v[37]);
    match id {
        "fullpos" => full,
        // (2: the apps' own island was moved, so centre or left is up to the hand)
        "apps" => full || moved != 2,
        "b:places" => moved != 0 && !full,
        // Liquid Glass is one fixed glass: these two are the normal look's
        "b:transp" | "b:strength" => b.v[81] == 0,
        "max" => !hides,
        "b:calls" => hides || b.v[39] != MAX_RESERVE,
        "maker" => b.v[7] == 1,
        "b:key" => b.v[7] == 1 && b.v[9] == 1,
        _ => true,
    }
}

/// A bar slider as a setting of the menu.
pub fn bar_set(id: &'static str, name: &'static str, c: &BarConf) -> Set {
    Set { id, name, words: "", ctl: Ctl::Slider(if id == "b:transp" { c.transp } else { c.strength }) }
}

/// Where the signs and the words of the whole page stand in their line.
const IN: f32 = 14.0;
const SIGN: f32 = 18.0;
const WORDS: f32 = IN + SIGN + 12.0;
/// between two columns
const GAP: f32 = 12.0;
/// the dot of a slider
const DOT: f32 = 18.0;
/// a line of a card, the name over a card, the room under a card
const LINE: f32 = 43.0;
const HEAD: f32 = 31.0;
const UNDER: f32 = 9.0;

fn big(cx: &Cx, weight: u32) -> Sty {
    Sty::new(cx.z.fs, weight, (1.33 * cx.z.fs).round())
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
            "b:transp" | "b:strength" => format!("{:.0} %", v * 100.0),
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

/// A choice: all its things beside each other, the chosen one on a pill that glides.
struct Seg {
    _root: Node,
    pill: Shape,
    plate: Shape,
    names: Vec<Label>,
    list: &'static [Choice],
    /// its corner in the line (or the head of the page), and one place
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    now: Option<usize>,
    hot: Option<usize>,
    /// the parts of the page: a quiet pill
    tabs: bool,
}

impl Seg {
    /// It ends at `right`, in the middle of `h`.
    fn new(cx: &Cx, list: &'static [Choice], right: f32, high: f32, tabs: bool, into: &VisualCollection) -> Result<Seg> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let (mut root, c) = Node::group(k)?;
        let h = z.p(if tabs { 32.0 } else { 29.0 });
        let none = C(0.0, 0.0, 0.0, 0.0);
        let mut plate = Shape::new(k, z.p(9.0), t.fill, Some((z.hair(), t.line)))?;
        let pill = Shape::new(k, z.p(7.0), none, None)?;
        c.InsertAtTop(&plate.n.v)?;
        c.InsertAtTop(&pill.n.v)?;
        let st = Sty { size: if tabs { z.fs } else { 0.93 * z.fs }, ..big(cx, 500) };
        let mut names = vec![];
        let mut w = z.p(if tabs { 84.0 } else { 56.0 });
        for x in list {
            let mut l = Label::new(k, t.tx2)?;
            l.set(k, x.1, &st, 1e4);
            w = w.max(l.w.ceil() + 2.0 * z.p(if tabs { 15.0 } else { 11.0 }));
            c.InsertAtTop(&l.pic.sprite)?;
            names.push(l);
        }
        for (i, l) in names.iter_mut().enumerate() {
            l.place(k, i as f32 * w + ((w - l.w) / 2.0).round(), ((h - st.lh) / 2.0).round(), How::Now);
        }
        let all = w * list.len() as f32;
        let (x, y) = ((right - all).round(), ((high - h) / 2.0).round());
        root.at(k, x, y);
        plate.n.to_wh(k, all, h, How::Now);
        into.InsertAtTop(&root.v)?;
        Ok(Seg { _root: root, pill, plate, names, list, x, y, w, h, now: None, hot: None, tabs })
    }
    fn place(&self, i: usize) -> R {
        R::new(self.x + i as f32 * self.w, self.y, self.w, self.h)
    }
    fn set(&mut self, cx: &Cx, now: Option<usize>) {
        if self.now == now && now.is_some() {
            return;
        }
        let (k, z) = (&cx.k, &cx.z);
        let first = self.now.is_none();
        self.now = now;
        let m = z.p(2.0);
        if let Some(i) = now {
            self.pill.n.go(k, P::Y, m, How::Now);
            self.pill.n.go(k, P::H, self.h - 2.0 * m, How::Now);
            self.pill.n.flow(k, i as f32 * self.w + m, self.w - 2.0 * m, if first { How::Now } else { TILE });
        }
        self.pill.n.go(k, P::O, now.is_some() as u8 as f32, ease(120.0));
        self.look(cx, if first { 0.0 } else { 180.0 });
    }
    fn look(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.plate.fill.go(k, t.fill, ms);
        self.plate.line(k, t.line, ms);
        self.pill.fill.go(k, if self.tabs { t.fill2 } else { t.acc }, ms);
        for (i, l) in self.names.iter_mut().enumerate() {
            let on = self.now == Some(i);
            let c = match (on, self.tabs) {
                (true, false) => t.acc_ink,
                (true, true) => t.acc,
                _ if self.hot == Some(i) => t.tx,
                _ => t.tx2,
            };
            l.pic.color(k, c, ms);
        }
    }
}

/// A picture that can be chosen, its name under it.
struct Pane {
    id: &'static str,
    art: Art,
    root: Node,
    ring: Shape,
    pic: Pic,
    name: Label,
    r: R,
    on: bool,
    hot: bool,
}

impl Pane {
    fn new(cx: &Cx, x: &'static (Choice, Art), r: R, into: &VisualCollection) -> Result<Pane> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let (root, c) = root(cx, r, into)?;
        let mut ring = Shape::new(k, z.p(14.0), t.fill, Some((z.p(2.0), t.line)))?;
        ring.n.to_wh(k, r.w, r.h, How::Now);
        c.InsertAtTop(&ring.n.v)?;
        let mut pic = Pic::new(k, None)?;
        pic.n.at(k, z.p(6.0), z.p(6.0));
        c.InsertAtTop(&pic.sprite)?;
        let mut name = Label::new(k, t.tx)?;
        let st = big(cx, 500);
        name.set(k, x.0.1, &st, r.w - 2.0 * z.p(8.0));
        let foot = z.p(30.0);
        name.place(k, ((r.w - name.w) / 2.0).round(), r.h - foot + ((foot - st.lh) / 2.0).round() - z.p(1.0), How::Now);
        c.InsertAtTop(&name.pic.sprite)?;
        let mut p = Pane { id: x.0.0, art: x.1, root, ring, pic, name, r, on: false, hot: false };
        p.look(cx, 0.0);
        Ok(p)
    }
    fn look(&mut self, cx: &Cx, ms: f32) {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        self.ring.line(k, if self.on { t.acc } else if self.hot { t.tx2.a(0.55) } else { t.line }, ms);
        self.ring.fill.go(k, if self.on { t.acc(0.16) } else { t.fill }, ms);
        self.name.pic.color(k, if self.on { t.acc } else { t.tx }, ms);
        let (w, h) = (self.r.w - 2.0 * z.p(6.0), self.r.h - z.p(30.0) - z.p(6.0));
        let (art, acc, dark, s) = (self.art, t.acc, t.dark, z.s);
        let key = key_of(&(art, [acc.0, acc.1, acc.2].map(f32::to_bits), dark, w as i32, h as i32));
        self.pic.paint(k, w as i32, h as i32, key, &|cv| paint(cv, art, R::new(0.0, 0.0, w, h), acc, dark, s));
    }
}

/// A small desktop with the bar on it.
fn paint(cv: &Canvas, art: Art, r: R, acc: C, dark: bool, s: f32) {
    let round = cv.clip_round(r, 9.0 * s);
    let desk = |r: R, dark: bool| {
        let (ink, sheet) = if dark { (C::hex(0x0B1016), C::hex(0x1B232D)) } else { (C::hex(0xFFFFFF), C::hex(0xF7F9FC)) };
        let word = if dark { C::hex(0xFFFFFF).a(0.34) } else { C::hex(0x15202B).a(0.3) };
        cv.fill_round(r, 0.0, acc.a(1.0).mix(ink, if dark { 0.72 } else { 0.62 }));
        (sheet, word)
    };
    // a bar at the foot: `full` one strip, else three islands; the apps in its middle
    let bar = |r: R, sheet: C, word: C, full: bool| {
        let h = 15.0 * s;
        let y = r.b() - h - if full { 0.0 } else { 6.0 * s };
        let mid = 104.0 * s;
        if full {
            cv.fill_round(R::new(r.x, y, r.w, h), 0.0, sheet);
        } else {
            for (x, w) in [(r.x + 7.0 * s, 42.0 * s), (r.cx() - mid / 2.0, mid), (r.r() - 57.0 * s, 50.0 * s)] {
                cv.fill_round(R::new(x, y, w, h), 5.0 * s, sheet);
            }
        }
        let d = 7.0 * s;
        for i in 0..6 {
            let x = r.cx() - mid / 2.0 + 10.0 * s + i as f32 * 15.4 * s;
            cv.fill_round(R::new(x, y + (h - d) / 2.0, d, d), 2.0 * s, if i == 0 { acc } else { word });
        }
        cv.fill_round(R::new(r.x + 14.0 * s, y + h / 2.0 - 1.5 * s, 26.0 * s, 3.0 * s), 1.5 * s, word);
        cv.fill_round(R::new(r.r() - 47.0 * s, y + h / 2.0 - 1.5 * s, 30.0 * s, 3.0 * s), 1.5 * s, word);
    };
    // the menu over it
    let sheet_over = |r: R, sheet: C, word: C| {
        let (w, h) = (104.0 * s, (r.h - 36.0 * s).max(10.0 * s));
        let p = R::new(r.cx() - w / 2.0, r.b() - 26.0 * s - h, w, h);
        cv.fill_round(p, 6.0 * s, sheet);
        cv.fill_round(R::new(p.x + 7.0 * s, p.y + 7.0 * s, w - 14.0 * s, 7.0 * s), 3.5 * s, word.a(word.3 * 0.6));
        let rows = ((h - 22.0 * s) / (13.0 * s)).floor().max(0.0) as usize;
        for y in 0..rows {
            for x in 0..6 {
                cv.fill_round(R::new(p.x + 9.0 * s + x as f32 * 15.4 * s, p.y + 20.0 * s + y as f32 * 13.0 * s, 8.0 * s, 8.0 * s), 2.5 * s, if (x + y) % 5 == 0 { acc } else { word });
            }
        }
    };
    match art {
        Art::Theme(n) => {
            for (part, dark) in [(r, n != 2), (R::new(r.cx(), r.y, r.w / 2.0, r.h), false)].into_iter().take(if n == 0 { 2 } else { 1 }) {
                cv.clip(part);
                let (sheet, word) = desk(r, dark);
                sheet_over(r, sheet, word);
                bar(r, sheet, word, false);
                cv.unclip();
            }
        }
        Art::Islands | Art::Full => {
            let (sheet, word) = desk(r, dark);
            bar(r, sheet, word, art == Art::Full);
        }
    }
    if round {
        cv.pop_layer();
    }
}

/// An accent colour.
struct Dot {
    id: &'static str,
    root: Node,
    ring: Shape,
    fill: Shape,
    /// Windows' own has a sign
    sign: Option<Icon>,
    x: f32,
    side: f32,
    on: bool,
    hot: bool,
}

impl Dot {
    fn look(&mut self, cx: &Cx, ms: f32) {
        let t = &cx.t;
        self.ring.line(&cx.k, if self.on { t.tx } else if self.hot { t.tx2.a(0.7) } else { t.tx.a(0.0) }, ms);
    }
}

enum Body {
    Panes(Vec<Pane>),
    Seg(Seg),
    Switch(Knob),
    Slide(Slide),
    Dots(Vec<Dot>),
    Button(Btn),
}

/// One setting.
struct Row {
    def: &'static Def,
    root: Node,
    icon: Option<Icon>,
    name: Option<Label>,
    /// the thin line over it
    over: Shape,
    body: Body,
    /// where it stands in the list
    r: R,
    seen: bool,
}

struct Plate {
    head: Label,
    back: Option<Shape>,
    col: u8,
    rows: Vec<Row>,
}

/// One part of the page.
struct Part {
    root: Node,
    cards: Vec<Plate>,
    len: f32,
}

const PUSH: BtnLook = BtnLook { h: 29.0, pad: (14.0, 14.0), gap: 7.0, sign: 16.0, weight: 500, rad: 9.0, ink: |t| (t.tx, t.tx) };

impl Row {
    fn new(cx: &Cx, def: &'static Def, r: R, c: &BarConf, size: &Set, into: &VisualCollection) -> Result<Row> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let (root, kids) = root(cx, r, into)?;
        let mut over = Shape::new(k, 0.0, t.line, None)?;
        over.n.at(k, z.p(WORDS), 0.0);
        over.n.to_wh(k, r.w - z.p(WORDS) - z.p(IN), z.hair(), How::Now);
        over.n.go(k, P::O, 0.0, How::Now);
        kids.InsertAtTop(&over.n.v)?;
        let (mut icon, mut name) = (None, None);
        if !matches!(def.kind, Kind::Cards(..) | Kind::Slider) {
            icon = Some(sign(cx, set_sign(def.id), r.h, &kids)?);
            let mut l = Label::new(k, t.tx)?;
            let st = big(cx, 400);
            l.set(k, def.name, &st, r.w - z.p(WORDS) - z.p(60.0));
            l.place(k, z.p(WORDS), ((r.h - st.lh) / 2.0).round(), How::Now);
            kids.InsertAtTop(&l.pic.sprite)?;
            name = Some(l);
        }
        let right = r.w - z.p(IN);
        let body = match &def.kind {
            Kind::Cards(v, _) => {
                let gap = z.p(GAP);
                let at = |i: usize| ((r.w + gap) * i as f32 / v.len() as f32).round();
                Body::Panes(v.iter().enumerate().map(|(i, x)| Pane::new(cx, x, R::new(at(i), 0.0, at(i + 1) - gap - at(i), r.h), &kids)).collect::<Result<_>>()?)
            }
            Kind::Seg(v) => Body::Seg(Seg::new(cx, v, right + z.p(4.0), r.h, false, &kids)?),
            Kind::Switch(o) => match Knob::new(cx, Ctl::Switch(c.v[*o as usize] == 1), right, r.h, &kids)? {
                Some(n) => Body::Switch(n),
                None => return Err(windows::core::Error::empty()),
            },
            Kind::Slider => {
                let (set, steps) = if def.id == size.id { (Set { name: def.name, ..size.clone() }, ICONS.len()) } else { (bar_set(def.id, def.name, c), 0) };
                let mut s = Slide::new(cx, &set, R::new(0.0, 0.0, r.w, r.h), z.p(WORDS) + z.p(98.0), steps, &kids)?;
                s.hot = 1;
                s.heat(cx, 0);
                Body::Slide(s)
            }
            Kind::Dots(v) => {
                let (side, step) = (z.p(30.0), z.p(33.0));
                let mut out = vec![];
                for (i, x) in v.iter().enumerate() {
                    let left = right + z.p(5.0) - step * (v.len() - i) as f32 + (step - side);
                    let (mut root, c2) = Node::group(k)?;
                    root.at(k, left, ((r.h - side) / 2.0).round());
                    root.pivot(side / 2.0, side / 2.0);
                    let round = |d: f32, f: C, line: Option<(f32, C)>| -> Result<Shape> {
                        let mut s = Shape::new(k, d / 2.0, f, line)?;
                        s.n.at(k, ((side - d) / 2.0).round(), ((side - d) / 2.0).round());
                        s.n.to_wh(k, d, d, How::Now);
                        c2.InsertAtTop(&s.n.v)?;
                        Ok(s)
                    };
                    let ring = round(side, C(0.0, 0.0, 0.0, 0.0), Some((z.p(2.0), t.tx.a(0.0))))?;
                    let fill = round(z.p(20.0), dot_color(i, c), None)?;
                    let sign = if i == 0 {
                        let s = sign_icon(k, &cx.ic, "z4", C(1.0, 1.0, 1.0, 1.0))?;
                        s.place(side / 2.0, side / 2.0, z.p(14.0), How::Now);
                        c2.InsertAtTop(&s.visual())?;
                        Some(s)
                    } else {
                        None
                    };
                    kids.InsertAtTop(&root.v)?;
                    out.push(Dot { id: x.0, root, ring, fill, sign, x: left, side, on: false, hot: false });
                }
                Body::Dots(out)
            }
            Kind::Button(words) => {
                let mut b = Btn::new(cx, None, Some(words), &PUSH, Some(t.fill2), &kids)?;
                b.at(cx, right + z.p(4.0) - b.w, ((r.h - b.h) / 2.0).round());
                Body::Button(b)
            }
        };
        let mut row = Row { def, root, icon, name, over, body, r, seen: true };
        row.told(cx, c);
        Ok(row)
    }
    /// The bar's settings are these.
    fn told(&mut self, cx: &Cx, c: &BarConf) {
        let z = &cx.z;
        let right = self.r.w - z.p(IN);
        match (&mut self.body, &self.def.kind) {
            (Body::Panes(v), Kind::Cards(l, _)) => {
                for (p, x) in v.iter_mut().zip(l.iter()) {
                    let on = chosen(&x.0, c);
                    if p.on != on {
                        p.on = on;
                        p.look(cx, 180.0);
                    }
                }
            }
            (Body::Seg(s), Kind::Seg(l)) => s.set(cx, l.iter().position(|x| chosen(x, c))),
            (Body::Switch(k), Kind::Switch(o)) => k.set(cx, Ctl::Switch(c.v[*o as usize] == 1), 200.0),
            (Body::Slide(s), _) if s.hot < 2 => match s.id {
                "b:transp" => s.set(cx, Ctl::Slider(c.transp)),
                "b:strength" => s.set(cx, Ctl::Slider(c.strength)),
                _ => {}
            },
            (Body::Dots(v), Kind::Dots(l)) => {
                for (i, (p, x)) in v.iter_mut().zip(l.iter()).enumerate() {
                    p.on = chosen(x, c);
                    p.fill.fill.go(&cx.k, dot_color(i, c), 160.0);
                    p.look(cx, 180.0);
                }
            }
            (Body::Button(b), _) if self.def.id == "b:key" => {
                let saved = c.v[KEY_IN as usize] == 1;
                b.say(cx, if saved { "Remove" } else { "Paste" }, &PUSH);
                b.at(cx, right + z.p(4.0) - b.w, ((self.r.h - b.h) / 2.0).round());
                if let Some(n) = &mut self.name {
                    n.set(&cx.k, if saved { "Gemini key is saved" } else { "Gemini key" }, &big(cx, 400), self.r.w - z.p(WORDS) - z.p(90.0));
                }
            }
            _ => {}
        }
    }
    /// What the light can stand on: id, where in the list.
    fn places(&self) -> Vec<(&'static str, R)> {
        let r = self.r;
        let at = |x: R| R::new(r.x + x.x, r.y + x.y, x.w, x.h);
        match &self.body {
            Body::Panes(v) => v.iter().map(|p| (p.id, at(p.r))).collect(),
            Body::Seg(s) => s.list.iter().enumerate().map(|(i, x)| (x.0, at(s.place(i)))).collect(),
            Body::Switch(_) | Body::Slide(_) => vec![(self.def.id, r)],
            Body::Dots(v) => v.iter().map(|d| (d.id, at(R::new(d.x, ((r.h - d.side) / 2.0).round(), d.side, d.side)))).collect(),
            Body::Button(b) => vec![(self.def.id, at(R::new(b.x, b.y, b.w, b.h)))],
        }
    }
    fn touch(&mut self, cx: &Cx, id: &str, on: bool) {
        let mine = self.def.id == id;
        match &mut self.body {
            Body::Panes(v) => {
                if let Some(p) = v.iter_mut().find(|p| p.id == id) {
                    p.hot = on;
                    p.look(cx, 150.0);
                }
            }
            Body::Seg(s) => {
                if let Some(i) = s.list.iter().position(|x| x.0 == id) {
                    s.hot = if on { Some(i) } else { s.hot.filter(|h| *h != i) };
                    s.look(cx, 150.0);
                }
            }
            Body::Dots(v) => {
                if let Some(d) = v.iter_mut().find(|d| d.id == id) {
                    d.hot = on;
                    d.look(cx, 150.0);
                    d.root.go(&cx.k, P::S, if on { 1.1 } else { 1.0 }, LETGO);
                }
            }
            Body::Slide(s) if mine => {
                s.icon.ink(if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
                s.heat(cx, on as u8);
            }
            _ => {}
        }
        if let Some(i) = self.icon.as_ref().filter(|_| mine) {
            i.ink(if on { cx.t.tx } else { cx.t.tx2 }, 150.0);
        }
    }
    fn press(&mut self, cx: &Cx, id: &str, on: bool) {
        let mine = self.def.id == id;
        let how = if on { PRESS } else { LETGO };
        match &mut self.body {
            Body::Panes(v) => v.iter_mut().filter(|p| p.id == id).for_each(|p| p.root.go(&cx.k, P::S, if on { 0.97 } else { 1.0 }, how)),
            Body::Dots(v) => v.iter_mut().filter(|p| p.id == id).for_each(|p| p.root.go(&cx.k, P::S, if on { 0.88 } else { 1.1 }, how)),
            Body::Switch(k) if mine => k.press(cx, on),
            Body::Button(b) if mine => b.press(cx, on),
            _ => {}
        }
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.over.fill.go(k, t.line, ms);
        if let Some(i) = &self.icon {
            i.ink(t.tx2, ms);
        }
        if let Some(n) = &mut self.name {
            n.pic.color(k, t.tx, ms);
        }
        match &mut self.body {
            Body::Panes(v) => v.iter_mut().for_each(|p| p.look(cx, ms)),
            Body::Seg(s) => s.look(cx, ms),
            Body::Switch(k) => k.tint(cx, ms),
            Body::Slide(s) => s.tint(cx, ms),
            Body::Dots(v) => v.iter_mut().for_each(|d| {
                d.look(cx, ms);
                if let Some(s) = &d.sign {
                    s.ink(C(1.0, 1.0, 1.0, 1.0), ms);
                }
            }),
            Body::Button(b) => {
                b.tint(cx, ms);
                if let Some(s) = &mut b.back {
                    s.fill.go(k, t.fill2, ms);
                }
            }
        }
    }
}

fn dot_color(i: usize, c: &BarConf) -> C {
    C::hex(if i == 0 { c.win_accent } else { crate::ui::ACCENTS[(i - 1).min(crate::ui::ACCENTS.len() - 1)] })
}

// ---------------------------------------------------------------------------------------------------------------

pub struct SetPage {
    pub p: Page,
    pub back: Btn,
    pub list: Scroll,
    pub bar: Bar,
    tabs: Seg,
    parts: Vec<Part>,
    /// which part is seen
    pub tab: usize,
    /// round what the keyboard stands on: a chosen thing hides the light under it
    ring: Shape,
    /// the bar's settings as last told
    conf: BarConf,
}

impl SetPage {
    pub fn new(cx: &Cx, into: &VisualCollection) -> Result<SetPage> {
        let z = &cx.z;
        let p = Page::new(cx, z.p(16.0), into)?;
        let mut back = Btn::new(cx, Some("back"), Some("Settings"), &BACK, None, &p.c)?;
        back.at(cx, 0.0, ((z.hd - z.p(30.0)) / 2.0).round());
        let mut tabs = Seg::new(cx, &TABS, z.bw, z.hd, true, &p.c)?;
        tabs.set(cx, Some(0));
        let mut list = Scroll::new(&cx.k, z.bw, z.gh, z.p(18.0))?;
        list.n.at(&cx.k, 0.0, z.hd);
        p.c.InsertAtTop(&list.n.v)?;
        let bar = Bar::new(cx, &list, z.bw, z.hd, &p.c)?;
        let mut ring = Shape::new(&cx.k, z.p(10.0), C(0.0, 0.0, 0.0, 0.0), Some((z.p(2.0), cx.t.tx)))?;
        ring.n.go(&cx.k, P::O, 0.0, How::Now);
        Ok(SetPage { p, back, list, bar, tabs, parts: vec![], tab: 0, ring, conf: BarConf::default() })
    }

    /// Made once; then only what is new changes. `size`: the menu's own icon size.
    pub fn fill(&mut self, cx: &Cx, _d: &Snapshot, size: &Set) -> Result<()> {
        if self.parts.is_empty() {
            self.make(cx, size)?;
        }
        self.put(cx, size.id, size.ctl, _d);
        Ok(())
    }

    fn make(&mut self, cx: &Cx, size: &Set) -> Result<()> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let into = self.list.body.Children()?;
        let half = ((z.bw - z.p(GAP)) / 2.0).floor();
        let mut parts = vec![];
        for cards in PARTS {
            let (mut root, c) = Node::group(k)?;
            root.go(k, P::O, 0.0, How::Now);
            into.InsertAtTop(&root.v)?;
            let mut v = vec![];
            for card in cards {
                let (x, w) = match card.col {
                    0 => (0.0, half),
                    1 => (z.bw - half, half),
                    _ => (0.0, z.bw),
                };
                let mut head = Label::new(k, t.tx2)?;
                head.set(k, card.name, &big(cx, 600), w);
                c.InsertAtTop(&head.pic.sprite)?;
                let back = if card.col < 2 {
                    let mut s = Shape::new(k, z.p(14.0), t.fill, Some((z.hair(), t.line)))?;
                    s.n.at(k, x, 0.0);
                    s.n.to_wh(k, w, z.p(LINE), How::Now);
                    c.InsertAtTop(&s.n.v)?;
                    Some(s)
                } else {
                    None
                };
                let mut rows = vec![];
                for def in card.rows {
                    let h = if let Kind::Cards(_, h) = def.kind { z.p(h) } else { z.p(LINE) };
                    rows.push(Row::new(cx, def, R::new(x, 0.0, w, h), &self.conf, size, &c)?);
                }
                v.push(Plate { head, back, col: card.col, rows });
            }
            parts.push(Part { root, cards: v, len: 0.0 });
        }
        self.parts = parts;
        into.InsertAtTop(&self.ring.n.v)?;
        self.stand(cx, How::Now);
        self.parts[self.tab].root.go(k, P::O, 1.0, How::Now);
        self.list.len(k, self.parts[self.tab].len);
        self.bar.sync(cx, &self.list);
        Ok(())
    }

    /// Every line at its place: what means nothing now goes, the rest closes up.
    fn stand(&mut self, cx: &Cx, how: How) {
        let (k, z) = (&cx.k, &cx.z);
        for p in &mut self.parts {
            // how far the two columns go down
            let mut y = [z.p(2.0); 2];
            for c in &mut p.cards {
                let top = if c.col == 2 { y[0].max(y[1]) } else { y[c.col as usize] };
                let x = c.rows.first().map_or(0.0, |r| r.r.x);
                let st = big(cx, 600);
                c.head.place(k, x + z.p(4.0), top + ((z.p(HEAD) - st.lh) / 2.0).round(), how);
                let mut at = top + z.p(HEAD);
                let from = at;
                let mut first = true;
                for r in &mut c.rows {
                    let seen = there(r.def.id, &self.conf);
                    let fresh = seen && !r.seen;
                    r.seen = seen;
                    r.root.go(k, P::O, seen as u8 as f32, if how == How::Now { how } else { ease(if seen { 200.0 } else { 90.0 }) });
                    if !seen {
                        continue;
                    }
                    r.r.y = at;
                    r.root.go(k, P::Y, at, if fresh { How::Now } else { how });
                    r.over.n.go(k, P::O, !first as u8 as f32, if how == How::Now { how } else { ease(120.0) });
                    at += r.r.h;
                    first = false;
                }
                if let Some(b) = &mut c.back {
                    b.n.go(k, P::Y, from, how);
                    b.n.go(k, P::H, at - from, how);
                }
                let end = at + z.p(UNDER);
                if c.col == 2 { y = [end; 2] } else { y[c.col as usize] = end }
            }
            p.len = y[0].max(y[1]);
        }
    }

    /// Another part of the page.
    pub fn turn(&mut self, cx: &Cx, to: usize) {
        let to = to.min(TABS.len() - 1);
        self.tabs.set(cx, Some(to));
        let was = std::mem::replace(&mut self.tab, to);
        if was == to || self.parts.is_empty() {
            return;
        }
        let k = &cx.k;
        let side = if to > was { 1.0 } else { -1.0 } * cx.z.p(18.0);
        self.parts[was].root.go(k, P::O, 0.0, ease(90.0));
        self.parts[was].root.go(k, P::X, -side, ease(120.0));
        self.list.to(k, 0.0, How::Now);
        self.list.len(k, self.parts[to].len);
        self.bar.sync(cx, &self.list);
        let n = &mut self.parts[to].root;
        n.start(k, P::X, Some(side), 0.0, PAGE);
        n.go(k, P::O, 1.0, ease(180.0));
        self.ring.n.go(k, P::O, 0.0, ease(60.0));
    }

    /// The bar told what is set now (or a click changed it here first).
    pub fn bar(&mut self, cx: &Cx, c: &BarConf) {
        let before = std::mem::replace(&mut self.conf, *c);
        for r in self.parts.iter_mut().flat_map(|p| &mut p.cards).flat_map(|c| &mut c.rows) {
            r.told(cx, c);
        }
        if !self.parts.is_empty() && defs().any(|d| there(d.id, &before) != there(d.id, c)) {
            self.stand(cx, TILE);
            self.list.len(&cx.k, self.parts[self.tab].len);
            self.bar.sync(cx, &self.list);
        }
    }

    fn rows(&mut self) -> impl Iterator<Item = &mut Row> {
        let t = self.tab;
        self.parts.iter_mut().skip(t).take(1).flat_map(|p| &mut p.cards).flat_map(|c| &mut c.rows)
    }
    /// The parts, in the head of the page.
    pub fn heads(&self) -> Vec<(&'static str, R)> {
        TABS.iter().enumerate().map(|(i, t)| (t.0, self.tabs.place(i))).collect()
    }
    /// Everything the light can stand on, in reading order: what, where in the list, which stop of the Tab key, and
    /// how it looks (the light glides between things of one kind).
    pub fn places(&self) -> Vec<(&'static str, R, u8, u8)> {
        let Some(p) = self.parts.get(self.tab) else { return vec![] };
        let mut v = vec![];
        for (i, c) in p.cards.iter().enumerate() {
            for r in c.rows.iter().filter(|r| r.seen) {
                let g = match r.body {
                    Body::Switch(_) | Body::Slide(_) => 20,
                    Body::Dots(_) => 21,
                    Body::Panes(_) => 15,
                    _ => 22,
                };
                v.extend(r.places().into_iter().map(|(id, at)| (id, at, i as u8, g)));
            }
        }
        v
    }
    /// The track of a slider, in the list.
    pub fn track(&self, id: &str) -> Option<R> {
        self.parts.get(self.tab)?.cards.iter().flat_map(|c| &c.rows).find_map(|r| match &r.body {
            Body::Slide(s) if s.id == id => Some(R::new(r.r.x + s.x, r.r.y, s.w, r.r.h)),
            _ => None,
        })
    }
    /// What does not fit in its place, and the names of the colours.
    pub fn cut(&self, id: &str) -> Option<String> {
        if let Some(i) = id.strip_prefix("b:ac").and_then(|i| i.parse::<usize>().ok()) {
            return ["Same as Windows", "Sky", "Lavender", "Mint", "Amber", "Coral", "Violet"].get(i).map(|s| s.to_string());
        }
        self.parts.get(self.tab)?.cards.iter().flat_map(|c| &c.rows).filter(|r| r.def.id == id).filter_map(|r| r.name.as_ref()).find(|n| n.cut).map(|n| n.text.clone())
    }

    pub fn put(&mut self, cx: &Cx, id: &str, c: Ctl, _d: &Snapshot) {
        for r in self.parts.iter_mut().flat_map(|p| &mut p.cards).flat_map(|c| &mut c.rows) {
            if let Body::Slide(s) = &mut r.body
                && s.id == id
            {
                s.set(cx, c);
            }
        }
    }
    /// The light came or went. `keys`: by the keyboard.
    pub fn touch(&mut self, cx: &Cx, id: &str, on: bool, keys: bool) {
        if let Some(i) = TABS.iter().position(|t| t.0 == id) {
            self.tabs.hot = on.then_some(i);
            self.tabs.look(cx, 150.0);
            return;
        }
        let at = self.places().into_iter().find(|p| p.0 == id).map(|p| p.1);
        self.rows().for_each(|r| r.touch(cx, id, on));
        if let Some(r) = at.filter(|_| keys && on) {
            self.ring.n.at(&cx.k, r.x, r.y);
            self.ring.n.to_wh(&cx.k, r.w, r.h, How::Now);
        }
        self.ring.n.go(&cx.k, P::O, (on && keys && at.is_some()) as u8 as f32, ease(120.0));
    }
    pub fn press(&mut self, cx: &Cx, id: &str, on: bool) {
        self.rows().for_each(|r| r.press(cx, id, on));
    }
    /// A slider: 0 at rest, 1 under the mouse, 2 held.
    pub fn heat(&mut self, cx: &Cx, id: &str, h: u8) {
        self.rows().for_each(|r| {
            if let Body::Slide(s) = &mut r.body
                && s.id == id
            {
                s.heat(cx, h);
            }
        });
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.back.tint(cx, ms);
        self.tabs.look(cx, ms);
        self.ring.line(k, t.tx, ms);
        for c in self.parts.iter_mut().flat_map(|p| &mut p.cards) {
            c.head.pic.color(k, t.tx2, ms);
            if let Some(b) = &mut c.back {
                b.fill.go(k, t.fill, ms);
                b.line(k, t.line, ms);
            }
            c.rows.iter_mut().for_each(|r| r.tint(cx, ms));
        }
        self.bar.tint(cx, ms);
    }
}

#[cfg(test)]
mod bar_tests {
    use super::*;

    #[test]
    fn every_setting_has_a_sign_and_an_option_and_none_is_there_twice() {
        let b = BarConf::default();
        let mut ids: Vec<&str> = defs().map(|d| d.id).chain(choices().map(|c| c.0)).chain(TABS.iter().map(|t| t.0)).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
        let mut opts = vec![];
        for d in defs() {
            assert!(matches!(d.kind, Kind::Cards(..)) || set_sign(d.id) != "gear", "{}", d.id);
            match d.kind {
                Kind::Switch(o) => {
                    assert_eq!(tile_opt(d.id, &b), Some((o, 0)));
                    opts.push(o);
                }
                Kind::Button(_) => assert!(tile_opt(d.id, &b).is_some()),
                Kind::Cards(..) | Kind::Seg(_) | Kind::Dots(_) => assert_eq!(tile_opt(d.id, &b), None),
                Kind::Slider => {}
            }
        }
        // everything the old Settings window had
        for o in [2, 3, 7, 8, 14, 20, 21, 40, 41, 48, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81] {
            assert_eq!(opts.iter().filter(|x| **x == o).count(), 1, "{o}");
        }
        for o in [0, 1, 9, 12, 30, 35, 36, 39, 42, 43, 44, 45, 46, 47] {
            assert!(choices().any(|c| c.2 == o), "{o}");
        }
    }

    #[test]
    fn a_click_changes_the_page_at_once() {
        let mut b = BarConf::default();
        tile_flip("b:th2", &mut b);
        tile_flip("b:liquid", &mut b);
        assert_eq!((b.v[0], b.v[81]), (2, 1));
        // the left island: off, and on again with what is chosen
        tile_flip("b:noleft", &mut b);
        assert_eq!((b.v[12], tile_opt("b:noleft", &b), tile_opt("b:desk", &b)), (2, Some((30, 2)), Some((12, 1))));
        tile_flip("b:desk", &mut b);
        assert_eq!(b.v[12], 1);
        assert_eq!(tile_opt("b:key", &b), Some((KEY_IN, 0)));
        b.v[KEY_IN as usize] = 1;
        assert_eq!(tile_opt("b:key", &b), Some((KEY_OUT, 0)));
    }

    #[test]
    fn what_means_nothing_is_not_there() {
        let mut b = BarConf::default();
        assert!(!there("fullpos", &b) && there("apps", &b) && there("max", &b) && !there("b:places", &b) && !there("maker", &b) && !there("b:key", &b));
        b.v[37] = 2;
        assert!(!there("apps", &b) && there("b:places", &b));
        b.v[35] = 1;
        assert!(there("fullpos", &b) && there("apps", &b) && !there("b:places", &b));
        b.v[39] = MAX_RESERVE;
        assert!(!there("b:calls", &b));
        b.v[41] = 1;
        assert!(there("b:calls", &b) && !there("max", &b));
        (b.v[7], b.v[9]) = (1, 1);
        assert!(there("maker", &b) && there("b:key", &b));
    }
}
