//! What the pages are put together from: icons with a name, plates that hold the apps of a group or of a category, rows,
//! switches and sliders. Each knows how it looks, where its parts stand and how they move; what they mean is the menu's.
use super::icons::{Icon, Icons, Pict, app_icon, sheet_color, sheet_of, sign_icon};
use super::look::{Sz, Ton};
use super::scene::*;
use super::text::{Label, Sty};
use crate::gfx::C;
use rtbcore::startmenu::Ctl;
use std::rc::Rc;
use windows::UI::Composition::{ContainerVisual, VisualCollection};
use windows::core::{Interface, Result};

/// What every part needs: the kit, the pictures, colours and sizes.
#[derive(Clone)]
pub struct Cx {
    pub k: Rc<Kit>,
    pub ic: Rc<Icons>,
    pub t: Rc<Ton>,
    pub z: Sz,
}

// the page's motion table
pub const TILE: How = bez(300.0, 0.2, 1.05, 0.35, 1.0);
pub const GROUP: How = bez(320.0, 0.2, 1.05, 0.35, 1.0);
pub const POP: How = bez(260.0, 0.3, 1.5, 0.5, 1.0);
pub const PRESS: How = bez(70.0, 0.3, 1.0, 0.5, 1.0);
pub const LETGO: How = bez(220.0, 0.3, 1.6, 0.5, 1.0);
pub const PAGE: How = bez(320.0, 0.16, 1.1, 0.36, 1.0);
pub const GONE: How = bez(240.0, 0.3, 1.4, 0.5, 1.0);

/// "Microsoft Clipchamp" is "Clipchamp" where there is little room.
pub fn short(n: &str) -> &str {
    let mut s = n;
    for p in ["Microsoft ", "Google "] {
        if let Some(r) = s.strip_prefix(p).filter(|r| !r.trim().is_empty()) {
            s = r;
            break;
        }
    }
    for p in [" (64-bit)", " (64 bit)", " 64-bit", " 64 bit", " (x64)", " x64"] {
        if let Some(r) = s.strip_suffix(p).filter(|r| !r.trim().is_empty()) {
            return r;
        }
    }
    s
}

/// Takes a part away: it fades and shrinks, then it is gone for good.
pub fn leave<T: 'static>(cx: &Cx, wrap: &mut Node, root: Visual2, keep: T) {
    wrap.go(&cx.k, P::O, 0.0, ease(160.0));
    wrap.go(&cx.k, P::S, 0.5, GONE);
    let off = move || {
        let _k = keep;
        root.off();
    };
    if cx.k.motion.get() { cx.k.later(0.26, off) } else { off() }
}

/// A visual that can be taken out of the tree later.
pub struct Visual2(windows::UI::Composition::Visual);
impl Visual2 {
    pub fn of(n: &Node) -> Visual2 {
        Visual2(n.v.clone())
    }
    pub fn off(&self) {
        if let Ok(p) = self.0.Parent() {
            let _ = p.Children().and_then(|c| c.Remove(&self.0));
        }
    }
}

/// Part of the page that comes up when the menu opens, its row a little after the one below it.
pub struct Rise {
    pub n: Node,
    pub step: f32,
}

impl Rise {
    pub fn new(cx: &Cx, step: f32) -> Result<(Rise, VisualCollection)> {
        let (n, c) = Node::group(&cx.k)?;
        Ok((Rise { n, step }, c))
    }
    /// Before the menu opens, and after it closed.
    pub fn low(&mut self, cx: &Cx) {
        self.n.go(&cx.k, P::Y, cx.z.p(12.0), How::Now);
        self.n.go(&cx.k, P::O, 0.0, How::Now);
    }
    pub fn up(&mut self, cx: &Cx) {
        let i = self.step;
        self.n.go(&cx.k, P::Y, 0.0, bez(340.0, 0.16, 1.1, 0.36, 1.0).after(i * 13.0));
        self.n.go(&cx.k, P::O, 1.0, ease(140.0).after(i * 11.0));
    }
    pub fn down(&mut self, cx: &Cx) {
        self.n.go(&cx.k, P::Y, cx.z.p(12.0), ease(130.0));
        self.n.go(&cx.k, P::O, 0.0, ease(100.0));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// a plate: the apps of a group (small or big, the same icons move between both) or of a category

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// id, name
    App(String, String),
    /// a small stack: how many more, and the ids of the first four
    More(usize, Vec<String>),
    Add,
}

pub const MORE: &str = "+more";
pub const ADD: &str = "+add";

impl What {
    pub fn key(&self) -> &str {
        match self {
            What::App(id, _) => id,
            What::More(..) => MORE,
            What::Add => ADD,
        }
    }
}

pub struct Place {
    pub what: What,
    root: Node,
    kids: VisualCollection,
    icon: Option<Icon>,
    /// the stack or the plus: a small plate
    tool: Option<(Shape, Node, VisualCollection, Vec<Icon>)>,
    pub label: Label,
    /// in the plate
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    on: bool,
    lift: bool,
}

/// How a plate is divided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub small: bool,
    pub cols: usize,
    pub rows: usize,
    /// a category's card
    pub card: bool,
}

/// What of a group's frame the hand has: a side, the bottom, or a corner (both).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grab {
    /// -1 the left side, 1 the right one, 0 none
    pub x: i32,
    pub low: bool,
}

pub struct Plate {
    pub shape: Shape,
    /// the ring when something would be dropped here
    lit: Option<Shape>,
    under: VisualCollection,
    at: Node,
    c: ContainerVisual,
    kids: VisualCollection,
    pub places: Vec<Place>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub grid: Grid,
    /// the whole (press, hover of a small one)
    pub all: Node,
}

impl Plate {
    pub fn new(cx: &Cx, into: &VisualCollection) -> Result<Plate> {
        let t = &cx.t;
        let shape = Shape::new(&cx.k, cx.z.p(18.0), t.fill, Some((cx.z.hair(), t.line)))?;
        let (all, under) = Node::group(&cx.k)?;
        let c = cx.k.group()?;
        let kids = c.Children()?;
        under.InsertAtTop(&shape.n.v)?;
        under.InsertAtTop(&c)?;
        into.InsertAtTop(&all.v)?;
        Ok(Plate { shape, lit: None, under, at: Node::new(&c)?, c, kids, places: vec![], x: 0.0, y: 0.0, w: 0.0, h: 0.0, grid: Grid { small: false, cols: 2, rows: 2, card: false }, all })
    }

    /// Where the plate stands in its tile, and what is in it.
    #[allow(clippy::too_many_arguments)]
    pub fn set(&mut self, cx: &Cx, x: f32, y: f32, w: f32, h: f32, grid: Grid, list: &[What], how: How) -> Result<()> {
        let k = &cx.k;
        let z = &cx.z;
        let first = self.w == 0.0;
        let how = if first { How::Now } else { how };
        (self.x, self.y, self.w, self.h, self.grid) = (x, y, w, h, grid);
        self.shape.n.to_xy(k, x, y, how);
        self.shape.n.to_wh(k, w, h, how);
        self.shape.radius(k, if grid.small { (z.ic * 0.27).round() } else { z.p(14.0) }, if first { 0.0 } else { 320.0 });
        self.shape.fill.go(k, if grid.small { cx.t.fill2 } else { cx.t.fill }, 160.0);
        self.all.pivot(x + w / 2.0, y + h / 2.0);
        if !grid.small {
            // (one that was a folder under the hand kept the folder's hover, a little too big for its frame)
            self.all.go(k, P::S, 1.0, how);
            self.all.go(k, P::Y, 0.0, how);
        }
        self.at.to_xy(k, x, y, how);
        if let Some(l) = &mut self.lit {
            l.n.to_xy(k, x, y, how);
            l.n.to_wh(k, w, h, how);
        }
        // who leaves
        let mut i = 0;
        while i < self.places.len() {
            if list.iter().any(|s| s.key() == self.places[i].what.key()) {
                i += 1;
                continue;
            }
            let mut p = self.places.remove(i);
            p.root.go(k, P::O, 0.0, ease(160.0));
            p.root.go(k, P::S, 0.4, GONE);
            let root = Visual2::of(&p.root);
            let off = move || {
                let _p = p;
                root.off();
            };
            if k.motion.get() { k.later(0.23, off) } else { off() }
        }
        for (i, s) in list.iter().enumerate() {
            let at = match self.places[i..].iter().position(|p| p.what.key() == s.key()).map(|a| a + i) {
                Some(at) => at,
                None => {
                    self.places.push(Place::new(cx, s.clone(), &self.kids)?);
                    self.places.len() - 1
                }
            };
            self.places.swap(at, i);
            let p = &mut self.places[i];
            let fresh = p.w == 0.0;
            p.set(cx, s, grid, i, w, h, if fresh { How::Now } else { how })?;
            if fresh {
                p.root.start(k, P::O, Some(0.0), 1.0, ease(160.0));
                p.root.start(k, P::S, Some(0.4), 1.0, GONE);
            }
        }
        Ok(())
    }

    pub fn place(&mut self, key: &str) -> Option<&mut Place> {
        self.places.iter_mut().find(|p| p.what.key() == key)
    }

    /// Something would be dropped here.
    pub fn light(&mut self, cx: &Cx, on: bool) {
        if self.lit.is_none() {
            if !on {
                return;
            }
            let rad = if self.grid.small { (cx.z.ic * 0.27).round() } else { cx.z.p(14.0) };
            let Ok(mut l) = Shape::new(&cx.k, rad, cx.t.acc(0.18), Some((cx.z.p(2.0), cx.t.acc))) else { return };
            l.n.to_xy(&cx.k, self.x, self.y, How::Now);
            l.n.to_wh(&cx.k, self.w, self.h, How::Now);
            l.n.go(&cx.k, P::O, 0.0, How::Now);
            let _ = self.under.InsertBelow(&l.n.v, &self.c);
            self.lit = Some(l);
        }
        if let Some(l) = &mut self.lit {
            l.radius(&cx.k, if self.grid.small { (cx.z.ic * 0.27).round() } else { cx.z.p(14.0) }, 0.0);
            l.n.go(&cx.k, P::O, on as u8 as f32, ease(160.0));
        }
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        self.shape.fill.go(&cx.k, if self.grid.small { cx.t.fill2 } else { cx.t.fill }, ms);
        self.shape.line(&cx.k, cx.t.line, ms);
        if let Some(l) = self.lit.take() {
            l.n.off();
        }
        for p in &mut self.places {
            p.tint(cx, ms);
        }
    }
}

impl Place {
    fn new(cx: &Cx, what: What, into: &VisualCollection) -> Result<Place> {
        let (root, kids) = Node::group(&cx.k)?;
        let tool = !matches!(what, What::App(..));
        let label = Label::new(&cx.k, if tool { cx.t.tx2 } else { cx.t.tx })?;
        kids.InsertAtTop(&label.pic.sprite)?;
        into.InsertAtTop(&root.v)?;
        Ok(Place { what, root, kids, icon: None, tool: None, label, x: 0.0, y: 0.0, w: 0.0, h: 0.0, on: false, lift: false })
    }

    #[allow(clippy::too_many_arguments)]
    fn set(&mut self, cx: &Cx, what: &What, g: Grid, i: usize, w: f32, h: f32, how: How) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        let new = self.what != *what;
        self.what = what.clone();
        let cols = if g.small { 2 } else { g.cols };
        let (c, r) = ((i % cols) as f32, (i / cols) as f32);
        if g.small {
            (self.x, self.y, self.w, self.h) = (w * (0.12 + 0.4 * c), h * (0.12 + 0.4 * r), w * 0.36, h * 0.36);
        } else {
            // close together, one beside the other: no gap where a click finds nothing
            // (a block one cell wide needs its room for the names)
            let (px, py) = (if w < z.cw { 2.0 } else { 4.0 } * z.s, 3.0 * z.s);
            let (cw, rh) = ((w - 2.0 * px) / g.cols as f32, (h - 2.0 * py) / g.rows as f32);
            (self.x, self.y) = ((cw * c + px).round(), (rh * r + py).round());
            (self.w, self.h) = ((cw * (c + 1.0) + px).round() - self.x, (rh * (r + 1.0) + py).round() - self.y);
        }
        let (pi, fs, lh, gap, top) = self.inner(cx, g);
        self.root.to_xy(k, self.x, self.y, how);
        self.root.pivot(self.w / 2.0, self.h / 2.0);
        // the name under the icon
        let text = match what {
            What::App(_, n) => short(n).to_string(),
            What::More(n, _) => format!("{n} more"),
            What::Add => "Add".into(),
        };
        let mut st = Sty::new(fs, 400, lh).center();
        st.near = 0.15 * z.s;
        // (in steps: a width that is dragged does not write every name again for each pixel)
        let step = if self.w < 48.0 * z.s { 2.0 } else { 4.0 };
        let room = ((self.w - z.s) / step).floor() * step;
        if g.small {
            // it fades where it stands, and takes no room
            self.label.pic.n.go(k, P::O, 0.0, How::Now);
        } else {
            self.label.set(k, &text, &st, room);
            self.label.place(k, ((self.w - room) / 2.0).round(), (top + pi + gap).round(), how);
            self.label.pic.n.go(k, P::O, 1.0, ease(200.0).after(80.0));
        }
        match what {
            What::App(id, _) => {
                if self.icon.is_none() {
                    let i = app_icon(k, &cx.ic, id, true)?;
                    self.kids.InsertAtBottom(&i.visual())?;
                    self.icon = Some(i);
                }
                self.look(cx, g, how);
            }
            What::More(..) | What::Add => {
                if new {
                    if let Some((s, n, ..)) = self.tool.take() {
                        s.n.off();
                        n.off();
                    }
                }
                if self.tool.is_none() {
                    let s = Shape::new(k, pi * 0.27, cx.t.fill2, None)?;
                    let (n, c) = Node::group(k)?;
                    self.kids.InsertAtBottom(&n.v)?;
                    self.kids.InsertAtBottom(&s.n.v)?;
                    let mut icons = vec![];
                    if let What::More(_, ids) = what {
                        for id in ids.iter().take(4) {
                            let i = app_icon(k, &cx.ic, id, false)?;
                            c.InsertAtTop(&i.visual())?;
                            icons.push(i);
                        }
                    } else {
                        let i = sign_icon(k, &cx.ic, "plus", cx.t.tx2)?;
                        c.InsertAtTop(&i.visual())?;
                        icons.push(i);
                    }
                    self.tool = Some((s, n, c, icons));
                }
                if let Some((s, n, _, icons)) = &mut self.tool {
                    let x = ((self.w - pi) / 2.0).round();
                    s.n.to_xy(k, x, top, how);
                    s.n.to_wh(k, pi, pi, how);
                    s.n.pivot(pi / 2.0, pi / 2.0);
                    n.to_xy(k, x, top, how);
                    n.pivot(pi / 2.0, pi / 2.0);
                    if matches!(what, What::Add) {
                        icons[0].place(pi / 2.0, pi / 2.0, pi * 0.44, how);
                    } else {
                        let (m, gap) = ((pi * 0.34).round(), (pi * 0.08).round());
                        let a = ((pi - 2.0 * m - gap) / 2.0).round() + m / 2.0;
                        for (i, ic) in icons.iter().enumerate() {
                            ic.place(a + (i % 2) as f32 * (m + gap), a + (i / 2) as f32 * (m + gap), m, how);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Icon, type, line, gap and the icon's top: as large as the place allows.
    fn inner(&self, cx: &Cx, g: Grid) -> (f32, f32, f32, f32, f32) {
        let z = &cx.z;
        let (fs, gap) = ((z.nfs - z.s).max(11.0 * z.s), 2.0 * z.s);
        let lh = 1.2 * fs;
        // a place as large as a tile has the page's icon, a closer one a little less
        let large = !g.card && self.w >= 0.8 * z.cw;
        let (least, most) = (24.0 * z.s, (if large { z.ic } else { 0.9 * z.ic }).max(24.0 * z.s));
        let pi = if g.small { self.w.round() } else { (self.h - gap - lh - 2.0 * z.s).min(self.w - 8.0 * z.s).clamp(least, most).round() };
        (pi, fs, lh, gap, ((self.h - pi - gap - lh) / 2.0).round())
    }

    /// The icon's place and size, for how it is touched now.
    fn look(&self, cx: &Cx, g: Grid, how: How) {
        let z = &cx.z;
        let Some(i) = &self.icon else { return };
        if g.small {
            i.place(self.w / 2.0, self.h / 2.0, self.w, how);
            return;
        }
        let (pi, _, _, _, top) = self.inner(cx, g);
        let left = ((self.w - pi) / 2.0).round();
        let (up, big) = if self.on { (z.p(1.0), 1.07) } else { (0.0, 1.0) };
        i.place(left + pi / 2.0, top + pi / 2.0 - up, pi * big, how);
    }
    pub fn hover(&mut self, cx: &Cx, g: Grid, on: bool) {
        self.on = on;
        self.look(cx, g, POP);
        if let Some((s, n, ..)) = &mut self.tool {
            let v = if on { 1.07 } else { 1.0 };
            s.n.go(&cx.k, P::S, v, POP);
            n.go(&cx.k, P::S, v, POP);
        }
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        self.root.go(&cx.k, P::S, if on { 0.955 } else { 1.0 }, if on { PRESS } else { LETGO });
    }
    /// It is carried: its place stays empty.
    pub fn lift(&mut self, cx: &Cx, on: bool) {
        self.lift = on;
        self.root.go(&cx.k, P::O, !on as u8 as f32, if on { How::Now } else { ease(160.0) });
    }
    pub fn is_lifted(&self) -> bool {
        self.lift
    }
    pub fn icon(&self) -> Option<&Icon> {
        self.icon.as_ref()
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        let tool = self.tool.is_some();
        self.label.pic.color(&cx.k, if tool { cx.t.tx2 } else { cx.t.tx }, ms);
        if let Some((s, _, _, icons)) = &mut self.tool {
            s.fill.go(&cx.k, cx.t.fill2, ms);
            icons.iter().for_each(|i| i.ink(cx.t.tx2, ms));
        }
    }
}

/// What a plate shows of a list: with more apps than places the last place is the stack.
pub fn shows(ids: &[String], places: usize, small: bool, plus: bool, name: &dyn Fn(&str) -> String) -> Vec<What> {
    let app = |id: &String| What::App(id.clone(), name(id));
    if small {
        return ids.iter().take(4).map(app).collect();
    }
    let mut v: Vec<What> = ids.iter().take(if ids.len() > places { places - 1 } else { places }).map(app).collect();
    if ids.len() > places {
        v.push(What::More(ids.len() - places + 1, ids[places - 1..].iter().take(4).cloned().collect()));
    } else if ids.len() < places && plus {
        v.push(What::Add);
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------
// a tile of the favourites

pub struct Tile {
    pub key: String,
    pub root: Node,
    pub rise: Rise,
    pub wrap: Node,
    kids: VisualCollection,
    pub icon: Option<Icon>,
    plus: Option<(Shape, Icon)>,
    ring: Option<Shape>,
    pub name: Label,
    pub plate: Option<Plate>,
    /// the bars that show where it can be pulled: left, right, below
    edges: Option<[Shape; 3]>,
    /// its place on the grid, in pixels
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    on: bool,
}

pub enum Face<'a> {
    App { id: &'a str, name: &'a str },
    Group { name: &'a str, grid: Grid, list: Vec<What> },
    Add,
}

impl Tile {
    pub fn new(cx: &Cx, key: &str, into: &VisualCollection) -> Result<Tile> {
        let k = &cx.k;
        let (root, rc) = Node::group(k)?;
        let (rise, sc) = Rise::new(cx, 4.0)?;
        let (wrap, kids) = Node::group(k)?;
        rc.InsertAtTop(&rise.n.v)?;
        sc.InsertAtTop(&wrap.v)?;
        into.InsertAtTop(&root.v)?;
        let name = Label::new(k, cx.t.tx)?;
        kids.InsertAtTop(&name.pic.sprite)?;
        Ok(Tile { key: key.to_string(), root, rise, wrap, kids, icon: None, plus: None, ring: None, name, plate: None, edges: None, x: 0.0, y: 0.0, w: 0.0, h: 0.0, on: false })
    }

    /// The middle of its icon.
    fn mid(cx: &Cx) -> (f32, f32) {
        let z = &cx.z;
        (((z.cw - z.ic) / 2.0).round() + z.ic / 2.0, z.top + z.ic / 2.0)
    }

    pub fn set(&mut self, cx: &Cx, face: Face, w: f32, h: f32, how: How) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        if self.w != w
            && let Some(r) = self.ring.take()
        {
            r.n.off();
        }
        (self.w, self.h) = (w, h);
        self.wrap.pivot(w / 2.0, h / 2.0);
        // (in steps, see `Place::set`)
        let room = |side: f32| ((w - side) / 8.0).floor() * 8.0;
        let st = Sty::new(z.nfs, 400, 1.28 * z.nfs).center();
        // under the icon; the first time where it belongs, later it glides there
        let under = z.top + z.ic + z.tg;
        let named = if self.name.x == 0.0 { How::Now } else { how };
        match face {
            Face::App { id, name } => {
                if self.icon.is_none() {
                    let i = app_icon(k, &cx.ic, id, true)?;
                    self.kids.InsertAtBottom(&i.visual())?;
                    self.icon = Some(i);
                }
                let r = room(z.p(8.0));
                self.name.set(k, name, &st.lines(2), r);
                self.name.place(k, ((w - r) / 2.0).round(), under, named);
                self.look(cx, how);
            }
            Face::Add => {
                if self.plus.is_none() {
                    let mut s = Shape::new(k, z.ic * 0.27, cx.t.fill, Some((z.p(1.5), cx.t.fill2)))?;
                    let i = sign_icon(k, &cx.ic, "plus", cx.t.tx2)?;
                    s.n.to_wh(k, z.ic, z.ic, How::Now);
                    s.n.pivot(z.ic / 2.0, z.ic / 2.0);
                    self.kids.InsertAtTop(&s.n.v)?;
                    self.kids.InsertAtTop(&i.visual())?;
                    self.plus = Some((s, i));
                }
                if let Some((s, i)) = &mut self.plus {
                    let (mx, my) = Self::mid(cx);
                    s.n.to_wh(k, z.ic, z.ic, how);
                    s.n.pivot(z.ic / 2.0, z.ic / 2.0);
                    s.radius(k, (z.ic * 0.27).round(), 0.0);
                    s.n.to_xy(k, mx - z.ic / 2.0, my - z.ic / 2.0, how);
                    i.place(mx, my, z.ic * 0.44, how);
                }
                let r = room(z.p(8.0));
                self.name.set(k, "Add", &st, r);
                self.name.pic.color(k, cx.t.tx2, 0.0);
                self.name.place(k, ((w - r) / 2.0).round(), under, named);
            }
            Face::Group { name, grid, list } => {
                if self.plate.is_none() {
                    let c = k.group()?;
                    self.kids.InsertAtBottom(&c)?;
                    self.plate = Some(Plate::new(cx, &c.Children()?)?);
                    let bar = || Shape::new(k, z.p(2.5), cx.t.tx2, None);
                    let mut e = [bar()?, bar()?, bar()?];
                    for (i, s) in e.iter_mut().enumerate() {
                        let (w, h) = if i == 2 { (z.p(28.0), z.p(5.0)) } else { (z.p(5.0), z.p(28.0)) };
                        s.n.to_wh(k, w, h, How::Now);
                        s.n.pivot(w / 2.0, h / 2.0);
                        s.n.go(k, P::O, 0.0, How::Now);
                        s.n.go(k, P::S, 0.5, How::Now);
                        self.kids.InsertAtTop(&s.n.v)?;
                    }
                    self.edges = Some(e);
                }
                let (px, py, pw, ph) = Self::plate_at(cx, grid.small, w, h);
                if let Some(p) = &mut self.plate {
                    p.set(cx, px, py, pw, ph, grid, &list, how)?;
                }
                let r = room(z.p(20.0));
                self.name.set(k, name, &st, r);
                let first = self.name.x == 0.0;
                let (nx, ny) = (((w - r) / 2.0).round(), if grid.small { under } else { z.gname_y(h) });
                self.name.place(k, nx, ny, named);
                let at = self.bars(cx);
                for (e, (x, y)) in self.edges.iter_mut().flatten().zip(at) {
                    e.n.to_xy(k, x, y, if first { How::Now } else { how });
                }
            }
        }
        Ok(())
    }

    /// The plate in a tile of this size.
    pub fn plate_at(cx: &Cx, small: bool, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let z = &cx.z;
        if small { (((w - z.ic) / 2.0).round(), z.top, z.ic, z.ic) } else { (z.p(4.0), z.p(4.0), w - 2.0 * z.p(4.0), z.gname_y(h) - z.p(6.0)) }
    }
    /// Where the bars stand: on the left and the right edge of the plate, and on the one below.
    fn bars(&self, cx: &Cx) -> [(f32, f32); 3] {
        let z = &cx.z;
        let (small, px, low, pw) = self.plate.as_ref().map_or((true, 0.0, 0.0, 0.0), |p| (p.grid.small, p.x, p.y + p.h, p.w));
        let y = z.p(4.0) + ((z.gname_y(self.h) - z.p(6.0)) / 2.0 - z.p(14.0)).round();
        let side = |left: bool| (self.edge_x(cx, left, small) + z.p(5.5), y);
        [side(true), side(false), ((px + pw / 2.0 - z.p(14.0)).round(), low + if small { z.p(1.0) } else { -z.p(2.0) })]
    }
    /// What the pointer would pull here (from the tile's corner).
    pub fn grab_at(&self, cx: &Cx, x: f32, y: f32) -> Option<Grab> {
        let z = &cx.z;
        let p = self.plate.as_ref()?;
        let (small, low) = (p.grid.small, p.y + p.h);
        // (a small one's name comes close under its picture)
        let (up, down) = if small { (z.p(3.0), z.p(7.0)) } else { (z.p(6.0), z.p(6.0)) };
        if y < z.p(4.0) || y >= low + down {
            return None;
        }
        let side = [-1, 1].into_iter().find(|s| {
            let ex = self.edge_x(cx, *s < 0, small);
            x >= ex && x < ex + z.p(16.0)
        });
        match side {
            Some(s) => Some(Grab { x: s, low: y >= low - z.p(10.0) }),
            None => (y >= low - up && x >= p.x && x < p.x + p.w).then_some(Grab { x: 0, low: true }),
        }
    }
    /// The 16 pixels where the edge can be pulled.
    pub fn edge_x(&self, cx: &Cx, left: bool, small: bool) -> f32 {
        let z = &cx.z;
        let w16 = z.p(16.0);
        let half = (z.ic / 2.0).round() + z.p(17.0);
        match (small, left) {
            (false, true) => -z.p(4.0),
            (false, false) => self.w + z.p(4.0) - w16,
            (true, true) => (self.w / 2.0).round() - half,
            (true, false) => (self.w / 2.0).round() + half - w16,
        }
    }
    /// The bars: seen, what is under the mouse (a corner: two of them), how far they follow the pull.
    pub fn edges(&mut self, cx: &Cx, seen: bool, on: Option<Grab>, pull: (f32, f32)) {
        let at = self.bars(cx);
        let Some(e) = &mut self.edges else { return };
        for (i, s) in e.iter_mut().enumerate() {
            let me = on.is_some_and(|g| [g.x < 0, g.x > 0, g.low][i]);
            s.n.go(&cx.k, P::O, if me { 1.0 } else if seen { 0.6 } else { 0.0 }, ease(150.0));
            s.n.go(&cx.k, P::S, if me { 1.25 } else if seen { 1.0 } else { 0.5 }, LETGO);
            s.fill.go(&cx.k, if me { cx.t.acc } else { cx.t.tx2 }, 150.0);
            let how = if pull != (0.0, 0.0) { How::Spring(60.0, 1.0) } else { GROUP };
            let (x, y) = if me { (pull.0.round(), pull.1.round()) } else { (0.0, 0.0) };
            if i == 2 { s.n.go(&cx.k, P::Y, at[i].1 + y, how) } else { s.n.go(&cx.k, P::X, at[i].0 + x, how) }
        }
    }
    /// The frame around a group whose edge is pulled.
    pub fn pulled(&mut self, cx: &Cx, on: bool) {
        if let Some(p) = &mut self.plate {
            p.shape.line(&cx.k, if on { cx.t.acc(0.6) } else { cx.t.line }, 200.0);
        }
    }

    fn look(&self, cx: &Cx, how: How) {
        let (mx, my) = Self::mid(cx);
        let joined = self.ring.as_ref().is_some_and(|r| r.n.to(P::O) > 0.0);
        let (up, s) = if joined { (0.0, 0.82) } else if self.on { (cx.z.p(2.0), 1.06) } else { (0.0, 1.0) };
        if let Some(i) = &self.icon {
            i.place(mx, my - up, cx.z.ic * s, how);
        }
    }
    pub fn hover(&mut self, cx: &Cx, on: bool) {
        self.on = on;
        self.look(cx, POP);
        let k = &cx.k;
        if let Some((s, i)) = &mut self.plus {
            let (mx, my) = Self::mid(cx);
            let up = if on { cx.z.p(2.0) } else { 0.0 };
            s.n.go(k, P::S, if on { 1.06 } else { 1.0 }, POP);
            s.n.go(k, P::Y, my - cx.z.ic / 2.0 - up, POP);
            i.place(mx, my - up, cx.z.ic * 0.44, POP);
            i.turn(if on { 90.0 } else { 0.0 }, bez(300.0, 0.3, 1.6, 0.5, 1.0));
        }
        if let Some(p) = self.plate.as_mut().filter(|p| p.grid.small) {
            p.all.go(k, P::S, if on { 1.06 } else { 1.0 }, POP);
            p.all.go(k, P::Y, if on { -cx.z.p(2.0) } else { 0.0 }, POP);
        }
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        let h = if on { PRESS } else { LETGO };
        match self.plate.as_mut() {
            Some(p) if p.grid.small => p.all.go(&cx.k, P::S, if on { 0.94 } else if self.on { 1.06 } else { 1.0 }, h),
            Some(_) => {}
            None => self.wrap.go(&cx.k, P::S, if on { 0.955 } else { 1.0 }, h),
        }
    }
    /// Something would be dropped on it.
    pub fn join(&mut self, cx: &Cx, on: bool) {
        if let Some(p) = &mut self.plate {
            return p.light(cx, on);
        }
        let (k, z) = (&cx.k, &cx.z);
        if self.ring.is_none() {
            if !on || self.icon.is_none() {
                return;
            }
            let side = z.ic + 2.0 * z.p(8.0);
            let Ok(mut r) = Shape::new(k, side * 0.3, cx.t.acc(0.18), Some((z.p(2.0), cx.t.acc))) else { return };
            let (mx, my) = Self::mid(cx);
            r.n.at(k, mx - side / 2.0, my - side / 2.0);
            r.n.to_wh(k, side, side, How::Now);
            r.n.pivot(side / 2.0, side / 2.0);
            r.n.go(k, P::O, 0.0, How::Now);
            r.n.go(k, P::S, 0.8, How::Now);
            let _ = self.kids.InsertAtBottom(&r.n.v);
            self.ring = Some(r);
        }
        if let Some(r) = &mut self.ring {
            r.n.go(k, P::O, on as u8 as f32, ease(130.0));
            r.n.go(k, P::S, if on { 1.0 } else { 0.8 }, bez(250.0, 0.3, 1.6, 0.5, 1.0));
        }
        self.look(cx, POP);
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        let k = &cx.k;
        self.name.pic.color(k, if self.plus.is_some() { cx.t.tx2 } else { cx.t.tx }, ms);
        if let Some((s, i)) = &mut self.plus {
            s.fill.go(k, cx.t.fill, ms);
            s.line(k, cx.t.fill2, ms);
            i.ink(cx.t.tx2, ms);
        }
        if let Some(r) = self.ring.take() {
            r.n.off();
        }
        if let Some(p) = &mut self.plate {
            p.tint(cx, ms);
        }
        if let Some(e) = &mut self.edges {
            e.iter_mut().for_each(|s| s.fill.go(k, cx.t.tx2, ms));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// a line of Recent, on the first page and on its own

pub struct RecRow {
    pub key: String,
    pub root: Node,
    pub rise: Rise,
    pub wrap: Node,
    icon: Icon,
    name: Label,
    sub: Label,
    pub fresh: bool,
    pub err: bool,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    base: (f32, f32, f32),
    step: u32,
}

impl RecRow {
    #[allow(clippy::too_many_arguments)]
    pub fn new(cx: &Cx, key: &str, app: Option<&str>, name: &str, folder: bool, sub: &str, fresh: bool, w: f32, into: &VisualCollection) -> Result<RecRow> {
        let (k, z) = (&cx.k, &cx.z);
        let (root, rc) = Node::group(k)?;
        let (rise, sc) = Rise::new(cx, 4.0)?;
        let (wrap, c) = Node::group(k)?;
        rc.InsertAtTop(&rise.n.v)?;
        sc.InsertAtTop(&wrap.v)?;
        into.InsertAtTop(&root.v)?;
        wrap.pivot(w / 2.0, z.fr / 2.0);
        let icon = match app {
            Some(id) => app_icon(k, &cx.ic, id, false)?,
            None => Icon::new(k, &cx.ic, Pict::Sheet(sheet_of(name, folder)), false, None)?,
        };
        let base = Self::base(cx);
        icon.place(base.0, base.1, base.2, How::Now);
        c.InsertAtTop(&icon.visual())?;
        let mut r = RecRow { key: key.to_string(), root, rise, wrap, icon, name: Label::new(k, cx.t.tx)?, sub: Label::new(k, cx.t.tx2)?, fresh, err: false, x: 0.0, y: 0.0, w, base, step: z.step };
        c.InsertAtTop(&r.name.pic.sprite)?;
        c.InsertAtTop(&r.sub.pic.sprite)?;
        r.words(cx, name, sub);
        r.tint(cx, 0.0);
        Ok(r)
    }
    /// The icon's middle and side.
    fn base(cx: &Cx) -> (f32, f32, f32) {
        let z = &cx.z;
        (z.p(12.0) + z.ri / 2.0, ((z.fr - z.ri) / 2.0).round() + z.ri / 2.0, z.ri)
    }
    fn words(&mut self, cx: &Cx, name: &str, sub: &str) {
        let (k, z) = (&cx.k, &cx.z);
        let x = z.p(12.0) + z.ri + z.p(11.0);
        let room = ((self.w - x - z.p(8.0)) / 8.0).floor() * 8.0;
        let small = (0.9 * z.nfs).max(10.5 * z.s);
        let (a, b) = (1.3 * z.nfs, 1.3 * small);
        let top = ((z.fr - a - b) / 2.0).round();
        self.name.set(k, name, &Sty::new(z.nfs, 400, a), room);
        self.name.place(k, x, top, How::Now);
        self.sub.set(k, sub, &Sty::new(small, 400, b), room);
        self.sub.place(k, x, top + a, How::Now);
    }
    /// Another width (the line beside Recent is dragged). The words are only cut anew every few pixels.
    pub fn wide(&mut self, cx: &Cx, w: f32) {
        if self.w == w && self.step == cx.z.step {
            return;
        }
        if self.step != cx.z.step {
            self.step = cx.z.step;
            self.base = Self::base(cx);
            self.icon.place(self.base.0, self.base.1, self.base.2, TILE);
        }
        self.w = w;
        self.wrap.pivot(w / 2.0, cx.z.fr / 2.0);
        let (name, sub) = (self.name.text.clone(), self.sub.text.clone());
        self.words(cx, &name, &sub);
    }
    pub fn sub(&mut self, cx: &Cx, sub: &str) {
        let name = self.name.text.clone();
        self.words(cx, &name, sub);
    }
    pub fn cut(&self) -> bool {
        self.name.cut
    }
    pub fn name(&self) -> &str {
        &self.name.text
    }
    pub fn icon(&self) -> &Icon {
        &self.icon
    }
    pub fn hover(&mut self, cx: &Cx, on: bool) {
        let (x, y, s) = self.base;
        self.icon.place(x, y - if on { cx.z.p(1.0) } else { 0.0 }, s * if on { 1.07 } else { 1.0 }, POP);
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        self.wrap.go(&cx.k, P::S, if on { 0.955 } else { 1.0 }, if on { PRESS } else { LETGO });
    }
    /// The file is not there any more: the row shakes and says so.
    pub fn missing(&mut self, cx: &Cx, words: &str) {
        self.err = true;
        self.sub(cx, words);
        self.tint(cx, 150.0);
        shake(cx, &mut self.wrap);
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        self.name.pic.color(&cx.k, cx.t.tx, ms);
        let c = if self.err { cx.t.danger } else if self.fresh { cx.t.acc } else { cx.t.tx2 };
        self.sub.pic.color(&cx.k, c, ms);
    }
}

/// CSS: 20% -5px, 50% 4px, 80% -2px in 340 ms.
pub fn shake(cx: &Cx, n: &mut Node) {
    if !cx.k.motion.get() {
        return;
    }
    let s = cx.z.s;
    let go = || -> Result<()> {
        let a = cx.k.comp.CreateScalarKeyFrameAnimation()?;
        for (t, x) in [(0.0, 0.0), (0.2, -5.0), (0.5, 4.0), (0.8, -2.0), (1.0, 0.0)] {
            a.InsertKeyFrame(t, x * s)?;
        }
        a.SetDuration(span(0.34))?;
        n.v.cast::<windows::UI::Composition::CompositionObject>()?.StartAnimation(windows::core::h!("Offset.X"), &a)
    };
    let _ = go();
}

pub fn file_color(name: &str, folder: bool) -> u32 {
    sheet_color(sheet_of(name, folder))
}

// ---------------------------------------------------------------------------------------------------------------
// an app in a list

pub struct AppRow {
    pub id: String,
    pub root: Node,
    icon: Icon,
    pub name: Label,
    full: String,
    star: Option<Icon>,
    kids: VisualCollection,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    choose: bool,
    pub fav: bool,
}

impl AppRow {
    pub fn new(cx: &Cx, id: &str, name: &str, w: f32, into: &VisualCollection) -> Result<AppRow> {
        let (k, z) = (&cx.k, &cx.z);
        let (root, c) = Node::group(k)?;
        into.InsertAtTop(&root.v)?;
        let icon = app_icon(k, &cx.ic, id, false)?;
        c.InsertAtTop(&icon.visual())?;
        let mut r = AppRow { id: id.to_string(), root, icon, name: Label::new(k, cx.t.tx)?, full: name.to_string(), star: None, kids: c, x: 0.0, y: 0.0, w, choose: false, fav: false };
        r.root.pivot(w / 2.0, z.ar / 2.0);
        r.icon.place(z.p(11.0) + z.ai / 2.0, z.ar / 2.0, z.ai, How::Now);
        r.kids.InsertAtTop(&r.name.pic.sprite)?;
        r.words(cx);
        Ok(r)
    }
    fn words(&mut self, cx: &Cx) {
        let z = &cx.z;
        let x = z.p(11.0) + z.ai + z.p(11.0);
        let room = self.w - x - z.p(11.0) - if self.choose { z.p(29.0) } else { 0.0 };
        // (the page's rows have the line height of the letters themselves)
        let lh = (1.33 * z.nfs).round();
        let full = self.full.clone();
        self.name.set(&cx.k, &full, &Sty::new(z.nfs, 400, lh), room);
        self.name.place(&cx.k, x, ((z.ar - lh) / 2.0).round(), How::Now);
    }
    /// Another icon size: it glides to its new place and size.
    pub fn resize(&mut self, cx: &Cx, x: f32, y: f32, w: f32) {
        let z = &cx.z;
        (self.x, self.y, self.w) = (x, y, w);
        self.root.to_xy(&cx.k, x, y, TILE);
        self.root.pivot(w / 2.0, z.ar / 2.0);
        self.icon.place(z.p(11.0) + z.ai / 2.0, z.ar / 2.0, z.ai, TILE);
        if let Some(s) = &self.star {
            let at = w - z.p(11.0) - z.p(18.0) / 2.0;
            s.place(at + if self.choose { 0.0 } else { z.p(9.0) }, z.ar / 2.0, z.p(18.0), How::Now);
        }
        self.words(cx);
    }
    pub fn at(&mut self, cx: &Cx, x: f32, y: f32) {
        (self.x, self.y) = (x, y);
        self.root.at(&cx.k, x, y);
    }
    pub fn full(&self) -> &str {
        &self.full
    }
    pub fn icon(&self) -> &Icon {
        &self.icon
    }
    /// The page where favourites are chosen: a star at the end of each row.
    pub fn choose(&mut self, cx: &Cx, on: bool, fav: bool) {
        let first = self.star.is_none();
        if first && !on || self.choose == on && self.fav == fav && !first {
            self.fav = fav;
            return;
        }
        (self.choose, self.fav) = (on, fav);
        let z = &cx.z;
        if first {
            let Ok(i) = Icon::new(&cx.k, &cx.ic, Pict::SignW("star", 15), false, Some(cx.t.tx2)) else { return };
            i.fade(0.0, How::Now);
            let _ = self.kids.InsertAtTop(&i.visual());
            self.star = Some(i);
        }
        if let Some(s) = &self.star {
            s.change(if fav { Pict::Sign("starf") } else { Pict::SignW("star", 15) });
            s.ink(if fav { cx.t.acc } else { cx.t.tx2 }, 150.0);
            let x = self.w - z.p(11.0) - z.p(18.0) / 2.0;
            s.place(x + if on { 0.0 } else { z.p(9.0) }, z.ar / 2.0, z.p(18.0), if first { How::Now } else { ease(220.0) });
            s.fade(on as u8 as f32, ease(160.0));
        }
        self.words(cx);
    }
    /// The star was just set: it jumps.
    pub fn hit(&self, cx: &Cx) {
        let Some(s) = self.star.clone() else { return };
        let (x, y, n) = s.target();
        s.place(x, y, n * 1.35, bez(180.0, 0.3, 1.9, 0.5, 1.0));
        cx.k.later(0.18, move || s.place(x, y, n, bez(300.0, 0.3, 1.9, 0.5, 1.0)));
    }
    pub fn hover(&mut self, cx: &Cx, on: bool) {
        let z = &cx.z;
        self.icon.place(z.p(11.0) + z.ai / 2.0, z.ar / 2.0, z.ai * if on { 1.12 } else { 1.0 }, bez(240.0, 0.3, 1.5, 0.5, 1.0));
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        self.root.go(&cx.k, P::S, if on { 0.955 } else { 1.0 }, if on { PRESS } else { LETGO });
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        self.name.pic.color(&cx.k, cx.t.tx, ms);
        if let Some(s) = &self.star {
            s.ink(if self.fav { cx.t.acc } else { cx.t.tx2 }, ms);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// a word with a sign that can be pressed (All apps, Undo, Done, back, Show all)

pub struct Btn {
    pub root: Node,
    pub back: Option<Shape>,
    sign: Option<Icon>,
    pub label: Option<Label>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    ink: fn(&Ton) -> (C, C),
}

pub struct BtnLook {
    pub h: f32,
    pub pad: (f32, f32),
    pub gap: f32,
    pub sign: f32,
    pub weight: u32,
    pub rad: f32,
    /// colours: sign, words
    pub ink: fn(&Ton) -> (C, C),
}

impl Btn {
    pub fn new(cx: &Cx, sign: Option<&'static str>, words: Option<&str>, l: &BtnLook, fill: Option<C>, into: &VisualCollection) -> Result<Btn> {
        let (k, z) = (&cx.k, &cx.z);
        let (root, c) = Node::group(k)?;
        into.InsertAtTop(&root.v)?;
        let (ci, cw) = (l.ink)(&cx.t);
        let h = z.p(l.h);
        let back = match fill {
            Some(f) => {
                let s = Shape::new(k, z.p(l.rad), f, None)?;
                c.InsertAtTop(&s.n.v)?;
                Some(s)
            }
            None => None,
        };
        let mut x = z.p(l.pad.0);
        let sign = match sign {
            Some(n) => {
                let i = sign_icon(k, &cx.ic, n, ci)?;
                let s = z.p(l.sign);
                i.place(x + s / 2.0, ((h - s) / 2.0).round() + s / 2.0, s, How::Now);
                c.InsertAtTop(&i.visual())?;
                x += s + if words.is_some() { z.p(l.gap) } else { 0.0 };
                Some(i)
            }
            None => None,
        };
        let label = match words {
            Some(_) => {
                let i = Label::new(k, cw)?;
                c.InsertAtTop(&i.pic.sprite)?;
                Some(i)
            }
            None => None,
        };
        let mut b = Btn { root, back, sign, label, x: 0.0, y: 0.0, w: 0.0, h, ink: l.ink };
        b.words(cx, words.unwrap_or(""), l, x);
        Ok(b)
    }
    fn words(&mut self, cx: &Cx, s: &str, l: &BtnLook, x: f32) {
        let z = &cx.z;
        let mut w = x;
        if let Some(b) = &mut self.label {
            let lh = (1.33 * z.fs).round();
            b.set(&cx.k, s, &Sty::new(z.fs, l.weight, lh), 1e4);
            b.place(&cx.k, x, ((self.h - lh) / 2.0).round(), How::Now);
            w += b.w;
        }
        self.w = (w + z.p(l.pad.1)).ceil();
        let (w, h) = (self.w, self.h);
        self.root.pivot(w / 2.0, h / 2.0);
        if let Some(b) = &mut self.back {
            b.n.to_wh(&cx.k, w, h, How::Now);
        }
    }
    /// Other words.
    pub fn say(&mut self, cx: &Cx, s: &str, l: &BtnLook) {
        if self.label.as_ref().is_some_and(|b| b.text == s) {
            return;
        }
        let x = cx.z.p(l.pad.0) + if self.sign.is_some() { cx.z.p(l.sign) + cx.z.p(l.gap) } else { 0.0 };
        self.words(cx, s, l, x);
        if let Some(b) = &mut self.label {
            b.pic.n.start(&cx.k, P::O, Some(0.0), 1.0, ease(160.0));
        }
    }
    pub fn at(&mut self, cx: &Cx, x: f32, y: f32) {
        (self.x, self.y) = (x, y);
        self.root.at(&cx.k, x, y);
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        self.root.go(&cx.k, P::S, if on { 0.955 } else { 1.0 }, if on { PRESS } else { LETGO });
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        let (a, b) = (self.ink)(&cx.t);
        if let Some(s) = &self.sign {
            s.ink(a, ms);
        }
        if let Some(l) = &mut self.label {
            l.pic.color(&cx.k, b, ms);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what changes a setting in its place

pub enum Knob {
    Switch { root: Node, plate: Shape, dot: Shape, on: bool, down: bool },
    Slider { root: Node, all: Shape, part: Shape, dot: Shape, halo: Shape, num: Label, v: f32, hot: u8 },
    Page(Icon, f32, f32),
}

impl Knob {
    /// Ends at `right`, in the middle of a row `h` high.
    pub fn new(cx: &Cx, c: Ctl, right: f32, h: f32, into: &VisualCollection) -> Result<Option<Knob>> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        Ok(Some(match c {
            Ctl::Switch(on) => {
                let (root, c) = Node::group(k)?;
                let (w, hh) = (z.p(40.0), z.p(22.0));
                let mut plate = Shape::new(k, hh / 2.0, t.fill2, Some((1.4 * z.s, t.tx2)))?;
                plate.n.to_wh(k, w, hh, How::Now);
                let mut dot = Shape::new(k, z.p(12.0) / 2.0, t.tx2, None)?;
                dot.n.to_wh(k, z.p(12.0), z.p(12.0), How::Now);
                dot.n.at(k, z.p(5.0), z.p(5.0));
                c.InsertAtTop(&plate.n.v)?;
                c.InsertAtTop(&dot.n.v)?;
                into.InsertAtTop(&root.v)?;
                let mut s = Knob::Switch { root, plate, dot, on, down: false };
                if let Knob::Switch { root, .. } = &mut s {
                    root.at(k, right - w, ((h - hh) / 2.0).round());
                }
                s.show(cx, 0.0);
                s
            }
            Ctl::Slider(v) => {
                let (root, c) = Node::group(k)?;
                into.InsertAtTop(&root.v)?;
                let w = z.p(150.0);
                let mut all = Shape::new(k, z.p(2.0), t.fill2, Some((z.hair(), t.line)))?;
                all.n.at(k, 0.0, z.p(14.0));
                all.n.to_wh(k, w, z.p(4.0), How::Now);
                let mut part = Shape::new(k, z.p(2.0), t.acc, None)?;
                part.n.at(k, 0.0, z.p(14.0));
                part.n.to_wh(k, 1.0, z.p(4.0), How::Now);
                // the ring around the dot has the colour of a menu, as on the page
                let d = z.p(18.0);
                let mut halo = Shape::new(k, d / 2.0 + z.p(4.0), t.pop, None)?;
                halo.n.to_wh(k, d + z.p(8.0), d + z.p(8.0), How::Now);
                halo.n.pivot(d / 2.0 + z.p(4.0), d / 2.0 + z.p(4.0));
                let mut dot = Shape::new(k, d / 2.0, t.acc, None)?;
                dot.n.to_wh(k, d, d, How::Now);
                dot.n.pivot(d / 2.0, d / 2.0);
                for s in [&all, &part, &halo, &dot] {
                    c.InsertAtTop(&s.n.v)?;
                }
                let num = Label::new(k, t.tx2)?;
                c.InsertAtTop(&num.pic.sprite)?;
                let mut root = root;
                root.at(k, right - w, ((h - z.p(32.0)) / 2.0).round());
                let mut s = Knob::Slider { root, all, part, dot, halo, num, v, hot: 0 };
                s.show(cx, 0.0);
                s
            }
            Ctl::Page => {
                let i = sign_icon(k, &cx.ic, "go", t.tx2)?;
                let s = z.p(15.0);
                let (x, y) = (right - s / 2.0, ((h - s) / 2.0).round() + s / 2.0);
                i.place(x, y, s, How::Now);
                into.InsertAtTop(&i.visual())?;
                Knob::Page(i, x, y)
            }
            Ctl::Power => return Ok(None),
        }))
    }
    /// How much room it takes from the right end of its row.
    pub fn width(&self, cx: &Cx) -> f32 {
        let z = &cx.z;
        match self {
            Knob::Switch { .. } => z.p(40.0),
            Knob::Slider { .. } => z.p(150.0) + z.p(13.0) + (2.6 * z.fs).round(),
            Knob::Page(..) => z.p(15.0),
        }
    }
    pub fn set(&mut self, cx: &Cx, c: Ctl, ms: f32) {
        match (&mut *self, c) {
            (Knob::Switch { on, .. }, Ctl::Switch(v)) if *on != v => *on = v,
            (Knob::Slider { v, .. }, Ctl::Slider(n)) if *v != n => *v = n,
            _ => return,
        }
        self.show(cx, ms);
    }
    fn show(&mut self, cx: &Cx, ms: f32) {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let still = ms <= 0.0;
        match self {
            Knob::Switch { plate, dot, on, down, .. } => {
                let h = |x: How| if still { How::Now } else { x };
                let ms = if still { 0.0 } else { 200.0 };
                plate.fill.go(k, if *on { t.acc } else { t.fill2 }, ms);
                plate.line(k, if *on { t.acc } else { t.tx2 }, ms);
                dot.fill.go(k, if *on { t.acc_ink } else { t.tx2 }, ms);
                let x = 5.0 + match (*on, *down) {
                    (true, false) => 18.0,
                    (true, true) => 14.0,
                    _ => 0.0,
                };
                let w = z.p(if *down { 16.0 } else { 12.0 });
                if k.liquid.get() && !*down && !still {
                    dot.n.flow(k, z.p(x), w, POP);
                } else {
                    dot.n.go(k, P::X, z.p(x), h(POP));
                    dot.n.go(k, P::W, w, h(ease(120.0)));
                }
            }
            Knob::Slider { part, dot, halo, num, v, hot, .. } => {
                let (w, d) = (z.p(150.0), z.p(18.0));
                // under the hand it follows at once
                let how = if still || *hot == 2 { How::Now } else { ease(100.0) };
                let x = ((w - d) * *v).round();
                part.n.go(k, P::W, d / 2.0 + x, how);
                dot.n.go(k, P::X, x, how);
                dot.n.go(k, P::Y, z.p(7.0), How::Now);
                halo.n.go(k, P::X, x - z.p(4.0), how);
                halo.n.go(k, P::Y, z.p(7.0) - z.p(4.0), How::Now);
                let s = [0.8, 0.95, 1.08][*hot as usize];
                let how = if still { How::Now } else { bez(200.0, 0.3, 1.6, 0.5, 1.0) };
                dot.n.go(k, P::S, s, how);
                halo.n.go(k, P::S, s, how);
                let nw = (2.6 * z.fs).round();
                let lh = (1.33 * z.fs).round();
                let mut st = Sty::new(z.fs, 400, lh).right();
                st.tab = true;
                num.set(k, &format!("{}", (*v * 100.0).round() as i32), &st, nw);
                num.place(k, -z.p(13.0) - nw, ((z.p(32.0) - lh) / 2.0).round(), How::Now);
            }
            Knob::Page(..) => {}
        }
    }
    /// The slider: 0 at rest, 1 under the mouse, 2 held.
    pub fn hot(&mut self, cx: &Cx, h: u8) {
        if let Knob::Slider { hot, .. } = self
            && *hot != h
        {
            *hot = h;
            self.show(cx, 100.0);
        }
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        if let Knob::Switch { down, .. } = self
            && *down != on
        {
            *down = on;
            self.show(cx, 120.0);
        }
    }
    pub fn hover(&mut self, cx: &Cx, on: bool) {
        if let Knob::Page(i, x, y) = self {
            i.place(*x + if on { cx.z.p(3.0) } else { 0.0 }, *y, cx.z.p(15.0), LETGO);
        }
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        match self {
            Knob::Switch { .. } => self.show(cx, ms.max(1.0)),
            Knob::Slider { all, part, dot, halo, num, .. } => {
                all.fill.go(k, t.fill2, ms);
                all.line(k, t.line, ms);
                part.fill.go(k, t.acc, ms);
                dot.fill.go(k, t.acc, ms);
                halo.fill.go(k, t.pop, ms);
                num.pic.color(k, t.tx2, ms);
            }
            Knob::Page(i, ..) => i.ink(t.tx2, ms),
        }
    }
    pub fn off(&self) {
        match self {
            Knob::Switch { root, .. } | Knob::Slider { root, .. } => root.off(),
            Knob::Page(i, ..) => {
                if let Ok(p) = i.visual().Parent() {
                    let _ = p.Children().and_then(|c| c.Remove(&i.visual()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_the_maker_where_room_is_small() {
        assert_eq!(short("Microsoft Clipchamp"), "Clipchamp");
        assert_eq!(short("PotPlayer 64 bit"), "PotPlayer");
        assert_eq!(short("Voicemeeter Banana x64"), "Voicemeeter Banana");
        assert_eq!(short("Python 3.13 (64-bit)"), "Python 3.13");
        assert_eq!(short("Google"), "Google");
        assert_eq!(short("Word"), "Word");
    }

    #[test]
    fn a_plate_never_has_more_than_one_free_place() {
        let ids: Vec<String> = (0..10).map(|i| i.to_string()).collect();
        let n = |s: &str| s.to_string();
        assert_eq!(shows(&ids, 4, false, true, &n).last(), Some(&What::More(7, ids[3..7].to_vec())));
        assert_eq!(shows(&ids[..3], 4, false, true, &n).last(), Some(&What::Add));
        assert_eq!(shows(&ids[..4], 4, false, true, &n).len(), 4);
        assert_eq!(shows(&ids, 1, true, true, &n).len(), 4);
        assert_eq!(shows(&ids[..3], 4, false, false, &n).len(), 3);
    }
}
