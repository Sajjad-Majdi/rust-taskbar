//! The favourites' grid as pure functions: where each tile stands, where a dragged one would land, and every change
//! a hand can make to the list. The rules are the design page's (`pack`, `bestIndex`, `canZ`, `tidy`, `setZ`, ...).
//! Every change takes the list and gives a new, tidy one, so the menu can show it and send it as `Act::Favs`.
use super::{Fav, Group};
use std::collections::HashSet;

/// The columns of the page; the menu has more or fewer when Recent beside them gets narrower or wider.
pub const COLS: usize = 5;
/// The sizes of a group, small first.
pub const STEPS: [u8; 6] = [1, 4, 6, 9, 12, 16];

/// The tiles a group of this size covers: columns and rows of the favourites' grid.
pub fn span(size: u8) -> (usize, usize) {
    match size {
        4 => (2, 1),
        6 | 9 => (2, 2),
        12 => (3, 2),
        16 => (3, 3),
        _ => (1, 1),
    }
}

/// The places inside it, closer than the grid: columns and rows.
pub fn dense(size: u8) -> (usize, usize) {
    match size {
        4 => (4, 1),
        6 => (3, 2),
        9 => (3, 3),
        12 => (4, 3),
        16 => (4, 4),
        _ => (1, 1),
    }
}

/// The size that shows most of this many apps, with no more room than they need.
pub fn fit(count: usize) -> u8 {
    STEPS.iter().copied().find(|s| *s as usize >= count && can_size(count, *s)).unwrap_or(if count > 16 { 16 } else { 1 })
}

pub fn span_of(f: &Fav) -> (usize, usize) {
    match f {
        Fav::App(_) => (1, 1),
        Fav::Group(g) => span(g.size),
    }
}

/// Tidy: one free place at most, or the smallest size that holds all of them.
pub fn can_size(count: usize, size: u8) -> bool {
    let Some(i) = STEPS.iter().position(|s| *s == size) else { return false };
    i == 0 || count + 1 >= size as usize || (i > 1 && count > STEPS[i - 1] as usize)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub col: usize,
    pub row: usize,
    pub w: usize,
    pub h: usize,
}

/// The cell of every item, in the order of the list, and the number of rows. The first free place wins, so small
/// tiles always fill the gaps beside big ones.
pub fn pack(favs: &[Fav], cols: usize) -> (Vec<Cell>, usize) {
    pack_spans(favs.iter().map(span_of), cols)
}

fn pack_spans(spans: impl Iterator<Item = (usize, usize)>, cols: usize) -> (Vec<Cell>, usize) {
    let cols = cols.clamp(3, 8);
    // one bit per column
    let mut taken: Vec<u8> = vec![];
    let mut out = vec![];
    let mut rows = 0;
    // rows before this one are full: a long list does not search them again
    let mut first = 0;
    for (w, h) in spans {
        let bits = ((1u16 << w) - 1) as u8;
        let mut r = first;
        let (row, col) = 'find: loop {
            for c in 0..=cols - w {
                if (r..r + h).all(|y| taken.get(y).copied().unwrap_or(0) & (bits << c) == 0) {
                    break 'find (r, c);
                }
            }
            r += 1;
        };
        if taken.len() < row + h {
            taken.resize(row + h, 0);
        }
        for t in &mut taken[row..row + h] {
            *t |= bits << col;
        }
        while taken.get(first).is_some_and(|t| *t as u16 == (1u16 << cols) - 1) {
            first += 1;
        }
        rows = rows.max(row + h);
        out.push(Cell { col, row, w, h });
    }
    (out, rows)
}

/// The place in `favs` (which does not hold `item`) that brings `item` nearest to this column and row. `near`: the
/// place it had, which decides between places alike.
pub fn best_index(favs: &[Fav], item: &Fav, col: f32, row: f32, near: f32, cols: usize) -> usize {
    let mut spans: Vec<(usize, usize)> = favs.iter().map(span_of).collect();
    let me = span_of(item);
    let (mut best, mut least) = (0, f64::MAX);
    for i in 0..=favs.len() {
        spans.insert(i, me);
        let c = pack_spans(spans[..=i].iter().copied(), cols).0[i];
        spans.remove(i);
        let d = (c.col as f64 - col as f64).abs() + (c.row as f64 - row as f64).abs() * 1.3 + (i as f64 - near as f64).abs() * 0.002;
        if d < least {
            least = d;
            best = i;
        }
    }
    best
}

/// A group with one app becomes that app, an empty one goes, and a group shrinks until at most one place is free.
pub fn tidy(favs: Vec<Fav>) -> Vec<Fav> {
    favs.into_iter()
        .filter_map(|f| match f {
            Fav::App(_) => Some(f),
            Fav::Group(mut g) => match g.ids.len() {
                0 => None,
                1 => g.ids.pop().map(Fav::App),
                n => {
                    if !can_size(n, g.size) || !STEPS.contains(&g.size) {
                        g.size = STEPS.iter().rev().copied().find(|s| *s <= g.size && can_size(n, *s)).unwrap_or(1);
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

/// Another size for a group. `left`: pulled by its left edge, so the right edge stays where it is.
pub fn set_size(favs: &[Fav], key: u32, size: u8, left: bool, cols: usize) -> Vec<Fav> {
    let mut v = favs.to_vec();
    let Some(i) = index_of_group(favs, key) else { return v };
    let Fav::Group(g) = &favs[i] else { return v };
    if g.size == size || !can_size(g.ids.len(), size) {
        return v;
    }
    let at = pack(favs, cols).0[i];
    let new = Fav::Group(Group { size, ..g.clone() });
    let w = span(size).0;
    let col = if left { (at.col + at.w).saturating_sub(w) } else { at.col.min(cols.saturating_sub(w)) };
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
                Fav::App(x) => Fav::Group(Group { key, name: "Group".into(), size: 1, ids: vec![x, id.to_string()] }),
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
pub fn move_inside(favs: &[Fav], key: u32, id: &str, at: usize) -> Vec<Fav> {
    favs.iter()
        .map(|f| match f {
            Fav::Group(g) if g.key == key && g.ids.iter().any(|x| x == id) => {
                let mut ids: Vec<String> = g.ids.iter().filter(|x| *x != id).cloned().collect();
                let cap = (g.size as usize).saturating_sub(1);
                let most = if g.ids.len() > g.size as usize { cap.saturating_sub(1) } else { cap };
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
        Fav::Group(Group { key, name: format!("G{key}"), size, ids: (0..n).map(|i| format!("g{key}-{i}")).collect() })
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
        assert_eq!(pack(&v, 6).0[1], Cell { col: 3, row: 0, w: 3, h: 2 });
        assert_eq!(pack(&v, 3).1, 6);
        assert_eq!(pack(&[], COLS), (vec![], 0));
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
        assert_eq!(pack(&{ let mut w = v.to_vec(); w.insert(i, g(9, 16, 16)); w }, COLS).0[i], Cell { col: 0, row: 2, w: 3, h: 3 });
    }

    #[test]
    fn sizes_are_full_and_tidy() {
        assert!(can_size(0, 1) && can_size(3, 4) && !can_size(2, 4) && can_size(5, 6) && !can_size(4, 6) && can_size(7, 9) && !can_size(6, 9) && can_size(40, 9));
        assert!(can_size(10, 12) && !can_size(9, 12) && can_size(13, 16) && !can_size(12, 16) && !can_size(9, 5));
        assert_eq!([2, 3, 4, 5, 7, 9, 10, 12, 14, 30].map(fit), [1, 4, 4, 6, 9, 9, 12, 12, 16, 16]);
        for s in STEPS {
            let (w, h) = dense(s);
            assert_eq!(w * h, s as usize);
        }
        let v = tidy(vec![g(1, 9, 7), g(2, 9, 3), g(3, 4, 2), g(4, 6, 1), g(5, 1, 0), a("x"), g(6, 7, 9)]);
        let sizes: Vec<u8> = v.iter().map(|f| if let Fav::Group(g) = f { g.size } else { 0 }).collect();
        assert_eq!(sizes, [9, 4, 1, 0, 0, 6]);
        assert_eq!(v[3], a("g4-0"));
    }

    #[test]
    fn join_take_out_and_ungroup() {
        let v = vec![a("1"), a("2"), a("3")];
        let v = join(&v, "3", &Onto::App("1".into()), None);
        assert_eq!(v, [Fav::Group(Group { key: 1, name: "Group".into(), size: 1, ids: vec!["1".into(), "3".into()] }), a("2")]);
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
        assert_eq!(group(&move_inside(&w, 1, "g1-5", 3), 1).unwrap().ids[2], "g1-5");
    }

    #[test]
    fn a_group_grows_from_the_edge_that_is_pulled() {
        let v = vec![a("1"), a("2"), a("3"), g(1, 1, 9), a("4")];
        // right edge: it starts at the same column when there is room
        let w = set_size(&v, 1, 9, false, COLS);
        let i = index_of_group(&w, 1).unwrap();
        assert_eq!(pack(&w, COLS).0[i], Cell { col: 3, row: 0, w: 2, h: 2 });
        // left edge: the right one stays
        let w = set_size(&v, 1, 4, true, COLS);
        let i = index_of_group(&w, 1).unwrap();
        assert_eq!(pack(&w, COLS).0[i].col, 2);
        // too few apps for the size: nothing changes
        assert_eq!(set_size(&[g(1, 1, 3)], 1, 9, false, COLS), [g(1, 1, 3)]);
    }

    #[test]
    fn a_broken_list_is_put_right() {
        let v = clean(vec![a("x"), a("x"), Fav::Group(Group { key: 1, name: "A".into(), size: 4, ids: vec!["x".into(), "y".into(), "z".into()] }), g(1, 1, 2), a("")]);
        assert_eq!(v.len(), 3);
        assert_eq!(group(&v, 1).unwrap().ids, ["y", "z"]);
        assert_eq!(group(&v, 1).unwrap().size, 1);
        assert_eq!(group(&v, 2).unwrap().ids.len(), 2);
    }
}
