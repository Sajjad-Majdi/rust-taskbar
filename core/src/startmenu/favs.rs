//! The favourites' grid as pure functions: where each tile stands, where a dragged one would land, and every change
//! a hand can make to the list. The rules are the design page's (`pack`, `bestIndex`, `tidy`, `setZ`, ...).
//! Every change takes the list and gives a new, tidy one, so the menu can show it and send it as `Act::Favs`.
use super::{Fav, Group};
use std::collections::HashSet;

/// The columns of the page; the menu has more or fewer when Recent beside them gets narrower or wider.
pub const COLS: usize = 5;
/// The widest and the highest block of a group, in cells of the grid.
pub const WIDE: usize = 4;
pub const HIGH: usize = 3;
/// What one key for "bigger" goes through; every other size is pulled, or chosen by width and height.
const LADDER: [(usize, usize); 2] = [(1, 1), (2, 2)];
/// No group is wider or higher than this (older ones were, and get this big when they are read).
pub const BIG: usize = 2;
/// The small group whose four apps are still clicked one by one: one and a half cells wide and high.
pub const COMPACT: u8 = 50;

/// How a block of `w` x `h` cells is written in `Group::size`: 1 is the small group, else 100 + 10 w + h.
pub fn size_of(w: usize, h: usize) -> u8 {
    let (w, h) = (w.clamp(1, WIDE), h.clamp(1, HIGH));
    if (w, h) == (1, 1) { 1 } else { (100 + 10 * w + h) as u8 }
}

/// The cells a group of this size covers: columns and rows. Older versions wrote a number of places (4 to 16);
/// what is not known is a small group.
pub fn span(size: u8) -> (usize, usize) {
    match size {
        4 => (2, 1),
        6 | 9 => (2, 2),
        12 => (3, 2),
        16 => (3, 3),
        // (for whoever asks in whole cells)
        COMPACT => (2, 2),
        111..=143 => {
            let (w, h) = ((size as usize - 100) / 10, size as usize % 10);
            if (1..=HIGH).contains(&h) { (w, h) } else { (1, 1) }
        }
        _ => (1, 1),
    }
}

/// The small group: one cell, little pictures, a click opens it.
pub fn is_small(size: u8) -> bool {
    span(size) == (1, 1)
}

/// The places inside a block of `w` x `h` cells that shows `n` apps: columns and rows. The apps and the one free
/// place share the whole block, so few stand large and many stand close. More apps than the closest grid holds: the
/// last place is the stack of the rest.
pub fn places(w: usize, h: usize, n: usize) -> (usize, usize) {
    if (w, h) == (1, 1) {
        return (1, 1);
    }
    let most = most(w, h);
    let need = n.max(1) + 1;
    let (mut best, mut least) = (most, f32::MAX);
    // (more columns first: they win when two ways are as good)
    for c in (1..=most.0).rev() {
        for r in 1..=most.1 {
            if c * r < need {
                continue;
            }
            // holes are bad, and so are places of another shape than the grid's cells
            let holes = (c * r - need) as f32 / (c * r) as f32;
            let shape = ((c * h) as f32 / (r * w) as f32).ln().abs();
            let bad = holes + 0.6 * shape;
            if bad < least - 1e-4 {
                (best, least) = ((c, r), bad);
            }
        }
    }
    best
}

/// The closest grid a block of `w` x `h` cells holds.
fn most(w: usize, h: usize) -> (usize, usize) {
    if h == 1 { (2 * w, 1) } else { ([2, 3, 4, 6][w.clamp(1, WIDE) - 1], [1, 3, 4][h.clamp(1, HIGH) - 1]) }
}

/// Every size a group can be chosen at (Sajjad 2026-12-26: nine apps in 2 x 2 cells is the biggest, and every size below
/// it is there): `Group::size`, the columns and rows of apps, its name. In two rows of five.
pub const SIZES: [(u8, (usize, usize), &str); 10] = [
    (1, (1, 1), "Folder"),
    (COMPACT, (2, 2), "2 \u{d7} 2 small"),
    (112, (2, 2), "2 \u{d7} 2 narrow"),
    (122, (2, 2), "2 \u{d7} 2 large"),
    (122, (3, 3), "3 \u{d7} 3"),
    (121, (2, 1), "2 \u{d7} 1"),
    (121, (3, 1), "3 \u{d7} 1"),
    (112, (2, 3), "2 \u{d7} 3 narrow"),
    (122, (3, 2), "3 \u{d7} 2"),
    (122, (2, 3), "2 \u{d7} 3 large"),
];
/// How they stand in the menu: columns and rows.
pub const GRID: (usize, usize) = (5, 2);

/// Which of `SIZES` a group has now (the nearest one).
pub fn size_now(g: &Group) -> usize {
    let (w, h) = span(g.size);
    let (c, r) = if g.size == COMPACT { (2, 2) } else { shown(g, w, h) };
    let far = |s: &(u8, (usize, usize), &str)| (s.0 != g.size) as usize * 100 + s.1.0.abs_diff(c) + s.1.1.abs_diff(r);
    (0..SIZES.len()).min_by_key(|&i| far(&SIZES[i])).unwrap_or(0)
}

/// The places a group shows in a block of `w` x `h` cells: what was chosen for it (Sajjad 2026-12-26: it does not
/// change with the number of apps; what has no place stands in the stack).
pub fn shown(g: &Group, w: usize, h: usize) -> (usize, usize) {
    if (w, h) == (1, 1) || g.grid == 0 {
        return places(w, h, g.ids.len());
    }
    let (c, r) = most(w, h);
    (((g.grid / 10) as usize).clamp(1, c), ((g.grid % 10) as usize).clamp(1, r))
}

/// One of `SIZES` for a group; it stays as near to its place as it can.
pub fn set_size(favs: &[Fav], key: u32, n: usize, cols: usize) -> Vec<Fav> {
    let Some(i) = index_of_group(favs, key) else { return favs.to_vec() };
    let (Fav::Group(g), Some(&(size, (c, r), _))) = (&favs[i], SIZES.get(n)) else { return favs.to_vec() };
    resized(favs, i, Group { size, grid: if size == 1 { 0 } else { (10 * c + r) as u8 }, ..g.clone() }, false, cols)
}

/// The size for a group that comes with this many apps.
pub fn fit(count: usize) -> u8 {
    match count {
        0..=2 => 1,
        _ => size_of(BIG, BIG),
    }
}

/// `dw` cells wider and `dh` cells higher. A small group gets to 2 x 2 first, whichever way it is pulled: only a big
/// one has a width and a height of its own.
pub fn stretch((w, h): (usize, usize), dw: i32, dh: i32, cols: usize) -> (usize, usize) {
    let (most, high) = (BIG.min(cols) as i32, BIG as i32);
    if (w, h) == (1, 1) {
        return if dw > 0 || dh > 0 { ((1 + dw).clamp(2, most) as usize, (1 + dh).clamp(2, high) as usize) } else { (1, 1) };
    }
    ((w as i32 + dw).clamp(1, most) as usize, (h as i32 + dh).clamp(1, high) as usize)
}

/// The next block on the way from small to the biggest one, or back.
pub fn next_span((w, h): (usize, usize), up: bool, cols: usize) -> Option<(usize, usize)> {
    let mut l = LADDER.iter().copied().filter(|s| s.0 <= cols);
    if up { l.find(|s| s.0 * s.1 > w * h) } else { l.filter(|s| s.0 * s.1 < w * h).last() }
}

/// The cells an item covers on a page of `cols` columns: a block that is too wide for it gets as wide as the page.
pub fn span_in(f: &Fav, cols: usize) -> (usize, usize) {
    let (w, h) = span_of(f);
    (w.min(cols), h)
}

pub fn span_of(f: &Fav) -> (usize, usize) {
    match f {
        Fav::App(_) => (1, 1),
        Fav::Group(g) => span(g.size),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub col: usize,
    pub row: usize,
    pub w: usize,
    pub h: usize,
    /// a compact group: 1.5 x 1.5 cells, and it may start half a cell further (right, down)
    pub compact: bool,
    pub half: (bool, bool),
}

impl Cell {
    /// Column, row, width and height in cells, with the halves.
    pub fn at(&self) -> (f32, f32, f32, f32) {
        let half = |on: bool| if on { 0.5 } else { 0.0 };
        let (w, h) = if self.compact { (1.5, 1.5) } else { (self.w as f32, self.h as f32) };
        (self.col as f32 + half(self.half.0), self.row as f32 + half(self.half.1), w, h)
    }
}

/// The cell of every item, in the order of the list, and the number of rows. The first free place wins, so small
/// tiles always fill the gaps beside big ones. Apps and blocks stand on whole cells; a compact group also half way, so
/// two of them take three columns.
pub fn pack(favs: &[Fav], cols: usize) -> (Vec<Cell>, usize) {
    pack_spans(favs.iter().map(halves), cols)
}

/// What an item covers in half cells.
fn halves(f: &Fav) -> (usize, usize) {
    match f {
        Fav::Group(g) if g.size == COMPACT => (3, 3),
        f => {
            let (w, h) = span_of(f);
            (2 * w, 2 * h)
        }
    }
}

fn pack_spans(spans: impl Iterator<Item = (usize, usize)>, cols: usize) -> (Vec<Cell>, usize) {
    let cols = 2 * cols.clamp(3, 8);
    // one bit per half column, one number per half row
    let mut taken: Vec<u32> = vec![];
    let mut out = vec![];
    let mut rows = 0;
    // rows before this one are full: a long list does not search them again
    let mut first = 0usize;
    for (w, h) in spans {
        let w = w.min(cols);
        let step = if w == 3 { 1 } else { 2 };
        let bits = (1u32 << w) - 1;
        let mut r = first.next_multiple_of(step);
        let (row, col) = 'find: loop {
            for c in (0..=cols - w).step_by(step) {
                if (r..r + h).all(|y| taken.get(y).copied().unwrap_or(0) & (bits << c) == 0) {
                    break 'find (r, c);
                }
            }
            r += step;
        };
        if taken.len() < row + h {
            taken.resize(row + h, 0);
        }
        for t in &mut taken[row..row + h] {
            *t |= bits << col;
        }
        while taken.get(first).is_some_and(|t| *t == (1u32 << cols) - 1) {
            first += 1;
        }
        rows = rows.max(row + h);
        out.push(Cell { col: col / 2, row: row / 2, w: w.div_ceil(2), h: h.div_ceil(2), compact: step == 1, half: (col % 2 == 1, row % 2 == 1) });
    }
    (out, rows.div_ceil(2))
}

/// The place in `favs` (which does not hold `item`) that brings `item` nearest to this column and row. `near`: the
/// place it had, which decides between places alike.
pub fn best_index(favs: &[Fav], item: &Fav, col: f32, row: f32, near: f32, cols: usize) -> usize {
    let mut spans: Vec<(usize, usize)> = favs.iter().map(halves).collect();
    let me = halves(item);
    let (mut best, mut least) = (0, f64::MAX);
    for i in 0..=favs.len() {
        spans.insert(i, me);
        let c = pack_spans(spans[..=i].iter().copied(), cols).0[i];
        spans.remove(i);
        let d = (c.at().0 as f64 - col as f64).abs() + (c.at().1 as f64 - row as f64).abs() * 1.3 + (i as f64 - near as f64).abs() * 0.002;
        if d < least {
            least = d;
            best = i;
        }
    }
    best
}

/// A group with one app becomes that app and an empty one goes; sizes are written the way of today.
pub fn tidy(favs: Vec<Fav>) -> Vec<Fav> {
    favs.into_iter()
        .filter_map(|f| match f {
            Fav::App(_) => Some(f),
            Fav::Group(mut g) => match g.ids.len() {
                0 => None,
                1 => g.ids.pop().map(Fav::App),
                _ => {
                    let (w, h) = span(g.size);
                    let (w, h) = (w.min(BIG), h.min(BIG));
                    if g.size == COMPACT {
                        g.grid = 22;
                        return Some(Fav::Group(g));
                    }
                    g.size = size_of(w, h);
                    // (from an older version, or just made big: what it shows now is what it goes on showing)
                    if (w, h) == (1, 1) {
                        g.grid = 0;
                    } else if g.grid == 0 {
                        let (c, r) = places(w, h, g.ids.len());
                        g.grid = (10 * c + r) as u8;
                    }
                    Some(Fav::Group(g))
                }
            },
        })
        .collect()
}

/// An app stands once, a key belongs to one group: a list from a file or an older version is put right.
pub fn clean(favs: Vec<Fav>) -> Vec<Fav> {
    let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
    let mut spare = next_key(&favs);
    let mut out = vec![];
    for f in favs {
        match f {
            Fav::App(id) => {
                if !id.is_empty() && ids.insert(id.clone()) {
                    out.push(Fav::App(id));
                }
            }
            Fav::Group(mut g) => {
                g.ids.retain(|id| !id.is_empty() && ids.insert(id.clone()));
                if !keys.insert(g.key) {
                    g.key = spare;
                    keys.insert(spare);
                    spare += 1;
                }
                out.push(Fav::Group(g));
            }
        }
    }
    tidy(out)
}

/// A key no group in the list has.
pub fn next_key(favs: &[Fav]) -> u32 {
    favs.iter().map(|f| if let Fav::Group(g) = f { g.key } else { 0 }).max().unwrap_or(0) + 1
}

pub fn has(favs: &[Fav], id: &str) -> bool {
    favs.iter().any(|f| match f {
        Fav::App(x) => x == id,
        Fav::Group(g) => g.ids.iter().any(|x| x == id),
    })
}

pub fn group(favs: &[Fav], key: u32) -> Option<&Group> {
    favs.iter().find_map(|f| match f {
        Fav::Group(g) if g.key == key => Some(g),
        _ => None,
    })
}

pub fn index_of_group(favs: &[Fav], key: u32) -> Option<usize> {
    favs.iter().position(|f| matches!(f, Fav::Group(g) if g.key == key))
}

/// The group an app is in.
pub fn group_of(favs: &[Fav], id: &str) -> Option<u32> {
    favs.iter().find_map(|f| match f {
        Fav::Group(g) if g.ids.iter().any(|x| x == id) => Some(g.key),
        _ => None,
    })
}

/// The list without this app, wherever it stands. Not tidied: a drag needs the group it left as it is.
pub fn without(favs: &[Fav], id: &str) -> Vec<Fav> {
    favs.iter()
        .filter(|f| !matches!(f, Fav::App(x) if x == id))
        .map(|f| match f {
            Fav::Group(g) if g.ids.iter().any(|x| x == id) => Fav::Group(Group { ids: g.ids.iter().filter(|x| *x != id).cloned().collect(), ..g.clone() }),
            f => f.clone(),
        })
        .collect()
}

/// Add a favourite: into this group, else at the end.
pub fn add(favs: &[Fav], id: &str, to: Option<u32>) -> Vec<Fav> {
    let mut v = favs.to_vec();
    if has(&v, id) {
        return v;
    }
    match to.and_then(|k| index_of_group(&v, k)) {
        Some(i) => {
            if let Fav::Group(g) = &mut v[i] {
                g.ids.push(id.to_string());
            }
        }
        None => v.push(Fav::App(id.to_string())),
    }
    v
}

pub fn remove_app(favs: &[Fav], id: &str) -> Vec<Fav> {
    tidy(without(favs, id))
}

pub fn remove_group(favs: &[Fav], key: u32) -> Vec<Fav> {
    favs.iter().filter(|f| !matches!(f, Fav::Group(g) if g.key == key)).cloned().collect()
}

/// An app out of its group: it stands right after it.
pub fn take_out(favs: &[Fav], id: &str) -> Vec<Fav> {
    let Some(i) = group_of(favs, id).and_then(|k| index_of_group(favs, k)) else { return favs.to_vec() };
    let mut v = without(favs, id);
    v.insert(i + 1, Fav::App(id.to_string()));
    tidy(v)
}

/// The group's apps stand where the group stood.
pub fn ungroup(favs: &[Fav], key: u32) -> Vec<Fav> {
    favs.iter()
        .flat_map(|f| match f {
            Fav::Group(g) if g.key == key => g.ids.iter().cloned().map(Fav::App).collect(),
            f => vec![f.clone()],
        })
        .collect()
}

/// An empty name becomes "Group".
pub fn rename(favs: &[Fav], key: u32, name: &str) -> Vec<Fav> {
    let name = if name.trim().is_empty() { "Group" } else { name.trim() };
    favs.iter()
        .map(|f| match f {
            Fav::Group(g) if g.key == key => Fav::Group(Group { name: name.to_string(), ..g.clone() }),
            f => f.clone(),
        })
        .collect()
}

/// Another size for a group: `w` x `h` cells. `left`: pulled by its left edge, so the right edge stays where it is.
pub fn set_span(favs: &[Fav], key: u32, (w, h): (usize, usize), left: bool, cols: usize) -> Vec<Fav> {
    let v = favs.to_vec();
    let Some(i) = index_of_group(favs, key) else { return v };
    let Fav::Group(g) = &favs[i] else { return v };
    let (w, h) = (w.clamp(1, BIG.min(cols)), h.clamp(1, BIG));
    if span_in(&favs[i], cols) == (w, h) {
        return v;
    }
    // another block: a small group gets as many places as suit it and its apps; a big one keeps its own as far as they
    // fit, and has one for each cell at least
    let (c, r) = if g.grid == 0 || (w, h) == (1, 1) {
        places(w, h, g.ids.len())
    } else {
        let (mc, mr) = most(w, h);
        (((g.grid / 10) as usize).max(w).min(mc), ((g.grid % 10) as usize).max(h).min(mr))
    };
    resized(favs, i, Group { size: size_of(w, h), grid: if (w, h) == (1, 1) { 0 } else { (10 * c + r) as u8 }, ..g.clone() }, left, cols)
}

/// The group at `i` as `new`, as near to its place as it can stand.
fn resized(favs: &[Fav], i: usize, new: Group, left: bool, cols: usize) -> Vec<Fav> {
    let mut v = favs.to_vec();
    let at = pack(favs, cols).0[i];
    let (w, _) = span(new.size);
    let col = if left { (at.col + at.w).saturating_sub(w) } else { at.col.min(cols - w.min(cols)) };
    let new = Fav::Group(new);
    v.remove(i);
    let k = best_index(&v, &new, col as f32, at.row as f32, i as f32, cols);
    v.insert(k, new);
    v
}

/// What an app or a group is dropped on.
#[derive(Clone, Debug, PartialEq)]
pub enum Onto {
    App(String),
    Group(u32),
}

/// Drop an app on another one (a new group is made there) or into a group (`at`: the place in it, else the end).
pub fn join(favs: &[Fav], id: &str, onto: &Onto, at: Option<usize>) -> Vec<Fav> {
    if matches!(onto, Onto::App(x) if x == id) {
        return favs.to_vec();
    }
    let there = |f: &Fav| match (onto, f) {
        (Onto::App(x), Fav::App(y)) => x == y,
        (Onto::Group(k), Fav::Group(g)) => *k == g.key,
        _ => false,
    };
    if !favs.iter().any(there) {
        return favs.to_vec();
    }
    let key = next_key(favs);
    let v = without(favs, id)
        .into_iter()
        .map(|f| {
            if !there(&f) {
                return f;
            }
            match f {
                Fav::App(x) => Fav::Group(Group { key, name: "Group".into(), size: 1, grid: 0, ids: vec![x, id.to_string()] }),
                Fav::Group(mut g) => {
                    let i = at.unwrap_or(g.ids.len()).min(g.ids.len());
                    g.ids.insert(i, id.to_string());
                    Fav::Group(g)
                }
            }
        })
        .collect();
    tidy(v)
}

/// The app's place inside its own big group while it is dragged over its plate: the last place is the stack's.
pub fn move_inside(favs: &[Fav], key: u32, id: &str, at: usize, cols: usize) -> Vec<Fav> {
    favs.iter()
        .map(|f| match f {
            Fav::Group(g) if g.key == key && g.ids.iter().any(|x| x == id) => {
                let mut ids: Vec<String> = g.ids.iter().filter(|x| *x != id).cloned().collect();
                let (w, h) = span_in(f, cols);
                let (c, r) = shown(g, w, h);
                let most = (c * r).saturating_sub(if g.ids.len() > c * r { 2 } else { 1 });
                ids.insert(at.min(most).min(ids.len()), id.to_string());
                Fav::Group(Group { ids, ..g.clone() })
            }
            f => f.clone(),
        })
        .collect()
}

/// A dragged item dropped at a place: `rest` is the list without it (or, for an app out of a group, the list as it
/// was), `at` comes from `best_index`.
pub fn place(rest: &[Fav], item: &Fav, at: usize) -> Vec<Fav> {
    let mut v = rest.to_vec();
    if let Fav::App(id) = item {
        // out of a group: only the group's list gets shorter, so `at` stays right
        for f in &mut v {
            if let Fav::Group(g) = f {
                g.ids.retain(|x| x != id);
            }
        }
    }
    v.insert(at.min(v.len()), item.clone());
    tidy(v)
}

/// One place on or back by the keyboard (Ctrl and arrows).
pub fn shift(favs: &[Fav], from: usize, to: usize) -> Vec<Fav> {
    let mut v = favs.to_vec();
    if from < v.len() {
        let f = v.remove(from);
        v.insert(to.min(v.len()), f);
    }
    v
}

/// The list as it was before the last change. One step, as in the menu: the button stands there for 7 s.
#[derive(Clone, Debug, Default)]
pub struct Undo(Option<Vec<Fav>>);

impl Undo {
    pub fn keep(&mut self, favs: &[Fav]) {
        self.0 = Some(favs.to_vec());
    }
    pub fn take(&mut self) -> Option<Vec<Fav>> {
        self.0.take()
    }
    pub fn clear(&mut self) {
        self.0 = None;
    }
    pub fn ready(&self) -> bool {
        self.0.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(n: &str) -> Fav {
        Fav::App(n.into())
    }
    fn g(key: u32, size: u8, n: usize) -> Fav {
        Fav::Group(Group { key, name: format!("G{key}"), size, grid: 0, ids: (0..n).map(|i| format!("g{key}-{i}")).collect() })
    }
    fn at(v: &[Fav]) -> Vec<(usize, usize)> {
        pack(v, COLS).0.iter().map(|c| (c.col, c.row)).collect()
    }

    #[test]
    fn small_tiles_fill_the_gaps_beside_big_groups() {
        let v = [a("1"), a("2"), a("3"), g(1, 9, 10), a("4"), a("5"), a("6"), a("7"), a("8"), a("9"), a("10"), g(2, 1, 3)];
        assert_eq!(at(&v), [(0, 0), (1, 0), (2, 0), (3, 0), (0, 1), (1, 1), (2, 1), (0, 2), (1, 2), (2, 2), (3, 2), (4, 2)]);
        assert_eq!(pack(&v, COLS).1, 3);
        // 3 + 3 does not fit in a row: the next small one still goes beside the first
        let v = [g(1, 16, 16), g(2, 12, 12), a("x")];
        assert_eq!(at(&v), [(0, 0), (0, 3), (3, 0)]);
        assert_eq!(pack(&v, COLS).1, 5);
        // more columns: beside each other; three hold the widest
        assert_eq!(pack(&v, 6).0[1], Cell { col: 3, row: 0, w: 3, h: 2, ..Default::default() });
        assert_eq!(pack(&v, 3).1, 6);
        assert_eq!(pack(&[], COLS), (vec![], 0));
    }

    #[test]
    fn a_page_with_fewer_columns_holds_a_wide_group() {
        let v = [g(1, 143, 9), a("x")];
        assert_eq!(pack(&v, 6).0[0], Cell { col: 0, row: 0, w: 4, h: 3, ..Default::default() });
        assert_eq!(pack(&v, 3), (vec![Cell { col: 0, row: 0, w: 3, h: 3, ..Default::default() }, Cell { col: 0, row: 3, w: 1, h: 1, ..Default::default() }], 4));
        assert_eq!(best_index(&v[1..], &v[0], 0.0, 0.0, 0.0, 3), 0);
        assert_eq!((stretch((2, 2), 5, 5, 3), stretch((2, 2), 5, 5, 6), stretch((1, 1), 9, 0, 3)), ((2, 2), (2, 2), (2, 2)));
        assert_eq!((next_span((2, 2), true, 5), next_span((1, 1), true, 3)), (None, Some((2, 2))));
    }

    #[test]
    fn a_long_list_packs_like_the_plain_rule() {
        // the shortcut over full rows must never change a place
        let v: Vec<Fav> = (0..80u32).map(|i| match i % 7 { 0 => g(i, 16, 16), 3 => g(i, 4, 4), 5 => g(i, 12, 12), _ => a(&i.to_string()) }).collect();
        let (cells, rows) = pack(&v, COLS);
        let mut grid = vec![[false; COLS]; rows];
        for c in &cells {
            let free = |grid: &Vec<[bool; COLS]>, x: usize, y: usize| (y..y + c.h).all(|r| (x..x + c.w).all(|k| r >= rows || !grid[r][k]));
            let first = (0..rows).flat_map(|y| (0..=COLS - c.w).map(move |x| (x, y))).find(|(x, y)| free(&grid, *x, *y)).unwrap();
            assert_eq!(first, (c.col, c.row));
            for r in c.row..c.row + c.h {
                for k in c.col..c.col + c.w {
                    grid[r][k] = true;
                }
            }
        }
    }

    #[test]
    fn best_place_is_the_nearest_one() {
        let v = [a("1"), a("2"), a("3"), a("4"), a("5"), a("6")];
        assert_eq!(best_index(&v, &a("x"), 2.0, 0.0, 5.0, COLS), 2);
        assert_eq!(best_index(&v, &a("x"), 0.0, 1.0, 0.0, COLS), 5);
        assert_eq!(best_index(&v, &a("x"), 1.0, 9.0, 0.0, COLS), 6);
        // places alike: the one nearest to where it was
        let v = [a("1"), g(1, 9, 9), a("2"), a("3")];
        let i = best_index(&v, &g(9, 16, 16), 0.0, 2.0, 4.0, COLS);
        assert_eq!(pack(&{ let mut w = v.to_vec(); w.insert(i, g(9, 16, 16)); w }, COLS).0[i], Cell { col: 0, row: 2, w: 3, h: 3, ..Default::default() });
    }

    #[test]
    fn old_sizes_are_read_right() {
        assert_eq!([1, 4, 6, 9, 12, 16].map(span), [(1, 1), (2, 1), (2, 2), (2, 2), (3, 2), (3, 3)]);
        for z in [0, 2, 5, 17, 99, 100, 110, 114, 120, 129, 144, 151, 255] {
            assert!(is_small(z), "{z}");
        }
        for w in 1..=WIDE {
            for h in 1..=HIGH {
                assert_eq!(span(size_of(w, h)), (w, h));
            }
        }
        assert_eq!((size_of(1, 1), size_of(2, 2), size_of(9, 9)), (1, 122, 143));
        // no size is refused for the number of apps
        let v = tidy(vec![g(1, 9, 7), g(2, 16, 3), g(3, 4, 2), g(4, 6, 1), g(5, 1, 0), a("x"), g(6, 12, 30), g(7, 77, 5)]);
        let sizes: Vec<u8> = v.iter().map(|f| if let Fav::Group(g) = f { g.size } else { 0 }).collect();
        assert_eq!(sizes, [122, 122, 121, 0, 0, 122, 1]);
        assert_eq!(v[3], a("g4-0"));
        assert_eq!([2, 3, 9, 10, 12, 14, 30].map(fit), [1, 122, 122, 122, 122, 122, 122]);
    }

    #[test]
    fn the_places_follow_the_block_and_the_apps() {
        // three apps and the free place: four large ones
        assert_eq!(places(2, 2, 3), (2, 2));
        assert_eq!([places(2, 1, 3), places(1, 2, 3), places(2, 3, 3), places(3, 2, 3)], [(4, 1), (2, 2), (2, 2), (2, 2)]);
        assert_eq!([places(2, 2, 2), places(2, 2, 5), places(2, 2, 8), places(2, 2, 9), places(2, 2, 30)], [(2, 2), (3, 2), (3, 3), (3, 3), (3, 3)]);
        assert_eq!([places(3, 2, 30), places(3, 3, 30), places(4, 3, 30), places(4, 1, 30), places(1, 3, 30)], [(4, 3), (4, 4), (6, 4), (8, 1), (2, 4)]);
        for w in 1..=WIDE {
            for h in 1..=HIGH {
                let most = places(w, h, 99);
                for n in 1..40 {
                    let (c, r) = places(w, h, n);
                    assert!(c <= most.0 && r <= most.1, "{w} {h} {n}");
                    // all of them and the free place, or as many as there can be
                    assert!((w, h) == (1, 1) || c * r > n || (c, r) == most, "{w} {h} {n}");
                    assert!(c * r <= n + 1 || c * r - n - 1 < c.max(r), "a whole empty row: {w} {h} {n} {c} {r}");
                }
            }
        }
    }

    #[test]
    fn a_chosen_size_stays_whatever_comes_in() {
        let v = [g(1, 1, 3), a("x")];
        let of = |v: &[Fav]| { let g = group(v, 1).unwrap(); let (w, h) = span(g.size); (g.size, shown(g, w, h)) };
        for (n, (size, grid, name)) in SIZES.into_iter().enumerate() {
            let w = set_size(&v, 1, n, COLS);
            assert_eq!((of(&w), size_now(group(&w, 1).unwrap())), ((size, grid), n), "{name}");
            let w = add(&add(&w, "a", Some(1)), "b", Some(1));
            assert_eq!(of(&clean(w.clone())), (size, grid), "{name}");
            assert_eq!(of(&remove_app(&w, "a")), (size, grid), "{name}");
            // small again: nothing is left of it
            assert_eq!(group(&set_size(&w, 1, 0, COLS), 1).map(|g| (g.size, g.grid)), Some((1, 0)));
        }
        // sixteen from yesterday are nine now
        let Fav::Group(big) = g(1, 143, 20) else { unreachable!() };
        assert_eq!(of(&clean(vec![Fav::Group(Group { grid: 64, ..big })])), (122, (3, 3)));
        // one from an older version keeps what it shows
        let old = clean(vec![g(1, 122, 5)]);
        assert_eq!(of(&add(&old, "n", Some(1))), (122, (3, 2)));
        // pulled at an edge: the four stay four in a narrow block
        assert_eq!(of(&set_span(&set_size(&v, 1, 3, COLS), 1, (1, 2), false, COLS)), (112, (2, 2)));
    }

    #[test]
    fn compact_groups_stand_half_way() {
        let c = |k| g(k, COMPACT, 4);
        let v = [c(1), c(2), a("x"), a("y"), c(3), a("z")];
        let at: Vec<_> = pack(&v, 5).0.iter().map(|c| c.at()).collect();
        // two in three columns; the apps keep to whole cells; the third comes right below the first
        assert_eq!(at, [(0.0, 0.0, 1.5, 1.5), (1.5, 0.0, 1.5, 1.5), (3.0, 0.0, 1.0, 1.0), (4.0, 0.0, 1.0, 1.0), (3.0, 1.0, 1.5, 1.5), (0.0, 2.0, 1.0, 1.0)]);
        assert_eq!(pack(&v, 5).1, 3);
    }

    #[test]
    fn join_take_out_and_ungroup() {
        let v = vec![a("1"), a("2"), a("3")];
        let v = join(&v, "3", &Onto::App("1".into()), None);
        assert_eq!(v, [Fav::Group(Group { key: 1, name: "Group".into(), size: 1, grid: 0, ids: vec!["1".into(), "3".into()] }), a("2")]);
        let v = join(&v, "2", &Onto::Group(1), Some(1));
        assert_eq!(group(&v, 1).unwrap().ids, ["1", "2", "3"]);
        // onto itself or onto something gone: nothing is lost
        assert_eq!(join(&v, "2", &Onto::App("2".into()), None), v);
        assert_eq!(join(&v, "2", &Onto::Group(77), None), v);
        let w = take_out(&v, "2");
        assert_eq!(at(&w).len(), 2);
        assert_eq!(w[1], a("2"));
        // the last but one leaves: the group is the app again
        let w = take_out(&w, "1");
        assert_eq!(w, [a("3"), a("1"), a("2")]);
        assert_eq!(ungroup(&v, 1), [a("1"), a("2"), a("3")]);
        // from one group into another
        let v = vec![g(1, 1, 2), g(2, 1, 2)];
        let v = join(&v, "g1-0", &Onto::Group(2), None);
        assert_eq!(v[0], a("g1-1"));
        assert_eq!(group(&v, 2).unwrap().ids, ["g2-0", "g2-1", "g1-0"]);
    }

    #[test]
    fn add_remove_rename_place() {
        let v = vec![a("1"), g(4, 1, 2)];
        assert_eq!(next_key(&v), 5);
        assert_eq!(add(&v, "1", None), v);
        assert_eq!(add(&v, "n", None)[2], a("n"));
        assert_eq!(group(&add(&v, "n", Some(4)), 4).unwrap().ids.len(), 3);
        assert_eq!(add(&v, "n", Some(9))[2], a("n"));
        assert_eq!(remove_app(&v, "g4-1"), [a("1"), a("g4-0")]);
        assert_eq!(remove_group(&v, 4), [a("1")]);
        assert_eq!(group(&rename(&v, 4, "  "), 4).unwrap().name, "Group");
        assert_eq!(group(&rename(&v, 4, " ویدیو "), 4).unwrap().name, "ویدیو");
        // out of the group to the front
        assert_eq!(place(&v, &a("g4-0"), 0), [a("g4-0"), a("1"), a("g4-1")]);
        assert_eq!(shift(&v, 1, 0)[1], a("1"));
        let w = vec![g(1, 4, 6)];
        // the stack's place is never taken
        assert_eq!(group(&move_inside(&w, 1, "g1-5", 3, COLS), 1).unwrap().ids[2], "g1-5");
    }

    #[test]
    fn a_group_grows_from_the_edge_that_is_pulled() {
        let v = vec![a("1"), a("2"), a("3"), g(1, 1, 9), a("4")];
        // right edge: it starts at the same column when there is room
        let w = set_span(&v, 1, (2, 2), false, COLS);
        let i = index_of_group(&w, 1).unwrap();
        assert_eq!(pack(&w, COLS).0[i], Cell { col: 3, row: 0, w: 2, h: 2, ..Default::default() });
        // left edge: the right one stays
        let w = set_span(&v, 1, (2, 1), true, COLS);
        let i = index_of_group(&w, 1).unwrap();
        assert_eq!(pack(&w, COLS).0[i].col, 2);
        // three apps are enough for every size, and the smallest is the small group
        let v = [g(1, 1, 3)];
        let w = set_span(&v, 1, (2, 2), false, COLS);
        assert_eq!(group(&w, 1).unwrap().size, 122);
        assert_eq!(set_span(&w, 1, (1, 1), false, COLS), v);
    }

    #[test]
    fn a_small_group_is_big_first_then_wide_or_high() {
        // whichever way a small one is pulled: 2 x 2
        for (dw, dh) in [(1, 0), (0, 1), (1, 1)] {
            assert_eq!(stretch((1, 1), dw, dh, COLS), (2, 2));
        }
        assert_eq!((stretch((1, 1), -1, 0, COLS), stretch((1, 1), 2, 0, COLS)), ((1, 1), (2, 2)));
        // from there each way by itself
        let from = |dw, dh| stretch((2, 2), dw, dh, COLS);
        assert_eq!([from(1, 0), from(0, 1), from(0, -1), from(-1, 0), from(-1, -1), from(9, 9)], [(2, 2), (2, 2), (2, 1), (1, 2), (1, 1), (2, 2)]);
        assert_eq!((stretch((2, 1), -1, 0, COLS), stretch((1, 2), 1, 0, COLS)), ((1, 1), (2, 2)));
        assert_eq!([next_span((1, 1), true, 5), next_span((1, 2), true, 5), next_span((2, 1), false, 5), next_span((1, 1), false, 5)], [Some((2, 2)), Some((2, 2)), Some((1, 1)), None]);
    }

    #[test]
    fn a_broken_list_is_put_right() {
        let v = clean(vec![a("x"), a("x"), Fav::Group(Group { key: 1, name: "A".into(), size: 4, grid: 0, ids: vec!["x".into(), "y".into(), "z".into()] }), g(1, 1, 2), a("")]);
        assert_eq!(v.len(), 3);
        assert_eq!(group(&v, 1).unwrap().ids, ["y", "z"]);
        assert_eq!(group(&v, 1).unwrap().size, 121);
        assert_eq!(group(&v, 2).unwrap().ids.len(), 2);
    }
}
