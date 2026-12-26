//! The mouse and the keyboard, as in the approved page.
use super::menu::*;
use super::parts::Grab;
use super::scene::*;
use rtbcore::startmenu::favs;
use crate::gfx::R;
use rtbcore::startmenu::Fav;

const VK_BACK: u16 = 0x08;
/// So long an app of a group is held until the whole group comes up.
const HELD: f32 = 0.35;
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_PRIOR: u16 = 0x21;
const VK_NEXT: u16 = 0x22;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_DELETE: u16 = 0x2E;

/// What the pointer looks like.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pointer {
    Arrow,
    Text,
    Wide,
    High,
    /// a corner (true: the left one)
    Both(bool),
}

impl Pointer {
    fn of(g: Grab) -> Pointer {
        match (g.x, g.low) {
            (0, _) => Pointer::High,
            (_, false) => Pointer::Wide,
            (x, true) => Pointer::Both(x < 0),
        }
    }
}

impl Menu {
    fn search_box(&self) -> R {
        self.s.search.r
    }
    /// The box a group's name is written in.
    fn name_box(&self) -> Option<R> {
        let n = &self.s.home.name;
        (self.view == View::Home && self.group.is_some()).then(|| R::new(self.cx.z.bx + self.cx.z.fx + n.x, self.cx.z.by + n.y, n.w, n.h))
    }
    /// The line between Recent and the favourites is easy to take: it is as wide as the room around it.
    fn on_line(&self, x: f32, y: f32) -> bool {
        let z = &self.cx.z;
        let mid = z.bx + z.rw + z.gap / 2.0;
        self.view == View::Home && (x - mid).abs() <= z.p(8.0) && y >= z.by + z.hd && y < z.by + z.bh
    }
    pub fn pointer(&self) -> Pointer {
        let (x, y) = self.mouse;
        match &self.hold {
            Some(Hold::Edge { grab, .. }) => return Pointer::of(*grab),
            Some(Hold::Line { .. }) => return Pointer::Wide,
            _ => {}
        }
        if matches!(self.hold, Some(Hold::Text(_))) {
            return Pointer::Text;
        }
        if self.hold.is_some() || self.pop.open && self.pop.r.has(x, y) {
            return Pointer::Arrow;
        }
        if let Some((_, g)) = self.edge_at(x, y) {
            return Pointer::of(g);
        }
        if self.on_line(x, y) {
            return Pointer::Wide;
        }
        let clear = &self.s.search.clear;
        let on_clear = !self.s.search.edit.text().is_empty() && R::new(clear.x, clear.y, clear.side, clear.side).has(x, y);
        if self.search_box().has(x, y) && !on_clear || self.name_box().is_some_and(|r| r.has(x, y)) { Pointer::Text } else { Pointer::Arrow }
    }

    // A drag between the row and either button must never trigger a different command.
    fn same_result_target(&self, key: &Key, hero: Option<super::respage::HeroAction>, x: f32, y: f32) -> bool {
        self.hit(x, y).is_some_and(|i| i.key == *key && self.hero_at(&i, x, y) == hero)
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) {
        if (x, y) == self.mouse {
            return;
        }
        let first = self.mouse.0.is_nan();
        self.mouse = (x, y);
        if !self.open || first && self.hold.is_none() {
            return;
        }
        let cx = self.cx.clone();
        self.s.panel.shine_at(&cx, Some((x, y)));
        match &self.hold {
            Some(Hold::Text(name)) => {
                let (name, dx) = (*name, if *name { cx.z.bx + cx.z.fx } else { 0.0 });
                let e = if name { &mut self.s.home.name } else { &mut self.s.search.edit };
                e.drag(&cx, x - dx);
                return;
            }
            Some(Hold::Press { key, x: sx, y: sy, hero, .. }) => {
                if matches!(key, Key::Res(_)) {
                    if !self.same_result_target(key, *hero, x, y) {
                        let key = key.clone();
                        self.hold = None;
                        self.press_look(&key, false);
                        self.hover(x, y);
                    }
                    return;
                }
                if (x - sx).hypot(y - sy) < 7.0 * cx.z.s {
                    return;
                }
                let (key, sx, sy) = (key.clone(), *sx, *sy);
                if self.lift(&key, sx, sy) {
                    self.press_look(&key, false);
                    return self.carry_to(x, y);
                }
                // not a thing to carry: off it, it is let go
                if !self.item(&key).is_some_and(|i| i.r.has(x, y)) {
                    self.hold = None;
                    self.press_look(&key, false);
                }
                return;
            }
            Some(Hold::Line { x: sx, rw, .. }) => {
                let to = (rw + x - sx).max(1.0);
                return self.split_to(to);
            }
            Some(Hold::Edge { x: sx, y: sy, on, .. }) => {
                if *on || (x - sx).hypot(y - sy) >= 7.0 * cx.z.s {
                    self.pull_edge(x, y);
                }
                return;
            }
            Some(Hold::Slider(k)) => {
                let k = k.clone();
                return self.slide_to(&k, x);
            }
            Some(Hold::Bar(l, y0, s0)) => {
                let (l, y0, s0) = (*l, *y0, *s0);
                let max = self.scroll_mut(l).max;
                let r = self.bar(l).ratio(max);
                self.scroll_mut(l).to(&cx.k, s0 + (y - y0) * r, How::Now);
                self.scroll_by(l, 0.0);
                return;
            }
            Some(Hold::Tile(_) | Hold::App(_)) => return self.carry_to(x, y),
            Some(Hold::Scrub(i)) => {
                let i = *i;
                if let Some(It { key: Key::Letter(j), .. }) = self.hit(x, y).filter(|h| h.key != Key::Letter(i)) {
                    self.hold = Some(Hold::Scrub(j));
                    self.act(&Key::Letter(j));
                    self.set_cur(Some(Key::Letter(j)), By::Mouse);
                }
                return;
            }
            None => {}
        }
        if self.pop.open {
            if let Some(i) = self.pop.hit(x, y) {
                self.pop.pick(&cx, i);
                self.pop.over(&cx, x, y);
            }
            return;
        }
        self.last_key = false;
        self.hover(x, y);
    }
    fn hover(&mut self, x: f32, y: f32) {
        let cx = self.cx.clone();
        let on = self.search_box().has(x, y);
        self.s.search.hover(&cx, on);
        if let Some(r) = self.name_box() {
            self.s.home.name_look(&cx, r.has(x, y));
        }
        let bar = self.bar_at(x, y);
        if let Some(l) = self.list_now() {
            self.bar_look(l, bar == Some(l));
        }
        let line = self.on_line(x, y);
        self.s.home.hold_line(&cx, line as u8);
        let edge = self.edge_at(x, y);
        let group = self.over_group(x, y).or(edge.map(|e| e.0));
        self.edge_look(group.map(|g| (g, edge.filter(|e| e.0 == g).map(|e| e.1))));
        let hit = self.hit(x, y);
        if self.view == View::Res {
            self.hero_hover(hit.as_ref().and_then(|i| self.hero_at(i, x, y)));
        }
        match hit {
            Some(i) => {
                let old = self.cur.clone();
                if let Some(o) = old.filter(|o| *o != i.key) {
                    self.slider_look(&o, 0);
                }
                let k = i.key.clone();
                self.set_cur(Some(i.key), By::Mouse);
                if let Some((_, r)) = self.slider_of(&k) {
                    self.slider_look(&k, r.has(x, y) as u8);
                }
            }
            None if self.view == View::Res => {
                if self.cur.as_ref().is_some_and(|c| !matches!(c, Key::Res(_))) {
                    let f = self.first_found();
                    self.set_cur(f, By::Auto);
                }
            }
            None if self.by == By::Mouse => self.set_cur(None, By::None),
            None => {}
        }
    }
    pub fn mouse_leave(&mut self) {
        if self.hold.is_none() && self.open && !self.pop.open {
            self.mouse = (-1e4, -1e4);
            self.hover(-1e4, -1e4);
        }
    }

    pub fn mouse_down(&mut self, x: f32, y: f32, clicks: u32, shift: bool) {
        self.mouse = (x, y);
        self.last_key = false;
        let cx = self.cx.clone();
        if self.pop.open {
            match self.pop.hit(x, y) {
                Some(i) => {
                    self.pop.pick(&cx, i);
                    self.pop.over(&cx, x, y);
                    self.pop.press(&cx, true);
                }
                // a click beside the small menu only closes it
                None if !self.pop.r.has(x, y) => {
                    self.hide_pop();
                    self.swallow();
                }
                None => {}
            }
            return;
        }
        if self.name_box().is_some_and(|r| r.has(x, y)) {
            if !self.s.home.name.focus {
                self.focus_name(true);
            }
            self.set_cur(None, By::None);
            self.s.home.name.down(&cx, x - cx.z.bx - cx.z.fx, shift, clicks);
            self.hold = Some(Hold::Text(true));
            return;
        }
        if self.s.home.name.focus {
            self.focus_name(false);
        }
        let hit = self.hit(x, y);
        // the second click of a double click that opened a page or a group: not for what now lies under it
        let double = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
        if clicks > 1 && !self.search_box().has(x, y) && self.turned.elapsed().as_millis() <= double as u128 {
            return self.swallow();
        }
        if self.search_box().has(x, y) && !matches!(&hit, Some(It { key: Key::Clear, .. })) {
            if self.view != View::Res {
                self.set_cur(None, By::None);
            }
            self.s.search.edit.down(&cx, x, shift, clicks);
            self.hold = Some(Hold::Text(false));
            self.sync();
            return;
        }
        if let Some(l) = self.bar_at(x, y) {
            let s = self.scroll_mut(l).y.now();
            self.hold = Some(Hold::Bar(l, y, s));
            return self.bar_look(l, true);
        }
        if self.on_line(x, y) {
            self.set_cur(None, By::None);
            if clicks == 2 {
                // back to how it is made
                self.split_to(0.0);
                self.out.push(Out::Act(rtbcore::startmenu::Act::Split(0.0)));
            } else {
                self.s.home.hold_line(&cx, 2);
                self.hold = Some(Hold::Line { x, rw: cx.z.rw, was: self.split });
            }
            return;
        }
        if let Some((g, grab)) = self.edge_at(x, y) {
            let Some(from) = self.span_of(g) else { return };
            self.hold = Some(Hold::Edge { group: g, grab, x, y, from, by: (0, 0), before: self.favs.clone(), on: false });
            return;
        }
        let Some(i) = hit else { return };
        self.set_cur(Some(i.key.clone()), By::Mouse);
        if let Some((_, r)) = self.slider_of(&i.key)
            && r.has(x, y)
        {
            self.slider_look(&i.key, 2);
            self.hold = Some(Hold::Slider(i.key.clone()));
            return self.slide_to(&i.key, x);
        }
        if let Key::Letter(n) = i.key {
            self.act(&i.key);
            self.set_cur(Some(Key::Letter(n)), By::Mouse);
            self.hold = Some(Hold::Scrub(n));
            return;
        }
        let hero = self.hero_at(&i, x, y);
        self.hero_hover(hero);
        self.hold = Some(Hold::Press { key: i.key.clone(), x, y, hero, at: std::time::Instant::now() });
        self.press_look(&i.key, true);
        // an app of a big group: moved at once it is the app that is carried, held for a moment first it is the whole
        // group (Sajjad 2026-12-26: its apps cover all of it, so there was no place left to take it by)
        if let Key::Place(g, _) = i.key {
            self.later(HELD, move |m| m.held(g));
        }
    }
    fn held(&mut self, g: u32) {
        let (key, x, y) = match &self.hold {
            Some(Hold::Press { key: key @ Key::Place(k, _), x, y, at, .. }) if *k == g && at.elapsed().as_secs_f32() >= HELD - 0.03 => (key.clone(), *x, *y),
            _ => return,
        };
        if self.lift(&Key::Name(g), x, y) {
            self.press_look(&key, false);
            let (x, y) = self.mouse;
            self.carry_to(x, y);
        }
    }
    fn slide_to(&mut self, k: &Key, x: f32) {
        if let Some((id, r)) = self.slider_of(k) {
            let half = self.cx.z.p(9.0);
            self.slide(id, (x - r.x - half) / (r.w - 2.0 * half));
        }
    }
    pub fn mouse_up(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        let cx = self.cx.clone();
        if self.take_swallow() {
            return;
        }
        if self.pop.open {
            self.pop.press(&cx, false);
            if let Some(i) = self.pop.hit(x, y) {
                self.run_line(i);
            }
            return;
        }
        match self.hold.take() {
            Some(Hold::Press { key, hero, .. }) => {
                self.press_look(&key, false);
                if matches!(key, Key::Res(_)) {
                    if !self.same_result_target(&key, hero, x, y) {
                        return;
                    }
                    if let Some(action) = hero {
                        return self.use_hero(&key, action);
                    }
                    self.act(&key);
                } else if self.item(&key).is_some_and(|i| i.r.has(x, y)) {
                    self.act(&key);
                }
            }
            Some(Hold::Text(_)) => self.field().f.end_drag(),
            Some(Hold::Slider(k)) => {
                let on = self.slider_of(&k).is_some_and(|s| s.1.has(x, y));
                self.slider_look(&k, on as u8);
            }
            Some(Hold::Bar(l, ..)) => {
                let on = self.bar_at(x, y) == Some(l);
                self.bar_look(l, on);
            }
            Some(Hold::Line { was, .. }) => {
                let on = self.on_line(x, y);
                self.s.home.hold_line(&cx, on as u8);
                if self.split != was {
                    self.out.push(Out::Act(rtbcore::startmenu::Act::Split(self.split)));
                }
            }
            // not pulled: a click like any other on what lies there
            Some(Hold::Edge { on: false, .. }) => {
                if let Some(i) = self.hit(x, y) {
                    self.act(&i.key);
                }
            }
            h @ Some(Hold::Edge { .. }) => {
                self.hold = h;
                self.end_edge(true);
            }
            h @ Some(Hold::Tile(_) | Hold::App(_)) => {
                self.hold = h;
                self.drop_it();
            }
            _ => {}
        }
    }
    pub fn right_up(&mut self, x: f32, y: f32, can_paste: bool) {
        self.mouse = (x, y);
        self.last_key = false;
        if self.hold.is_some() || self.pop.open && self.pop.r.has(x, y) {
            return;
        }
        let cx = self.cx.clone();
        let name = self.name_box().is_some_and(|r| r.has(x, y));
        if name || self.search_box().has(x, y) {
            if name != self.s.home.name.focus {
                self.focus_name(name);
            }
            // the caret goes to the pointer, unless it is on the selected text
            let dx = if name { cx.z.bx + cx.z.fx } else { 0.0 };
            let e = self.field();
            if !e.on_sel(x - dx) {
                e.down(&cx, x - dx, false, 1);
                e.f.end_drag();
            }
            return self.text_menu(x, y, can_paste);
        }
        match self.hit(x, y) {
            Some(i) => {
                self.context(&i.key, Some((x, y)));
            }
            None => self.hide_pop(),
        }
    }
    /// `d`: turns of the wheel, up is more than 0. `fresh`: the first one after a pause.
    /// The wheel only scrolls, it never changes the page. With Ctrl it changes the icon size.
    pub fn wheel(&mut self, x: f32, y: f32, d: f32, fresh: bool, ctrl: bool) {
        if self.hold.is_some() {
            return;
        }
        if ctrl {
            // a touchpad sends small parts of a notch: one step for each whole one
            self.notch = if fresh { d } else { self.notch + d };
            let steps = self.notch.trunc();
            self.notch -= steps;
            if steps != 0.0 {
                self.size_by(steps as i32);
            }
            return;
        }
        if self.pop.open {
            return;
        }
        let z = self.cx.z;
        if let Some(k) = self.hit(x, y).map(|i| i.key)
            && let Some((id, r)) = self.slider_of(&k)
            && r.has(x, y)
        {
            // a touchpad sends small parts of a notch: one step for each whole one
            self.notch = if fresh { d } else { self.notch + d };
            let steps = self.notch.trunc();
            self.notch -= steps;
            if steps != 0.0 {
                self.nudge(id, steps * 0.05);
            }
            return;
        }
        if !R::new(z.bx, z.by, z.bw + z.pad, z.bh).has(x, y) {
            return;
        }
        let l = self.list_now();
        // over the favourites only the favourites scroll, not over Recent beside them
        if let Some(l) = l.filter(|l| self.window(*l).has(x, y)) {
            self.scroll_by(l, -d * z.p(100.0));
        }
    }

    // ---- keys

    /// One step back: the small menu, the text, a group or a category, the page, then the menu closes.
    pub fn back(&mut self) {
        if self.pop.open {
            return self.hide_pop();
        }
        if matches!(self.hold, Some(Hold::Tile(_) | Hold::App(_) | Hold::Edge { .. } | Hold::Line { .. })) {
            return self.stop_hold();
        }
        if !self.s.search.edit.text().is_empty() {
            return self.act(&Key::Clear);
        }
        if self.group.is_some() {
            return self.close_group();
        }
        if self.view == View::All && self.cat.is_some() {
            return self.close_cat();
        }
        if self.view != View::Home && !self.seek {
            return self.go(View::Home, false, None);
        }
        self.close();
    }

    /// True: the key was used, no letter comes of it.
    pub fn key(&mut self, vk: u16, ctrl: bool, shift: bool, can_paste: bool) -> bool {
        if !self.open {
            return false;
        }
        let cx = self.cx.clone();
        if self.pop.open {
            let n = self.pop.lines.len();
            match vk {
                VK_LEFT | VK_RIGHT => {
                    self.pop.step(&cx, (vk == VK_RIGHT) as i32 - (vk == VK_LEFT) as i32, 0);
                }
                VK_UP | VK_DOWN if self.pop.step(&cx, 0, (vk == VK_DOWN) as i32 - (vk == VK_UP) as i32) => {}
                VK_DOWN | VK_TAB if n > 0 => {
                    let i = self.pop.sel.map(|i| (i + 1) % n).unwrap_or(0);
                    self.pop.pick(&cx, i);
                }
                VK_UP if n > 0 => {
                    let i = self.pop.sel.map(|i| (i + n - 1) % n).unwrap_or(n - 1);
                    self.pop.pick(&cx, i);
                }
                VK_RETURN => {
                    if let Some(i) = self.pop.sel {
                        self.last_key = true;
                        self.run_line(i);
                    }
                }
                VK_ESCAPE => self.hide_pop(),
                _ => {}
            }
            return true;
        }
        // while something is in the hand only Esc counts (a change now would be taken back by the drop)
        if matches!(self.hold, Some(Hold::Tile(_) | Hold::App(_) | Hold::Edge { .. } | Hold::Line { .. })) {
            if vk == VK_ESCAPE {
                self.stop_hold();
            }
            return true;
        }
        // Ctrl and + - 0: the icon size (never typed). On a group chosen with the keys + and - are its own size.
        if ctrl && matches!(vk, 0xBB | 0x6B | 0xBD | 0x6D | 0x30 | 0x60) {
            let own = self.by == By::Keys
                && !matches!(vk, 0x30 | 0x60)
                && match &self.cur {
                    Some(Key::Place(..) | Key::Name(_)) => true,
                    Some(Key::Tile(t)) => t.starts_with("g:"),
                    _ => false,
                };
            if !own {
                match vk {
                    0x30 | 0x60 => self.set_icons(rtbcore::startmenu::ICON),
                    0xBB | 0x6B => self.size_by(1),
                    _ => self.size_by(-1),
                }
                return true;
            }
        }
        // the text's own keys
        if ctrl && matches!(vk, 0x43 | 0x58 | 0x2D) {
            if self.field().f.has_sel() {
                let s = self.field().f.selected();
                self.out.push(Out::Clip(s));
                if vk == 0x58 {
                    self.edit(|e| e.insert("", false));
                }
            }
            return true;
        }
        if ctrl && vk == 0x56 || shift && vk == 0x2D {
            self.out.push(Out::Paste);
            return true;
        }
        if self.s.home.name.focus {
            match vk {
                VK_RETURN | VK_ESCAPE => {
                    self.focus_name(false);
                    self.last_key = true;
                }
                VK_TAB | VK_DOWN => {
                    self.focus_name(false);
                    self.last_key = true;
                    if let Some(i) = self.items().into_iter().find(|i| matches!(i.key, Key::Inside(_))) {
                        self.key_to(&i);
                    }
                }
                0x5D => {
                    let (x, y, h) = self.s.home.name.caret_at();
                    self.text_menu(cx.z.bx + cx.z.fx + x, cx.z.by + y + h, can_paste);
                }
                _ => return self.field_key(vk, ctrl, shift),
            }
            return true;
        }
        let empty = self.s.search.edit.text().is_empty();
        let on_key = self.cur.is_some() && self.by == By::Keys;
        match vk {
            VK_ESCAPE => {
                self.last_key = true;
                self.back();
                return true;
            }
            0x20 if empty && !ctrl && on_key && self.view == View::Set => return self.key(VK_RETURN, false, false, can_paste),
            0x20 if empty && !ctrl => {
                if !self.seek {
                    self.close();
                }
                return true;
            }
            VK_RETURN => {
                self.last_key = true;
                let k = self.cur.clone().or_else(|| if self.view == View::Res { self.first_found() } else { None });
                if let Some(k) = k {
                    self.press_look(&k, true);
                    let k2 = k.clone();
                    self.later(0.09, move |m| m.press_look(&k2, false));
                    if matches!(k, Key::Res(_)) { self.use_row_as(&k, ctrl, shift) } else { self.act(&k) }
                }
                return true;
            }
            VK_TAB => {
                self.last_key = true;
                if self.view == View::Res {
                    self.next_kind(shift);
                    return true;
                }
                self.tab(shift);
                return true;
            }
            0x5D | 0x79 if vk == 0x5D || shift => {
                self.last_key = true;
                match self.cur.clone() {
                    Some(k) => {
                        self.context(&k, None);
                    }
                    None => {
                        let (x, y, h) = self.s.search.edit.caret_at();
                        self.text_menu(x, y + h, can_paste);
                    }
                }
                return true;
            }
            _ => {}
        }
        // a group: its name, its size
        let group = match &self.cur {
            Some(Key::Place(g, _) | Key::Name(g)) => Some(*g),
            Some(Key::Tile(t)) => t.strip_prefix("g:").and_then(|g| g.parse().ok()),
            _ => None,
        };
        if let Some(g) = group {
            if vk == 0x71 {
                self.last_key = true;
                self.open_group(g, true);
                return true;
            }
            // Ctrl and + or -: bigger or smaller; Ctrl, Shift and an arrow: only wider, narrower, higher or lower
            let plus = ctrl && matches!(vk, 0xBB | 0x6B | 0xBD | 0x6D);
            let arrow = ctrl && shift && on_key && matches!(vk, VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN);
            if plus || arrow {
                self.last_key = true;
                let (now, cols) = (self.span_of(g).unwrap_or((1, 1)), cx.z.cols);
                let to = if plus {
                    favs::next_span(now, matches!(vk, 0xBB | 0x6B), cols)
                } else {
                    Some(favs::stretch(now, (vk == VK_RIGHT) as i32 - (vk == VK_LEFT) as i32, (vk == VK_DOWN) as i32 - (vk == VK_UP) as i32, cols))
                };
                if let Some(to) = to.filter(|t| *t != now) {
                    self.resize(g, to);
                    let k = if to == (1, 1) { Key::Tile(format!("g:{g}")) } else { Key::Name(g) };
                    if let Some(i) = self.item(&k) {
                        self.key_to(&i);
                    }
                }
                return true;
            }
        }
        if vk == VK_DELETE && on_key && self.delete_cur() {
            return true;
        }
        if matches!(vk, VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN) {
            return self.arrow(vk, ctrl, shift, empty, on_key);
        }
        if vk == VK_BACK && empty {
            self.last_key = true;
            if self.group.is_some() || self.view != View::Home && !self.seek {
                self.back();
            }
            return true;
        }
        if self.view == View::Res && matches!(vk, VK_HOME | VK_END | VK_PRIOR | VK_NEXT) && !shift && self.res_len() > 0 {
            self.last_key = true;
            let (now, page) = (self.res_now().unwrap_or(0), self.res_page());
            self.choose_at(match vk {
                VK_HOME => 0,
                VK_END => usize::MAX,
                VK_PRIOR => now.saturating_sub(page),
                _ => now + page,
            });
            return true;
        }
        if matches!(vk, VK_HOME | VK_END) && on_key && self.view != View::Res {
            self.last_key = true;
            let g = self.cur.as_ref().and_then(|k| self.item(k)).map(|i| i.group());
            let v: Vec<It> = self.items().into_iter().filter(|i| Some(i.group()) == g).collect();
            if let Some(i) = if vk == VK_HOME { v.first() } else { v.last() } {
                self.key_to(&i.clone());
            }
            return true;
        }
        if matches!(vk, VK_PRIOR | VK_NEXT) && self.view == View::All {
            self.last_key = true;
            let v: Vec<It> = self.items().into_iter().filter(|i| matches!(i.key, Key::App(_))).collect();
            let at = self.cur.as_ref().and_then(|c| v.iter().position(|i| i.key == *c)).map(|i| i as i32).unwrap_or(-1);
            let to = (at + if vk == VK_NEXT { 18 } else { -18 }).clamp(0, (v.len() as i32 - 1).max(0));
            if let Some(i) = v.get(to as usize) {
                self.key_to(&i.clone());
            }
            return true;
        }
        self.field_key(vk, ctrl, shift)
    }
    fn arrow(&mut self, vk: u16, ctrl: bool, shift: bool, empty: bool, on_key: bool) -> bool {
        let dx = (vk == VK_RIGHT) as i32 - (vk == VK_LEFT) as i32;
        let dy = (vk == VK_DOWN) as i32 - (vk == VK_UP) as i32;
        if ctrl && on_key && self.shift_tile(dx, dy) {
            return true;
        }
        let step = self.cur.clone().filter(|_| on_key).and_then(|k| self.slider_of(&k)).map(|s| s.0);
        let is_res = |k: &Option<Key>| matches!(k, Some(Key::Res(_)));
        if self.view == View::Res {
            if dy != 0 {
                self.last_key = true;
                if self.cur.is_some() && !is_res(&self.cur) {
                    self.walk(0, dy);
                    return true;
                }
                match self.res_now() {
                    None => self.choose_at(0),
                    Some(at) if dy < 0 => self.choose_at(at.saturating_sub(1)),
                    Some(at) if at + 1 >= self.res_len() => {
                        if let Some(i) = self.item(&Key::AllBtn) {
                            self.key_to(&i);
                        }
                    }
                    Some(at) => self.choose_at(at + 1),
                }
                return true;
            }
            if on_key && !is_res(&self.cur) {
                self.last_key = true;
                self.walk(dx, 0);
                return true;
            }
            if let Some(id) = step {
                self.nudge(id, dx as f32 * 0.05);
                return true;
            }
            return self.field_key(vk, ctrl, shift);
        }
        if !empty && self.cur.is_none() && dx != 0 || shift {
            return self.field_key(vk, ctrl, shift);
        }
        self.last_key = true;
        if let (Some(id), true) = (step, dx != 0) {
            self.nudge(id, dx as f32 * 0.05);
            return true;
        }
        self.walk(dx, dy);
        true
    }
    fn field_key(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        let Some(new) = self.field().key(vk, ctrl, shift) else { return false };
        self.edit(|_| new);
        true
    }
    /// A letter: it goes to the field from wherever the light is.
    pub fn letter(&mut self, s: &str) {
        if self.pop.open || self.hold.is_some() || !self.open {
            return;
        }
        let s = s.to_string();
        self.edit(move |e| e.typed(&s));
    }
    /// Text an input method is still putting together (the caret in it), or none.
    pub fn composing(&mut self, c: Option<(String, usize)>) {
        if !self.open {
            return;
        }
        let cx = self.cx.clone();
        if c.is_some() && self.field().f.has_sel() {
            self.edit(|e| e.insert("", false));
        }
        let e = self.field();
        let at = e.f.caret;
        e.comp = c.map(|(s, i)| (at, s, i));
        e.show(&cx);
        self.sync();
    }
    pub fn paste(&mut self, s: &str) {
        self.edit(|e| e.insert(s, false));
    }

    fn delete_cur(&mut self) -> bool {
        let Some(k) = self.cur.clone() else { return false };
        let Some(me) = self.item(&k) else { return false };
        // the light goes to the neighbour
        let v: Vec<Key> = self.items().into_iter().filter(|i| i.group() == me.group()).map(|i| i.key).collect();
        let i = v.iter().position(|x| *x == k).unwrap_or(0);
        let next = v.get(i + 1).or_else(|| i.checked_sub(1).and_then(|i| v.get(i))).cloned();
        let new = match &k {
            Key::Tile(t) if t == "+" => return false,
            Key::Tile(t) => match t.split_at(2) {
                ("g:", g) => favs::remove_group(&self.favs, g.parse().unwrap_or(0)),
                (_, id) => favs::remove_app(&self.favs, id),
            },
            Key::Name(g) => favs::remove_group(&self.favs, *g),
            Key::Place(_, id) if favs::has(&self.favs, id) => favs::remove_app(&self.favs, id),
            Key::Inside(id) => favs::take_out(&self.favs, id),
            Key::Rec(r) | Key::RecAll(r) => {
                let r = r.clone();
                self.last_key = true;
                self.drop_recent(&r);
                self.light_to(next);
                return true;
            }
            _ => return false,
        };
        self.last_key = true;
        self.keep(0, None, None);
        self.change_favs(new, None);
        self.light_to(next);
        true
    }
    fn light_to(&mut self, k: Option<Key>) {
        if let Some(i) = k.and_then(|k| self.item(&k)) {
            self.key_to(&i);
        }
    }
    /// Ctrl and an arrow: the tile itself goes that way.
    fn shift_tile(&mut self, dx: i32, dy: i32) -> bool {
        let key = match &self.cur {
            Some(Key::Tile(t)) if t != "+" => t.clone(),
            Some(Key::Name(g)) => format!("g:{g}"),
            _ => return false,
        };
        let Some(i) = self.favs.iter().position(|f| super::pages::tile_key(f) == key) else { return false };
        self.last_key = true;
        let c = favs::pack(&self.favs, self.cx.z.cols).0[i];
        let mut v: Vec<Fav> = self.favs.clone();
        let f = v.remove(i);
        let j = favs::best_index(&v, &f, clamp(c.col as f32 + dx as f32, 0.0, (self.cx.z.cols - c.w) as f32), (c.row as f32 + dy as f32).max(0.0), i as f32 + dx as f32 * 0.5, self.cx.z.cols);
        v.insert(j, f);
        self.change_favs(v, None);
        if let Some(i) = self.cur.clone().and_then(|k| self.item(&k)) {
            self.reveal(&i);
        }
        true
    }

    /// Tab: the parts of the page one after the other, then the field again.
    fn tab(&mut self, back: bool) {
        let all = self.items();
        let mut stops: Vec<u8> = all.iter().map(|i| i.stop()).filter(|t| *t < 99).collect();
        stops.sort();
        stops.dedup();
        let res = self.view == View::Res;
        let now = match &self.cur {
            Some(_) if res && self.by == By::Auto => stops.iter().position(|s| *s == 7),
            Some(k) => all.iter().find(|i| i.key == *k).and_then(|i| stops.iter().position(|s| *s == i.stop())),
            None => None,
        };
        let to = match (now, back) {
            (None, true) => stops.len() as i32 - 1,
            (None, false) => 0,
            (Some(i), true) => i as i32 - 1,
            (Some(i), false) => i as i32 + 1,
        };
        match usize::try_from(to).ok().and_then(|i| stops.get(i)).and_then(|s| all.iter().find(|i| i.stop() == *s)) {
            Some(i) => self.key_to(&i.clone()),
            None => {
                let f = if res { self.first_found() } else { None };
                self.set_cur(f, By::Auto);
                self.sync();
            }
        }
    }

    /// The arrows go by where things stand; first inside the same part of the page.
    fn walk(&mut self, dx: i32, dy: i32) {
        let all = self.items();
        let z = self.cx.z;
        let Some(c) = self.cur.as_ref().and_then(|k| all.iter().find(|i| i.key == *k)).cloned() else {
            if dy > 0 || dx != 0 {
                let f = all.iter().find(|i| i.block() != 0 && i.block() != 10).or_else(|| all.first());
                if let Some(i) = f.cloned() {
                    self.key_to(&i);
                }
            }
            return;
        };
        let r = c.r;
        let best = |v: Vec<&It>| -> Option<It> {
            let mut b: Option<(f32, It)> = None;
            for e in v {
                if e.key == c.key {
                    continue;
                }
                let q = e.r;
                let (main, cross);
                if dx != 0 {
                    if q.b().min(r.b()) - q.y.max(r.y) < 2.0 {
                        continue;
                    }
                    main = if dx > 0 { q.x - r.r() } else { r.x - q.r() };
                    cross = (q.cy() - r.cy()).abs() * 0.2;
                } else {
                    main = if dy > 0 { q.y - r.b() } else { r.y - q.b() };
                    cross = (q.x.max(r.x) - q.r().min(r.r())).max(0.0) + (q.cx() - r.cx()).abs() * 0.2;
                }
                if main < -6.0 * z.s {
                    continue;
                }
                let s = main.max(0.0) * 2.0 + cross;
                if b.as_ref().is_none_or(|b| s < b.0) {
                    b = Some((s, e.clone()));
                }
            }
            b.map(|b| b.1)
        };
        let near = if c.block() != 0 { best(all.iter().filter(|e| e.block() == c.block()).collect()) } else { None };
        let seen = |e: &&It| {
            e.list.is_none_or(|l| {
                let w = self.window(l);
                e.r.b() > w.y + 4.0 && e.r.y < w.b() - 4.0
            })
        };
        let n = near.or_else(|| best(all.iter().filter(|e| c.block() == 0 || e.block() != c.block()).filter(seen).collect()));
        match n {
            Some(i) => self.key_to(&i),
            None if dy < 0 => self.set_cur(None, By::None),
            None => {}
        }
    }
}
