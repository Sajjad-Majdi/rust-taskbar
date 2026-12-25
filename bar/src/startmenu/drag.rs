//! What is carried by the mouse: a tile or an app out of a group (to order, to put together, to remove), an app into
//! another category, and the edge of a group that is pulled to another size.
use super::icons::{Icon, Pict};
use super::menu::*;
use super::parts::*;
use super::scene::*;
use rtbcore::startmenu::favs::{self as favs, Onto};
use crate::gfx::R;
use rtbcore::startmenu::{Cat, Fav};

#[derive(Clone, Debug, PartialEq)]
enum Want {
    At(usize),
    Onto(Onto, Option<usize>),
}

/// The picture that hangs on the pointer.
pub struct Ghost {
    root: Node,
    icon: Option<(Icon, f32)>,
    tile: Option<Tile>,
    /// from its corner to the pointer
    ox: f32,
    oy: f32,
    over: bool,
}

pub struct Carry {
    /// on the page of a group
    inside: bool,
    item: Fav,
    key: String,
    /// an app out of the plate of a big group
    sub: Option<(u32, String)>,
    arr: Vec<Fav>,
    idx: Option<usize>,
    near: usize,
    want: Option<Want>,
    no: u64,
    hot: bool,
    lit: Option<String>,
    ghost: Ghost,
    /// where in its tile a group was taken
    gx: f32,
    gy: f32,
    before: Vec<Fav>,
}

pub struct CarryApp {
    id: String,
    from: Cat,
    to: Option<Cat>,
    source: Key,
    ghost: Ghost,
}

impl Menu {
    #[allow(clippy::too_many_arguments)]
    fn ghost(&mut self, id: Option<&str>, group: Option<&Fav>, x: f32, y: f32, ox: f32, oy: f32) -> windows::core::Result<Ghost> {
        let cx = self.cx.clone();
        let (k, z) = (&cx.k, &cx.z);
        let (mut root, c) = Node::group(k)?;
        self.s.over.InsertAtTop(&root.v)?;
        root.at(k, x - ox, y - oy);
        let mut g = Ghost { root, icon: None, tile: None, ox, oy, over: false };
        if let Some(id) = id {
            let i = Icon::new(k, &cx.ic, Pict::App(id.to_string()), true, None)?;
            i.place(z.ic / 2.0, z.ic / 2.0, z.ic, How::Now);
            c.InsertAtTop(&i.visual())?;
            i.place(z.ic / 2.0, z.ic / 2.0, z.ic * 1.16, bez(240.0, 0.3, 1.5, 0.5, 1.0));
            g.icon = Some((i, z.ic));
        }
        if let Some(Fav::Group(f)) = group {
            let (cw, ch) = favs::span(f.size);
            let (w, h) = (cw as f32 * z.cw, ch as f32 * z.ch);
            let (dc, dr) = favs::dense(f.size);
            let mut t = Tile::new(&cx, "ghost", &c)?;
            let d = self.data.clone();
            let name = |id: &str| super::pages::name_of(&d, id);
            t.set(&cx, Face::Group { name: "", grid: Grid { small: f.size == 1, cols: dc, rows: dr, card: false }, list: shows(&f.ids, dc * dr, f.size == 1, true, &name) }, w, h, How::Now)?;
            if let Some(p) = &mut t.plate {
                p.shape.fill.go(k, cx.t.pop, 0.0);
            }
            t.root.pivot(ox, oy);
            t.root.go(k, P::S, 1.02, ease(200.0));
            t.root.go(k, P::O, 0.95, ease(150.0));
            g.tile = Some(t);
        }
        Ok(g)
    }
    fn ghost_at(&self, g: &mut Ghost, x: f32, y: f32) {
        g.root.at(&self.cx.k, x - g.ox, y - g.oy);
    }
    /// Over the remove area it gets small.
    fn ghost_over(&self, g: &mut Ghost, over: bool) {
        if g.over == over {
            return;
        }
        g.over = over;
        let how = bez(240.0, 0.3, 1.5, 0.5, 1.0);
        if let Some((i, n)) = &g.icon {
            i.place(n / 2.0, n / 2.0, n * if over { 0.8 } else { 1.16 }, how);
        }
        if let Some(t) = &mut g.tile {
            t.root.go(&self.cx.k, P::S, if over { 0.8 } else { 1.02 }, ease(200.0));
        }
    }
    /// `out`: it goes away there; else the thing itself takes over.
    fn ghost_end(&mut self, mut g: Ghost, out: bool) {
        if !out {
            return g.root.off();
        }
        let k = self.cx.k.clone();
        let how = bez(240.0, 0.3, 1.5, 0.5, 1.0);
        if let Some((i, n)) = &g.icon {
            i.place(n / 2.0, n / 2.0, n * 0.2, how);
            i.fade(0.0, ease(150.0));
        }
        if let Some(t) = &mut g.tile {
            t.root.go(&k, P::S, 0.3, ease(200.0));
            t.root.go(&k, P::O, 0.0, ease(150.0));
        }
        self.later(0.22, move |_| g.root.off());
    }

    /// The hand moved far enough with something under it: it is carried. False: this cannot be carried.
    pub fn lift(&mut self, key: &Key, px: f32, py: f32) -> bool {
        let cx = self.cx.clone();
        let q = cx.z.ic / 2.0;
        match key {
            Key::Tile(t) if t != "+" => {
                let Some(i) = self.favs.iter().position(|f| super::pages::tile_key(f) == *t) else { return false };
                let item = self.favs[i].clone();
                let w = self.window(List::Fav);
                let sc = self.s.home.fav.y.to;
                let Some((tx, ty)) = self.s.home.tiles.iter().find(|x| x.key == *t).map(|t| (w.x + t.x, w.y + t.y - sc)) else { return false };
                let (gx, gy) = (px - tx, py - ty);
                let ghost = match &item {
                    Fav::App(id) => self.ghost(Some(id), None, px, py, q, q),
                    g => self.ghost(None, Some(g), px, py, gx, gy),
                };
                let Ok(ghost) = ghost else { return false };
                let mut arr = self.favs.clone();
                arr.remove(i);
                let c = Carry { inside: false, item, key: t.clone(), sub: None, arr, idx: Some(i), near: i, want: None, no: 0, hot: false, lit: None, ghost, gx, gy, before: self.favs.clone() };
                self.start_carry(c);
            }
            // the plate itself carries its group
            Key::Place(g, p) if p == MORE || p == ADD => return self.lift(&Key::Name(*g), px, py),
            Key::Name(g) => return self.lift(&Key::Tile(format!("g:{g}")), px, py),
            Key::Place(g, id) => {
                let Some(near) = favs::index_of_group(&self.favs, *g) else { return false };
                let Ok(ghost) = self.ghost(Some(id), None, px, py, q, q) else { return false };
                let c = Carry { inside: false, item: Fav::App(id.clone()), key: format!("g:{g}"), sub: Some((*g, id.clone())), arr: self.favs.clone(), idx: None, near, want: None, no: 0, hot: false, lit: None, ghost, gx: 0.0, gy: 0.0, before: self.favs.clone() };
                self.start_carry(c);
            }
            Key::Inside(id) => {
                let mut arr = self.inside_list();
                let Some(i) = arr.iter().position(|f| matches!(f, Fav::App(x) if x == id)) else { return false };
                let Ok(ghost) = self.ghost(Some(id), None, px, py, q, q) else { return false };
                let item = arr.remove(i);
                let c = Carry { inside: true, item, key: format!("a:{id}"), sub: None, arr, idx: Some(i), near: i, want: None, no: 0, hot: false, lit: None, ghost, gx: 0.0, gy: 0.0, before: self.favs.clone() };
                self.start_carry(c);
            }
            Key::CPlace(_, id) | Key::Det(id) if id != MORE && !self.choose => {
                let Some(from) = self.data.apps.iter().find(|a| a.app.id == *id).map(|a| a.cat) else { return false };
                let Ok(ghost) = self.ghost(Some(id), None, px, py, q, q) else { return false };
                self.set_cur(None, By::None);
                if self.cat.is_some() {
                    let keep = std::mem::replace(&mut self.last_key, false);
                    self.close_cat();
                    self.last_key = keep;
                } else if let Some(p) = self.card(from).and_then(|c| c.plate.place(id)) {
                    p.lift(&cx, true);
                }
                self.hold = Some(Hold::App(CarryApp { id: id.clone(), from, to: None, source: key.clone(), ghost }));
            }
            _ => return false,
        }
        self.hide_tip();
        true
    }
    fn card(&mut self, c: Cat) -> Option<&mut super::pages::Card> {
        self.s.all.cards.iter_mut().find(|x| x.cat == c)
    }
    fn carried_tile(&mut self, c: &Carry) -> Option<&mut Tile> {
        let v = if c.inside { &mut self.s.home.inside } else { &mut self.s.home.tiles };
        v.iter_mut().find(|t| t.key == c.key)
    }
    fn start_carry(&mut self, c: Carry) {
        let cx = self.cx.clone();
        self.set_cur(None, By::None);
        self.edge_look(None);
        let sub = c.sub.clone();
        if let Some(t) = self.carried_tile(&c) {
            match &sub {
                Some((_, id)) => {
                    if let Some(p) = t.plate.as_mut().and_then(|p| p.place(id)) {
                        p.lift(&cx, true);
                    }
                }
                None => t.wrap.go(&cx.k, P::O, 0.0, How::Now),
            }
        }
        self.s.foot.carry(&cx, Some(if c.inside { "Take out of the group" } else { "Remove from favourites" }));
        self.hold = Some(Hold::Tile(c));
    }

    pub fn carry_to(&mut self, x: f32, y: f32) {
        match self.hold.take() {
            Some(Hold::Tile(mut c)) => {
                self.carry_tile(&mut c, x, y);
                self.hold = Some(Hold::Tile(c));
            }
            Some(Hold::App(mut c)) => {
                self.ghost_at(&mut c.ghost, x, y);
                let cx = self.cx.clone();
                let (ox, oy, h) = (cx.z.bx, cx.z.by + cx.z.hd, super::pages::All::card_h(&cx));
                let at = self.s.all.cards.iter().find(|k| R::new(ox + k.x, oy + k.y, k.plate.w, h).has(x, y)).map(|k| k.cat).filter(|k| *k != c.from);
                if at != c.to {
                    c.to = at;
                    for k in &mut self.s.all.cards {
                        k.plate.light(&cx, Some(k.cat) == at);
                    }
                }
                self.hold = Some(Hold::App(c));
            }
            h => self.hold = h,
        }
    }

    fn carry_tile(&mut self, c: &mut Carry, px: f32, py: f32) {
        let cx = self.cx.clone();
        let z = cx.z;
        self.ghost_at(&mut c.ghost, px, py);
        let l = if c.inside { List::Grp } else { List::Fav };
        let w = self.window(l);
        let (x, y0) = (px - w.x, py - w.y);
        // near an end the list goes on under the hand
        let d = if y0 < z.p(26.0) && y0 > -z.p(20.0) { -z.p(14.0) } else if y0 > w.h - z.p(26.0) && y0 < w.h + z.p(6.0) { z.p(14.0) } else { 0.0 };
        if d != 0.0 {
            let (to, max) = (self.scroll_mut(l).y.to + d, self.scroll_mut(l).max);
            if to > -z.p(14.0) && to < max + z.p(14.0) && max > 0.0 {
                self.scroll_mut(l).to(&cx.k, to, How::Spring(40.0, 1.0));
                self.later(0.05, move |m| {
                    if matches!(m.hold, Some(Hold::Tile(_))) && m.mouse == (px, py) {
                        m.carry_to(px, py);
                    }
                });
            }
        }
        let y = y0 + self.scroll_mut(l).y.now();
        // the tile itself goes along unseen: let go of, it glides from the hand to its place
        let app = matches!(c.item, Fav::App(_));
        if c.sub.is_none() {
            let (tx, ty) = if app { (x - z.cw / 2.0, y - z.ch * 0.4) } else { (x - c.gx, y - c.gy) };
            if let Some(t) = self.carried_tile(c) {
                t.root.at(&cx.k, tx.round(), ty.round());
            }
        }
        let hot = py >= z.h - z.ft && py < z.h && px >= 0.0 && px < z.w;
        if hot != c.hot {
            c.hot = hot;
            self.s.foot.heat(&cx, hot);
            self.ghost_over(&mut c.ghost, hot);
        }
        let mut want = None;
        if !hot && x > -z.p(40.0) && x < w.w + z.p(30.0) && y0 > -z.p(50.0) {
            let mut view = c.arr.clone();
            if let Some(i) = c.idx {
                view.insert(i.min(view.len()), c.item.clone());
            }
            let cells = favs::pack(&view, z.cols).0;
            if app && !c.inside {
                for (f, cell) in view.iter().zip(&cells) {
                    if *f == c.item {
                        continue;
                    }
                    let (tw, th) = (cell.w as f32 * z.cw, cell.h as f32 * z.ch);
                    let (lx, ly) = (x - cell.col as f32 * z.cw, y - cell.row as f32 * z.ch);
                    if lx < 0.0 || ly < 0.0 || lx > tw || ly > th {
                        continue;
                    }
                    let onto = match f {
                        Fav::App(id) => Onto::App(id.clone()),
                        Fav::Group(g) => Onto::Group(g.key),
                    };
                    if cell.w > 1 {
                        if lx > z.p(16.0) && lx < tw - z.p(16.0) && ly > z.p(10.0) && ly < th - z.p(14.0) {
                            let (dc, dr) = if let Fav::Group(g) = f { favs::dense(g.size) } else { (1, 1) };
                            let (px, py, pw, ph) = Tile::plate_at(&cx, false, tw, th);
                            let part = |v: f32, all: f32, n: usize| ((v / all * n as f32).max(0.0) as usize).min(n - 1);
                            let at = part(lx - px, pw, dc) + dc * part(ly - py, ph, dr);
                            want = Some(Want::Onto(onto, Some(at)));
                        }
                    } else if (lx - z.cw / 2.0).abs() < z.cw * 0.25 && (ly - z.ch * 0.38).abs() < z.ch * 0.3 {
                        want = Some(Want::Onto(onto, None));
                    }
                }
            }
            // over its own plate, but between the places: it stays in the group
            let own = c.sub.is_some() && self.s.home.tiles.iter().find(|t| t.key == c.key).is_some_and(|t| R::new(t.x, t.y, t.w, t.h).has(x, y));
            if want.is_none() && !own {
                let (sw, _) = favs::span_of(&c.item);
                let (col, row) = if app { ((x / z.cw).floor(), (y / z.ch).floor()) } else { (((x - c.gx) / z.cw).round(), ((y - c.gy) / z.ch).round()) };
                want = Some(Want::At(favs::best_index(&c.arr, &c.item, clamp(col, 0.0, (z.cols - sw) as f32), row.max(0.0), c.idx.unwrap_or(c.near) as f32, z.cols)));
            }
        }
        // where in a plate counts only for the app's own group: in another one it is all the same until it is let go
        let same = match (&want, &c.want) {
            (Some(Want::Onto(a, i)), Some(Want::Onto(b, j))) => a == b && (i == j || !matches!((a, &c.sub), (Onto::Group(g), Some((s, _))) if g == s)),
            (a, b) => a == b,
        };
        let wait = if matches!(want, Some(Want::Onto(..))) { 0.06 } else { 0.12 };
        c.want = want;
        if !same {
            c.no += 1;
            let no = c.no;
            self.later(wait, move |m| match m.hold.take() {
                Some(Hold::Tile(mut c)) => {
                    if c.no == no {
                        m.apply(&mut c);
                    }
                    m.hold = Some(Hold::Tile(c));
                }
                h => m.hold = h,
            });
        }
    }

    /// The others make room, or the place where it would land lights up.
    fn apply(&mut self, c: &mut Carry) {
        let cx = self.cx.clone();
        let mut lit = None;
        match c.want.clone() {
            None => {}
            Some(Want::Onto(Onto::Group(g), at)) if c.sub.as_ref().is_some_and(|s| s.0 == g) => {
                // inside its own plate the places change
                let id = c.sub.as_ref().map(|s| s.1.clone()).unwrap_or_default();
                let v = favs::move_inside(&self.favs, g, &id, at.unwrap_or(0));
                if v != self.favs {
                    self.favs = v;
                    c.arr = favs::move_inside(&c.arr, g, &id, at.unwrap_or(0));
                    self.draw_favs(None);
                }
                if let Some(p) = self.carried_tile(c).and_then(|t| t.plate.as_mut()).and_then(|p| p.place(&id))
                    && !p.is_lifted()
                {
                    p.lift(&cx, true);
                }
            }
            Some(Want::Onto(o, _)) => {
                lit = Some(match o {
                    Onto::App(id) => format!("a:{id}"),
                    Onto::Group(g) => format!("g:{g}"),
                });
            }
            Some(Want::At(i)) => {
                c.idx = Some(i);
                let mut v = c.arr.clone();
                v.insert(i.min(v.len()), c.item.clone());
                let held = if c.sub.is_some() { None } else { Some(c.key.clone()) };
                self.s.home.cells(&cx, c.inside, &v, held.as_deref());
            }
        }
        if lit != c.lit {
            for t in &mut self.s.home.tiles {
                let (now, was) = (lit.as_ref() == Some(&t.key), c.lit.as_ref() == Some(&t.key));
                if now || was {
                    t.join(&cx, now);
                }
            }
            c.lit = lit;
        }
    }

    pub fn drop_it(&mut self) {
        match self.hold.take() {
            Some(Hold::Tile(c)) => self.drop_tile(c),
            Some(Hold::App(c)) => {
                let cx = self.cx.clone();
                for k in &mut self.s.all.cards {
                    k.plate.light(&cx, false);
                }
                if let Key::CPlace(cat, id) = &c.source
                    && let Some(p) = self.card(*cat).and_then(|k| k.plate.place(id))
                {
                    p.lift(&cx, false);
                }
                self.ghost_end(c.ghost, c.to.is_none());
                if let Some(to) = c.to {
                    self.move_cat(&c.id, to);
                }
            }
            h => self.hold = h,
        }
    }

    /// What was carried is seen again in its own place.
    fn unlift(&mut self, c: &Carry) {
        let cx = self.cx.clone();
        for t in &mut self.s.home.tiles {
            t.join(&cx, false);
        }
        self.s.foot.carry(&cx, None);
        let sub = c.sub.clone();
        if let Some(t) = self.carried_tile(c) {
            t.wrap.go(&cx.k, P::O, 1.0, How::Now);
            if let Some((_, id)) = &sub
                && let Some(p) = t.plate.as_mut().and_then(|p| p.place(id))
            {
                p.lift(&cx, false);
            }
        }
    }

    fn drop_tile(&mut self, mut c: Carry) {
        let cx = self.cx.clone();
        if !c.hot && c.want.is_some() {
            self.apply(&mut c);
        }
        self.unlift(&c);
        let id = if let Fav::App(id) = &c.item { Some(id.clone()) } else { None };
        // the changes while it was carried were only shown; the whole way is one step for the service and for undo
        let now = std::mem::replace(&mut self.favs, c.before.clone());
        let hot = c.hot;
        let mut from = None;
        let v = if c.inside {
            let (Some(g), Some(id)) = (self.group, id) else { return self.ghost_end(c.ghost, true) };
            if hot {
                self.keep(0, None, None);
                favs::take_out(&self.favs, &id)
            } else {
                let mut ids: Vec<String> = c.arr.iter().filter_map(|f| if let Fav::App(x) = f { Some(x.clone()) } else { None }).collect();
                ids.insert(c.idx.unwrap_or(c.near).min(ids.len()), id);
                self.favs
                    .iter()
                    .map(|f| match f {
                        Fav::Group(x) if x.key == g => Fav::Group(rtbcore::startmenu::Group { ids: ids.clone(), ..x.clone() }),
                        f => f.clone(),
                    })
                    .collect()
            }
        } else if hot {
            self.keep(0, None, None);
            match (&id, &c.item) {
                (Some(id), _) => favs::remove_app(&self.favs, id),
                (None, Fav::Group(g)) => favs::remove_group(&self.favs, g.key),
                _ => now,
            }
        } else {
            match (&c.want, &id) {
                (Some(Want::Onto(Onto::Group(g), _)), Some(_)) if c.sub.as_ref().is_some_and(|s| s.0 == *g) => now,
                (Some(Want::Onto(o, at)), Some(id)) => favs::join(&now, id, o, *at),
                _ if c.sub.is_some() && c.idx.is_some() => {
                    let w = self.window(List::Fav);
                    let (x, y) = self.mouse;
                    from = Some((x - w.x - cx.z.cw / 2.0, y - w.y + self.s.home.fav.y.to - cx.z.ch * 0.4));
                    favs::place(&c.arr, &c.item, c.idx.unwrap_or(c.near))
                }
                _ if c.sub.is_none() => {
                    let mut v = c.arr.clone();
                    v.insert(c.idx.unwrap_or(c.near).min(v.len()), c.item.clone());
                    favs::tidy(v)
                }
                _ => now,
            }
        };
        self.ghost_end(c.ghost, hot);
        self.change_favs(v, from);
    }

    /// Let go of everything without doing it (the menu closes, the capture is lost).
    pub fn stop_hold(&mut self) {
        match self.hold.take() {
            Some(Hold::Tile(c)) => {
                self.unlift(&c);
                self.favs = c.before.clone();
                self.ghost_end(c.ghost, true);
                self.draw_favs(None);
            }
            Some(Hold::App(mut c)) => {
                c.to = None;
                self.hold = Some(Hold::App(c));
                self.drop_it();
            }
            Some(Hold::Edge { on: true, group, .. }) => self.end_edge(group),
            Some(Hold::Line { was, .. }) => {
                let cx = self.cx.clone();
                self.split_to(was * cx.z.s);
                self.s.home.hold_line(&cx, 0);
            }
            Some(Hold::Press { key, .. }) => self.press_look(&key, false),
            Some(Hold::Slider(k)) => self.slider_look(&k, 0),
            Some(Hold::Bar(l, ..)) => self.bar_look(l, false),
            Some(Hold::Text(_)) => self.field().f.end_drag(),
            _ => {}
        }
    }

    // ---- the edges of a group

    /// The group whose edge is under the pointer: (its key, the left one).
    pub fn edge_at(&self, x: f32, y: f32) -> Option<(u32, bool)> {
        if self.view != View::Home || self.group.is_some() {
            return None;
        }
        let w = self.window(List::Fav);
        if y < w.y || y >= w.b() {
            return None;
        }
        let (cx, z) = (&self.cx, &self.cx.z);
        let (x, y) = (x - w.x, y - w.y + self.s.home.fav.y.to);
        self.s.home.tiles.iter().find_map(|t| {
            let p = t.plate.as_ref()?;
            let top = t.y + z.p(4.0);
            if y < top || y >= top + z.gname_y(t.h) - z.p(6.0) {
                return None;
            }
            let g = t.key[2..].parse().ok()?;
            let on = |left: bool| {
                let ex = t.x + t.edge_x(cx, left, p.grid.small);
                x >= ex && x < ex + z.p(16.0)
            };
            [true, false].into_iter().find(|l| on(*l)).map(|left| (g, left))
        })
    }
    /// The group the pointer is over at all: both its bars are seen.
    pub fn over_group(&self, x: f32, y: f32) -> Option<u32> {
        if self.view != View::Home || self.group.is_some() {
            return None;
        }
        let w = self.window(List::Fav);
        if y < w.y || y >= w.b() {
            return None;
        }
        let (x, y) = (x - w.x, y - w.y + self.s.home.fav.y.to);
        self.s.home.tiles.iter().find(|t| t.plate.is_some() && x >= t.x && x < t.x + t.w && y >= t.y && y < t.y + t.h).and_then(|t| t.key[2..].parse().ok())
    }
    /// `now`: this group's bars are seen, and which of them is under the mouse.
    pub fn edge_look(&mut self, now: Option<(u32, Option<bool>)>) {
        if self.hover_edge == now {
            return;
        }
        let old = std::mem::replace(&mut self.hover_edge, now);
        let cx = self.cx.clone();
        for t in &mut self.s.home.tiles {
            let me = |g: &Option<(u32, Option<bool>)>| g.is_some_and(|g| t.key == format!("g:{}", g.0));
            let (was, is) = (me(&old), me(&now));
            if was || is {
                t.edges(&cx, is, now.filter(|_| is).and_then(|n| n.1), 0.0);
            }
        }
    }
    pub fn pull_edge(&mut self, x: f32) {
        let cx = self.cx.clone();
        let Some(Hold::Edge { group, left, x: x0, base, count, size, on }) = &mut self.hold else { return };
        let (g, left) = (*group, *left);
        // (half a tile for each size)
        let d = (x - *x0) * if left { -2.0 } else { 2.0 } / cx.z.cw;
        let last = favs::STEPS.len() as f32 - 1.0;
        let mut v = clamp((*base as f32 + d).round(), 0.0, last) as usize;
        while v > 0 && !favs::can_size(*count, favs::STEPS[v]) {
            v -= 1;
        }
        let pull = clamp((*base as f32 + d - v as f32) * cx.z.cw * 0.08, -cx.z.p(10.0), cx.z.p(10.0)) * if left { -1.0 } else { 1.0 };
        let first = !std::mem::replace(on, true);
        let new = favs::STEPS[v];
        let changed = *size != new;
        *size = new;
        let key = format!("g:{g}");
        if first {
            self.keep(0, None, None);
            self.set_cur(None, By::None);
            if let Some(t) = self.s.home.tiles.iter_mut().find(|t| t.key == key) {
                t.pulled(&cx, true);
            }
        }
        if changed {
            self.favs = favs::set_size(&self.favs, g, new, left, cx.z.cols);
            self.draw_favs(None);
        }
        let w = self.window(List::Fav);
        let sc = self.s.home.fav.y.to;
        let mut at = None;
        if let Some(t) = self.s.home.tiles.iter_mut().find(|t| t.key == key) {
            t.edges(&cx, true, Some(left), pull);
            let small = t.plate.as_ref().is_some_and(|p| p.grid.small);
            at = Some((w.x + t.x + t.edge_x(&cx, left, small) + cx.z.p(8.0), w.y + t.y - sc + cx.z.p(2.0)));
        }
        if let Some((x, y)) = at {
            let words = if new == 1 { "Small".to_string() } else { format!("{new} places") };
            let (lo, hi) = self.sides();
            self.tip.show(&cx, &words, x, y, lo, hi);
        }
    }
    pub fn end_edge(&mut self, g: u32) {
        let cx = self.cx.clone();
        self.hide_tip();
        let key = format!("g:{g}");
        let mut see = None;
        if let Some(t) = self.s.home.tiles.iter_mut().find(|t| t.key == key) {
            t.pulled(&cx, false);
            t.edges(&cx, false, None, 0.0);
            see = Some((t.y, t.y + t.h));
        }
        self.hover_edge = None;
        // the whole group is seen
        if let Some((a, b)) = see {
            let (y, h) = (self.s.home.fav.y.to, self.s.home.fav.h);
            let to = if b > y + h { b - h } else if a < y { a } else { y };
            self.s.home.fav.to(&cx.k, to, bez(280.0, 0.2, 0.9, 0.3, 1.0));
        }
        self.tell_favs();
    }

    // ---- scroll bars

    pub fn bar(&mut self, l: List) -> &mut super::pages::Bar {
        match l {
            List::Fav => &mut self.s.home.bars[0],
            List::Grp => &mut self.s.home.bars[1],
            List::All => &mut self.s.all.bars[0],
            List::Det => &mut self.s.all.bars[1],
            List::Rec => &mut self.s.rec.bar,
            List::Set => &mut self.s.set.bar,
            List::Res => &mut self.s.res.bar,
        }
    }
    pub fn bar_look(&mut self, l: List, on: bool) {
        let cx = self.cx.clone();
        self.bar(l).hot(&cx, on);
    }
    /// The list whose thumb the pointer is on.
    pub fn bar_at(&mut self, x: f32, y: f32) -> Option<List> {
        let l = self.list_now()?;
        let cx = self.cx.clone();
        let w = self.window(l);
        let s = self.scroll_mut(l);
        let part = s.y.now() / s.max.max(1.0);
        let b = self.bar(l);
        let r = b.thumb(&cx, part);
        (b.on && R::new(w.x + r.x, w.y - b.top + r.y, r.w, r.h).has(x, y)).then_some(l)
    }
}
