//! The Start page's home: All apps at one side, the sections beside it.
//!   All apps: an A-Z list with letter headings that scrolls on its own (a heading opens the letter grid; the arrows
//!   beside the title spread the list over the whole page and back).
//!   The other column: Pinned, Frequent, Recently added and the groups, in the user's order. A section may also take
//!   the page's whole width, above both columns.
//! One grid (0.4.20, Sajjad 2026-12-23: «polish کنه، اشکالات ظاهری زیاد داشت»): a group is a band one card high. A
//! folder's card has a title and two rows of live icons and is as many cells wide as it needs; small folders and single
//! apps stand in pairs, one over the other, in half its height. So nothing ever leaves a hole beside it. Folders of the
//! size "Automatic" share the cells their band has left: the one with the most apps out of sight gets the next one.
//! Direct handling, no edit mode needed: a click on a group's title renames it; folders and apps are dragged within
//! a group, between groups, and below the last group (a new group); a card's right edge is pulled wider.
//! Edit mode (the pencil) moves, hides and shows whole sections.
use crate::gfx::*;
use crate::model::*;
use crate::pages::{app_groups, heading, icon_or_letter, installed_ago, plate, Nav};
use crate::theme::Theme;
use crate::ui::*;
use std::collections::HashSet;

/// The All apps column in section hits (SecHead, SecGrip, SecHide).
pub const ALL_SEC: usize = 1000;
pub const LIST_ROW: f32 = 34.0;
pub const LIST_HEAD: f32 = 36.0;
const LET_H: f32 = 26.0;
/// a section's or a group's title band; the room between two of them; between two cards
const HEAD: f32 = 32.0;
const GAP: f32 = 14.0;
const CARD_GAP: f32 = 8.0;
const REC_H: f32 = 50.0;
const EMPTY_H: f32 = 44.0;
/// Recently added shows this many apps (two rows of two)
pub const RECENT_MAX: usize = 4;
/// a folder card's title band, and the room under its last row
const TITLE_H: f32 = 23.0;
const FOOT_H: f32 = 5.0;
/// a name's line under an icon, and its size
const NAME_H: f32 = 19.0;
const NAME_PX: f32 = 13.0;
/// radii: cards and panels, everything inside them
pub const R_CARD: f32 = 14.0;
pub const R_CELL: f32 = 10.0;
const EDIT_PAD: f32 = 8.0;
const GRIP: u32 = 0xE76F;
/// the place a carried item would take (a dashed cell of its size)
const HOLDER: &str = "\u{1}holder";

// ---------------------------------------------------------------------------------------------------------------
// All apps

/// One line of the All apps list: a letter heading or an app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LLine {
    Head(usize),
    App(usize),
}

/// The list's groups as Start shows them: without the apps the user hid, under his own names.
pub fn list_groups(m: &Model) -> Vec<(String, Vec<usize>)> {
    if m.cfg.st.hide.is_empty() && m.cfg.st.alias.is_empty() {
        return app_groups(&m.apps);
    }
    let named: Vec<rtbcore::apps::App> = m.apps.iter().map(|a| rtbcore::apps::App { name: m.cfg.st.alias.get(&a.id).cloned().unwrap_or_else(|| a.name.clone()), ..a.clone() }).collect();
    let mut g = app_groups(&named);
    for x in g.iter_mut() {
        x.1.retain(|&i| !m.cfg.is_away(&m.apps[i].id));
    }
    g.retain(|x| !x.1.is_empty());
    g
}

/// The list laid out in the width `w`: one column with the letters above their apps, or (`wide`) several columns with
/// the letters beside them. Rectangles from the list's top left corner, and the height of all.
pub fn list_lines(groups: &[(String, Vec<usize>)], wide: bool, w: f32, s: f32) -> (Vec<(LLine, R)>, f32) {
    let (mut v, mut y) = (vec![], 0.0);
    let (lh, rh) = ((LET_H * s).round(), (LIST_ROW * s).round());
    if !wide {
        for (gi, (_, ids)) in groups.iter().enumerate() {
            v.push((LLine::Head(gi), R::new(0.0, y, 40.0 * s, lh)));
            y += lh;
            for &a in ids {
                v.push((LLine::App(a), R::new(0.0, y, w, rh)));
                y += rh;
            }
        }
        return (v, y);
    }
    let gut = (40.0 * s).round();
    let n = (((w - gut) / (196.0 * s)).floor() as usize).max(1);
    let cw = ((w - gut) / n as f32).floor();
    for (gi, (_, ids)) in groups.iter().enumerate() {
        v.push((LLine::Head(gi), R::new(0.0, y, 40.0 * s, rh)));
        for (k, &a) in ids.iter().enumerate() {
            v.push((LLine::App(a), R::new(gut + (k % n) as f32 * cw, y + (k / n) as f32 * rh, cw, rh)));
        }
        y += ids.len().div_ceil(n) as f32 * rh + (4.0 * s).round();
    }
    (v, y)
}

/// Scroll offset of letter group `gi` in the All apps list.
pub fn letter_y(m: &Model, gi: usize, s: f32) -> f32 {
    let (lines, _) = list_lines(&list_groups(m), m.all_wide, m.start_cols.0.w, s);
    lines.iter().find_map(|(l, r)| (*l == LLine::Head(gi)).then_some(r.y)).unwrap_or(0.0)
}

// ---------------------------------------------------------------------------------------------------------------
// the grid

/// The sizes of the sections' grid, in pixels: all of them follow from the icon size, density and names chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Met {
    pub cols: usize,
    /// a cell with the gap beside it, the gap
    pub cw: f32,
    pub gap: f32,
    pub icon: f32,
    /// a row of icons inside a card, a card's title band, the card, a single app or small folder (half a card)
    pub row: f32,
    pub title: f32,
    pub card: f32,
    pub unit: f32,
}

pub fn met(m: &Model, w: f32, s: f32) -> Met {
    let st = &m.cfg.st;
    let gap = (CARD_GAP * s).round();
    let icon = (st.icon_px() * s).round();
    let row = icon + ((2.0 * st.air() + if st.names { NAME_H + 3.0 } else { 7.0 }) * s).round();
    let title = (TITLE_H * s).round();
    let mut card = title + 2.0 * row + (FOOT_H * s).round();
    // half a card is a whole number of pixels
    if (card - gap) % 2.0 != 0.0 {
        card += 1.0;
    }
    // Two-row folders share a tighter grid so a small fourth folder can
    // stay beside three two-column ones. Pins keep their own stable pitch.
    let pitch = if m.browse_groups && !m.start_edit && st.names { st.cell_min() - 10.0 } else { st.cell_min() };
    let fit = (((w + gap) / (pitch * s)).floor() as usize).clamp(3, 14);
    let cols = if st.cols == 0 { fit } else { (st.cols as usize).min(((w + gap) / ((st.icon_px() + 12.0) * s)).floor() as usize).max(3) };
    let cw = (w + gap) / cols as f32;
    Met { cols, cw, gap, icon, row, title, card, unit: ((card - gap) / 2.0).round() }
}

/// The same grid in a column `w` wide whose sections stand in boxes while the page is customised: as many cells, a
/// little narrower, so the last one ends inside its box.
fn boxed(me: Met, w: f32, edit_k: f32, s: f32) -> Met {
    let pad = (EDIT_PAD * s * edit_k).round();
    Met { cw: (w - 2.0 * pad + me.gap) / me.cols.max(1) as f32, ..me }
}

/// How much room an item asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Want {
    /// half a card, one cell wide
    Unit,
    /// a card this many cells wide
    Card(usize),
    /// a card as wide as the band has room for: how many apps it holds, and whether its title fits in one cell
    Auto(usize, bool),
}

/// The items of a group in a grid `me.cols` cells wide: their rectangles (from the group's top left corner, without the
/// gaps) and the height of all. Only half-high items: plain rows. Else bands one card high; half-high items stand in
/// pairs, one over the other.
pub fn lay_items(wants: &[Want], me: &Met) -> (Vec<R>, f32) {
    let at = |c: usize, y: f32, w: usize, h: f32| R::new(c as f32 * me.cw, y, w as f32 * me.cw - me.gap, h);
    let units = |w: &Want| matches!(w, Want::Unit) || matches!(w, Want::Auto(n, false) if *n <= 2);
    if wants.iter().all(units) {
        let v = wants.iter().enumerate().map(|(i, _)| at(i % me.cols, (i / me.cols) as f32 * (me.unit + me.gap), 1, me.unit)).collect();
        let rows = wants.len().div_ceil(me.cols).max(1) as f32;
        return (v, rows * (me.unit + me.gap) - me.gap);
    }
    // 1. the bands: every card at its least width
    struct P {
        band: usize,
        col: usize,
        w: usize,
        /// None a card, Some(0) the upper half, Some(1) the lower
        half: Option<usize>,
    }
    let mut ps: Vec<P> = vec![];
    let (mut band, mut col) = (0usize, 0usize);
    let mut open: Option<usize> = None;
    for w in wants {
        if units(w) {
            if let Some(c) = open.take() {
                ps.push(P { band, col: c, w: 1, half: Some(1) });
                continue;
            }
            if col + 1 > me.cols {
                band += 1;
                col = 0;
            }
            ps.push(P { band, col, w: 1, half: Some(0) });
            open = Some(col);
            col += 1;
            continue;
        }
        let n = match w {
            Want::Card(k) => (*k).clamp(1, me.cols),
            Want::Auto(n, _) if *n <= 2 => 1,
            _ => 2.min(me.cols),
        };
        if col + n > me.cols {
            band += 1;
            col = 0;
            open = None;
        }
        ps.push(P { band, col, w: n, half: None });
        col += n;
    }
    // 2. the cells a band has left go to its automatic cards, one by one to the one hiding the most apps
    for b in 0..=band {
        let mut left = me.cols - ps.iter().filter(|p| p.band == b).map(|p| p.col + p.w).max().unwrap_or(0);
        while left > 0 {
            let hidden = |i: usize| match wants[i] {
                Want::Auto(n, _) if n > 2 => n.saturating_sub(ps[i].w * 2),
                _ => 0,
            };
            let Some(i) = (0..ps.len()).filter(|&i| ps[i].band == b && ps[i].half.is_none() && hidden(i) > 0).max_by_key(|&i| (hidden(i), usize::MAX - i)) else { break };
            let c = ps[i].col;
            ps[i].w += 1;
            for p in ps.iter_mut().filter(|p| p.band == b && p.col > c) {
                p.col += 1;
            }
            left -= 1;
        }
    }
    let step = me.card + me.gap;
    let v = ps
        .iter()
        .map(|p| {
            let y = p.band as f32 * step;
            match p.half {
                None => at(p.col, y, p.w, me.card),
                Some(h) => at(p.col, y + h as f32 * (me.unit + me.gap), 1, me.unit),
            }
        })
        .collect();
    (v, (band + 1) as f32 * step - me.gap)
}

/// What the item `x` ("folder:<name>" or an app) asks for.
pub fn want_of(cv: &Canvas, m: &Model, x: &str, me: &Met, s: f32) -> Want {
    let Some(n) = x.strip_prefix(FOLDER) else { return Want::Unit };
    match m.cfg.fsize(n) {
        0 => Want::Unit,
        AUTO => {
            let apps = m.folder_list(n).len();
            Want::Auto(apps, apps <= 2 && cv.measure(n, 12.0 * s, 600) <= me.cw - me.gap - 13.0 * s)
        }
        k => Want::Card(k as usize + 1),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// geometry

/// Where the two columns are (page coordinates) and the grid of the sections' column.
#[derive(Clone, Copy, Debug, Default)]
pub struct Geo {
    /// the All apps panel (its heading included), and its list under the heading
    pub list: R,
    pub body: R,
    pub right: R,
    pub me: Met,
    /// how far the list is spread over the page (0 a column .. 1 the whole page)
    pub wide: f32,
}

/// The columns in the middle part `area`, eased while the All apps column comes, goes, spreads or changes sides.
/// `alone`: no section shows, the list has the page to itself.
pub fn geo(m: &mut Model, area: R, alone: bool, s: f32) -> Geo {
    if m.all_wide && !m.start_edit {
        // A full list has no underlying grid to resize or hit during its fade.
        let h = (LIST_HEAD * s).round();
        return Geo {
            list: area,
            body: R::new(area.x + (6.0 * s).round(), area.y + h, area.w - (12.0 * s).round(), area.h - h),
            right: area,
            wide: 1.0,
            me: met(m, area.w, s),
        };
    }
    let shown = !m.cfg.start_hidden.iter().any(|k| k == SEC_ALL);
    let carried = m.secdrag.clone().filter(|d| d.moved && d.key == SEC_ALL);
    let right_side = match &carried {
        Some(d) => d.to == 1,
        None => m.cfg.start_all_right,
    };
    let ak = m.fx.get("st:all", if shown { 1.0 } else { 0.0 }, 0.26);
    let side = m.fx.get("st:side", if right_side { 1.0 } else { 0.0 }, 0.26);
    let wide = m.fx.get("st:wide", if shown && alone && !m.start_edit { 1.0 } else { 0.0 }, 0.32);
    let gap = (16.0 * s).round();
    let lw_col = (area.w * 0.27).clamp(190.0 * s, 248.0 * s).round();
    let lw = ((lw_col + (area.w - lw_col) * wide) * ak).round();
    // the sections keep their width while the list spreads over them (they slide out, nothing reflows)
    let rw = (area.w - (lw_col + gap) * ak).round();
    let mut lx = area.x + side * (area.w - lw);
    // carried by its handle it follows the pointer; let go, it glides into its side
    match &carried {
        Some(d) => {
            let off = within(d.x - d.grab.0, area.x, area.r() - lw) - lx;
            m.fx.snap("st:lxo", off);
            lx += off;
        }
        None => lx += m.fx.get("st:lxo", 0.0, 0.18),
    }
    let out = wide * (area.w - lw_col) * if m.cfg.start_all_right { -1.0 } else { 1.0 };
    let rx = (area.x + (1.0 - side) * (lw_col + gap) * ak + out).round();
    // the grid is counted with the list shown: no reflow while the column moves
    let me = met(m, rw, s);
    m.cols_now = me.cols;
    let list = R::new(lx.round(), area.y, lw, area.h);
    let lh = (LIST_HEAD * s).round();
    Geo { list, body: R::new(list.x + (6.0 * s).round(), area.y + lh, (lw - (12.0 * s).round()).max(0.0), area.h - lh), right: R::new(rx, area.y, rw, area.h), me, wide }
}

// ---------------------------------------------------------------------------------------------------------------
// keys

/// The arrows on the home view: the nearest thing that way. Up and Down stay in their column; Left and Right also
/// cross to the other column (only to what shows there). `items`: (rect, column) as last drawn; `views`: the
/// visible part of column 0 and of column 1.
pub fn nav_step(items: &[(R, u8)], sel: usize, k: Nav, views: (R, R)) -> usize {
    let Some(&(cur, col)) = items.get(sel) else { return 0 };
    let shows = |r: &R, c: u8| {
        let v = if c == 0 { views.0 } else { views.1 };
        r.cy() >= v.y && r.cy() <= v.b()
    };
    let mut best: Option<(f32, usize)> = None;
    for (i, (r, c)) in items.iter().enumerate() {
        if i == sel {
            continue;
        }
        let (dx, dy) = (r.cx() - cur.cx(), r.cy() - cur.cy());
        let score = match k {
            Nav::Down | Nav::Up => {
                if *c != col || (k == Nav::Down && dy <= 1.0) || (k == Nav::Up && dy >= -1.0) {
                    continue;
                }
                dy.abs() + dx.abs() * 2.0
            }
            Nav::Left | Nav::Right => {
                if (k == Nav::Right && dx <= 1.0) || (k == Nav::Left && dx >= -1.0) || (*c != col && !shows(r, *c)) {
                    continue;
                }
                // the same row first: a tile in another row only when nothing is beside this one
                if *c == col && dy.abs() > cur.h * 0.5 {
                    continue;
                }
                dx.abs() + dy.abs() * 3.0
            }
        };
        if best.is_none_or(|b| score < b.0) {
            best = Some((score, i));
        }
    }
    best.map(|b| b.1).unwrap_or(sel)
}

// ---------------------------------------------------------------------------------------------------------------
// the groups' layout

/// Is a group item on show: an installed app the user did not hide, or a folder that is there?
fn item_shows(m: &Model, have: &HashSet<&str>, item: &str) -> bool {
    match item.strip_prefix(FOLDER) {
        Some(n) => m.cfg.start_folders.iter().any(|f| f.0 == n && f.1.iter().any(|id| have.contains(id.as_str()) && !m.cfg.is_away(id))),
        None => have.contains(item) && !m.cfg.is_away(item),
    }
}

/// One group laid out: its index, the items drawn (with the carried one's place held) and where they lie (from the
/// group's grid), the items with the carried one left out and where they would lie (drops land by these).
struct GLay {
    gi: usize,
    name: String,
    shown: Vec<String>,
    pos: Vec<R>,
    rest: Vec<String>,
    rest_pos: Vec<R>,
    /// top of the group in the block (from the block's top), and its height
    y: f32,
    h: f32,
}

/// The groups laid out, with the carried item's place held where it would land now. Gives the groups, the block's
/// height and the height of the room for a new group (only while something is carried).
fn lay_groups(cv: &Canvas, m: &Model, me: &Met, s: f32) -> (Vec<GLay>, f32, f32) {
    let have: HashSet<&str> = m.apps.iter().map(|a| a.id.as_str()).collect();
    let drag = m.sdrag.as_ref().filter(|d| d.moved);
    let head = (HEAD * s).round();
    let gap = (GAP * s).round();
    let mut out = vec![];
    let mut y = 0.0;
    for (gi, (name, items)) in m.cfg.groups().iter().enumerate() {
        let rest: Vec<String> = items.iter().filter(|x| item_shows(m, &have, x) && drag.is_none_or(|d| d.id != **x)).cloned().collect();
        let mut shown = rest.clone();
        if let Some(d) = drag.filter(|d| d.over.as_deref() == Some(format!("grp:{gi}").as_str())) {
            if let DropAt::Gap { at, .. } = d.at {
                shown.insert(at.min(shown.len()), HOLDER.to_string());
            }
        }
        // a group whose apps are all gone or hidden takes no room
        if shown.is_empty() && drag.is_none() {
            continue;
        }
        let wants = |v: &[String]| -> Vec<Want> { v.iter().map(|x| if x == HOLDER { drag.map(|d| want_of(cv, m, &d.id, me, s)).unwrap_or(Want::Unit) } else { want_of(cv, m, x, me, s) }).collect() };
        let (pos, gh) = lay_items(&wants(&shown), me);
        let (rest_pos, _) = lay_items(&wants(&rest), me);
        let h = head + gh;
        out.push(GLay { gi, name: name.clone(), shown, pos, rest, rest_pos, y, h });
        y += h + gap;
    }
    let total = (y - gap).max(0.0);
    let new_h = if drag.is_some() { (gap + me.unit).round() } else { 0.0 };
    (out, total, new_h)
}

// ---------------------------------------------------------------------------------------------------------------
// drawing: the pieces

/// A folder's or group's own colour.
pub fn colour_of(m: &Model, item: &str) -> Option<C> {
    m.cfg.st.colour.get(item).map(|k| C::hex(COLOURS[(*k as usize).clamp(1, COLOURS.len()) - 1]))
}

/// A raised card: a soft contact shadow, a light surface of the page's own hue (tinted with the folder's colour), a
/// bright upper edge. The pointer lifts it a little, a press sinks it.
pub fn card(cv: &Canvas, t: &Theme, r: R, rad: f32, tint: Option<C>, hot: f32, down: f32, s: f32) {
    let base = if t.dark { t.lift.a(0.045) } else { t.tile.a(0.48) };
    cv.fill_round(r, rad, base);
    if let Some(c) = tint {
        cv.fill_round(r, rad, c.a(0.13));
    }
    cv.fill_round(r, rad, t.hover.a(t.hover.3 * hot));
    cv.fill_round(r, rad, t.press.a(t.press.3 * down));
    if hot > 0.0 {
        cv.stroke_round(r, rad, t.accent.a(0.24 * hot), s);
    }
}

/// The name as it fits into `w`: whole, without its maker, or cut (true: something is missing).
pub fn fit(cv: &Canvas, name: &str, size: f32, weight: u32, w: f32) -> (String, bool) {
    if cv.measure(name, size, weight) <= w {
        return (name.to_string(), false);
    }
    let text = short_name(name).unwrap_or_else(|| name.to_owned());
    if cv.measure(&text, size, weight) <= w {
        return (text, true);
    }
    // The distinguishing part of a family of utilities is often the last
    // word. Preserve it when both ends can be shown together.
    if let Some((first, last)) = text.rsplit_once(' ') {
        let mut prefix = first;
        while prefix.chars().count() >= 3 {
            let candidate = format!("{prefix}… {last}");
            if cv.measure(&candidate, size, weight) <= w {
                return (candidate, true);
            }
            prefix = &prefix[..prefix.char_indices().next_back().unwrap().0];
        }
    }
    (text, true)
}

/// An app's icon with its soft shadow; under it a short bar when a window of it is open, at its corner a dot when it is
/// new and was never opened.
#[allow(clippy::too_many_arguments)]
fn app_icon(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, id: &str, ir: R, marks: bool, s: f32) {
    let key = m.app_key(id);
    let name = m.app_label(id);
    if let Some((b, p)) = icons.shadow(cv, m, &key, ir.w.round() as u32, s) {
        let p = p * ir.w / ir.w.round().max(1.0);
        cv.bitmap(&b, R::new(ir.x - p, ir.y - p + 1.5 * s, ir.w + 2.0 * p, ir.h + 2.0 * p), if t.dark { 0.55 } else { 0.26 });
    }
    icon_or_letter(cv, t, m, icons, &key, &name, ir, s);
    if marks && is_new(m, id) {
        let (cx, cy, r) = (ir.r() - 1.0 * s, ir.y + 1.0 * s, 4.0 * s);
        cv.circle(cx, cy, r + 1.5 * s, t.solid, true, 0.0);
        cv.circle(cx, cy, r, t.accent, true, 0.0);
    }
}

/// The apps with an open window now (a short bar under them).
pub fn running(m: &Model) -> HashSet<String> {
    m.apps
        .iter()
        .filter(|a| {
            let k = a.group_key();
            m.windows.iter().any(|w| w.group == k || (!w.aumid.is_empty() && w.aumid == a.id) || (!a.path.is_empty() && w.exe.eq_ignore_ascii_case(&a.path)))
        })
        .map(|a| a.id.clone())
        .collect()
}

/// Installed in the last week and not opened from Start since.
pub fn is_new(m: &Model, id: &str) -> bool {
    m.new_apps.iter().any(|(x, secs)| x == id && *secs < 7 * 86400) && !m.cfg.st.seen.iter().any(|x| x == id)
}

/// What a frame of the home view collects while it draws.
#[derive(Default)]
pub struct Out {
    pub hits: Vec<(R, Hit)>,
    pub nav: Vec<(R, Hit, u8)>,
    /// names that do not show in full: their thing, the whole name
    pub cut: Vec<(R, Hit, String)>,
    open: HashSet<String>,
}

/// An app in the cell `r`: its icon over its name (or alone). `one`: a single app on the grid (its icon as big as a
/// small folder's square).
#[allow(clippy::too_many_arguments)]
fn app_cell(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, out: &mut Out, r: R, id: &str, hit: Hit, sel: bool, me: &Met, s: f32) {
    plate(cv, t, m, r, hit, sel, R_CELL * s);
    let (hk, pk) = (m.hot(hit), m.down(hit));
    let names = m.cfg.st.names;
    let nh = if names { (NAME_H * s).round() } else { 0.0 };
    let isz = me.icon.min(r.h - nh - 2.0 * s).min(r.w - 2.0 * s).max(1.0).round();
    let top = (r.y + (r.h - isz - nh - if names { 1.0 * s } else { 0.0 }) / 2.0).round();
    let dip = (2.0 * s * pk).round();
    let ir = R::new((r.cx() - isz / 2.0).round(), top - (1.0 * s * hk * (1.0 - pk)).round(), isz, isz).inset(dip, dip);
    app_icon(cv, t, m, icons, id, ir, true, s);
    if out.open.contains(id) {
        let w = (12.0 + 4.0 * hk) * s;
        cv.fill_round(R::new(r.cx() - w / 2.0, r.b() - 3.0 * s, w, 2.0 * s), 1.0 * s, t.accent.a(0.9));
    }
    let label = m.app_label(id);
    if names {
        let (txt, cut) = fit(cv, &label, NAME_PX * s, 400, r.w - 4.0 * s);
        cv.text(&txt, R::new(r.x + 2.0 * s, top + isz + (3.0 * s).round(), r.w - 4.0 * s, nh), NAME_PX * s, 400, Align::Center, t.text);
        if cut {
            out.cut.push((r, hit, label));
        }
    } else {
        out.cut.push((r, hit, label));
    }
}

/// Up to four small icons in the square `r`: four or three in a 2 x 2 grid, two side by side, one alone in the middle.
fn mini_icons(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, r: R, ids: &[String], s: f32) {
    let gap = (3.0 * s).round();
    let n = ids.len().min(4);
    let isz = ((r.w - gap) / 2.0).floor();
    for (k, id) in ids.iter().take(4).enumerate() {
        let ir = match n {
            1 => {
                let one = (r.w * 0.66).round();
                R::new((r.cx() - one / 2.0).round(), (r.cy() - one / 2.0).round(), one, one)
            }
            2 => R::new((r.x + k as f32 * (isz + gap)).round(), (r.cy() - isz / 2.0).round(), isz, isz),
            _ => R::new((r.x + (k % 2) as f32 * (isz + gap)).round(), (r.y + (k / 2) as f32 * (isz + gap)).round(), isz, isz),
        };
        let (key, name) = (m.app_key(id), m.app_label(id));
        icon_or_letter(cv, t, m, icons, &key, &name, ir, s);
    }
}

/// A small folder's square in its half-high cell `r`.
pub(crate) fn small_box(r: R, me: &Met, names: bool, s: f32) -> R {
    let nh = if names { (NAME_H * s).round() } else { 0.0 };
    let bw = (me.icon + 8.0 * s).min(r.h - nh - 3.0 * s).round();
    let top = (r.y + (r.h - bw - nh - if names { 2.0 * s } else { 0.0 }) / 2.0).round();
    R::new((r.cx() - bw / 2.0).round(), top, bw, bw)
}

/// A small folder: a square of glass with four of its apps, its name under it.
#[allow(clippy::too_many_arguments)]
fn folder_small(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, out: &mut Out, r: R, name: &str, apps: &[String], hit: Hit, sel: bool, me: &Met, s: f32) {
    plate(cv, t, m, r, hit, sel, R_CELL * s);
    let (hk, pk) = (m.hot(hit), m.down(hit));
    let names = m.cfg.st.names;
    let b0 = small_box(r, me, names, s);
    let d = (1.5 * s * pk).round();
    let b = R::new(b0.x, b0.y - (1.0 * s * hk * (1.0 - pk)).round(), b0.w, b0.h).inset(d, d);
    let tint = colour_of(m, &format!("{FOLDER}{name}"));
    card(cv, t, b, R_CELL * s, tint, hk, pk, s);
    let pad = (b.w * 0.13).round();
    mini_icons(cv, t, m, icons, b.inset(pad, pad), apps, s);
    if names {
        let (_, cut) = fit(cv, name, NAME_PX * s, 400, r.w - 1.0 * s);
        cv.text(name, R::new(r.x, b0.b() + (2.0 * s).round(), r.w, (NAME_H * s).round()), NAME_PX * s, 400, Align::Center, t.text);
        if cut {
            out.cut.push((r, hit, name.to_string()));
        }
    } else {
        out.cut.push((r, hit, name.to_string()));
    }
}

/// The cells inside a folder's card on `r`: two rows, `n` to a row.
pub(crate) fn card_cells(r: R, n: usize, me: &Met, s: f32) -> Vec<R> {
    let pad = (4.0 * s).round();
    let cw = (r.w - 2.0 * pad) / n as f32;
    (0..2 * n).map(|k| {
        let x0 = (r.x + pad + (k % n) as f32 * cw).round();
        let x1 = (r.x + pad + (k % n + 1) as f32 * cw).round();
        R::new(x0, r.y + me.title + (k / n) as f32 * me.row, x1 - x0, me.row)
    }).collect()
}

/// A folder's card: its name on top, then two rows of its first apps (each starts with one click); when it holds more
/// than fit, the last cell shows the next ones small and how many there are (it opens the folder, as a click on the
/// name does). Its right edge pulls it wider or narrower. Hits inside come before the card's own.
#[allow(clippy::too_many_arguments)]
fn folder_card(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, out: &mut Out, r: R, name: &str, apps: &[String], cells: usize, gi: usize, ii: usize, live: bool, me: &Met, s: f32) {
    let hit = Hit::GItem(gi, ii);
    let (hk, pk) = (m.hot(hit), m.down(hit));
    let tint = colour_of(m, &format!("{FOLDER}{name}"));
    card(cv, t, r, R_CARD * s, tint, hk, pk, s);
    let tw = r.w - 13.0 * s;
    let ts = 12.0 * s;
    let tc = match tint {
        Some(c) => t.text.mix(c, if t.dark { 0.30 } else { 0.45 }),
        None => t.text,
    };
    cv.text(name, R::new(r.x + 10.0 * s, r.y + (3.0 * s).round(), tw, me.title - (3.0 * s).round()), ts, 600, Align::Left, tc);
    if cv.measure(name, ts, 600) > tw {
        out.cut.push((r, hit, name.to_string()));
    }
    // the pull handle at the right edge
    let eh = Hit::GEdge(gi, ii);
    let pulled = m.fsz.as_ref().is_some_and(|f| f.0 == name);
    let ek = m.hot(eh).max(if pulled { 1.0 } else { 0.0 });
    if ek > 0.001 {
        let h = (22.0 + 10.0 * ek) * s;
        cv.fill_round(R::new(r.r() - 4.5 * s, r.cy() - h / 2.0, 3.0 * s, h), 1.5 * s, t.accent.a(ek));
    }
    if live {
        out.hits.push((R::new(r.r() - 6.0 * s, r.y + 8.0 * s, 10.0 * s, r.h - 16.0 * s), eh));
    }
    let direct = if apps.len() > 2 * cells { 2 * cells - 1 } else { 2 * cells };
    let clip = cv.clip_round(r, R_CARD * s);
    for (k, c) in card_cells(r, cells, me, s).into_iter().enumerate() {
        let sel = live && m.sel_on && out.nav.len() == m.sel;
        if k < direct {
            let Some(id) = apps.get(k) else { continue };
            let sh = Hit::GSub(gi, ii, k);
            app_cell(cv, t, m, icons, out, c.inset(1.0 * s, 1.0 * s).snap(), id, sh, sel, me, s);
            if live {
                out.hits.push((c, sh));
                out.nav.push((c, sh, 1));
            }
        } else {
            let mh = Hit::GMore(gi, ii);
            let cr = c.inset(1.0 * s, 1.0 * s).snap();
            plate(cv, t, m, cr, mh, sel, R_CELL * s);
            let names = m.cfg.st.names;
            let nh = if names { (NAME_H * s).round() } else { 0.0 };
            let isz = me.icon.min(cr.h - nh - 2.0 * s);
            let top = (cr.y + (cr.h - isz - nh - if names { 1.0 * s } else { 0.0 }) / 2.0).round();
            let b = R::new((cr.cx() - isz / 2.0).round(), top, isz, isz);
            let rest: Vec<String> = apps.iter().skip(direct).cloned().collect();
            mini_icons(cv, t, m, icons, b.inset((1.0 * s).round(), (1.0 * s).round()), &rest, s);
            if names {
                cv.text(&format!("+{}", rest.len()), R::new(cr.x, top + isz + (1.0 * s).round(), cr.w, nh), NAME_PX * s, 600, Align::Center, t.text2);
            }
            if live {
                out.hits.push((c, mh));
                out.nav.push((c, mh, 1));
            }
        }
    }
    if clip {
        cv.pop_layer();
    }
    if live {
        out.hits.push((r, hit));
    }
}

/// A name being typed over: the box with its focus ring, as wide as its text.
#[allow(clippy::too_many_arguments)]
pub fn name_box(cv: &Canvas, t: &Theme, m: &mut Model, r: R, size: f32, s: f32) {
    let ptr = m.fptr.take();
    let caret = m.caret_k();
    cv.fill_round(r, R_CELL.min(r.h / s * 0.32) * s, t.field);
    cv.stroke_round(r.inset(-1.0 * s, -1.0 * s), (R_CELL.min(r.h / s * 0.32) + 1.0) * s, t.accent.a(0.22), 2.0 * s);
    cv.stroke_round(r, R_CELL.min(r.h / s * 0.32) * s, t.accent.a(0.8), 1.0_f32.max(s.floor()));
    if let Some(f) = m.renaming.as_mut() {
        let view = R::new(r.x + 8.0 * s, r.y, r.w - 16.0 * s, r.h);
        crate::ui::field_body(cv, t, f, ptr, view, size, 600, t.text, false, true, caret, s);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// drawing: the page

/// One section, laid out (content coordinates: 0 = its column's top, not scrolled).
#[derive(Clone, Debug)]
struct Lay {
    key: String,
    ids: Vec<String>,
    y: f32,
    h: f32,
    head: f32,
    body: f32,
    pad: f32,
}

/// Frequent's apps now: the most used ones, each in the place it has (it changes only while the page is closed).
pub fn frequent(m: &mut Model, n: usize) -> Vec<String> {
    let have: HashSet<String> = m.apps.iter().map(|a| a.id.clone()).collect();
    let score = crate::usage::scores();
    let pins_visible = !m.cfg.start_hidden.iter().any(|k| k == SEC_FAVS);
    let top = crate::usage::top(&score, |k| have.contains(k) && !m.cfg.is_away(k)
        && !(pins_visible && m.cfg.st.favs.iter().any(|x| x == k)), n);
    let v = settle(&m.cfg.st.slots, &top, n);
    if v != m.cfg.st.slots {
        m.cfg.st.slots = v.clone();
    }
    v
}

/// Navigation stays in one place while the content scrolls. Keep its entries
/// after the apps in keyboard order so the first arrow still selects a pin.
fn tabs(cv: &Canvas, t: &Theme, m: &mut Model, area: R, out: &mut Out, s: f32) {
    let active = if m.all_wide { 2 } else if m.browse_groups { 1 } else { 0 };
    let mut x = area.x;
    for (i, label, icon) in [(0, "Home", 0xE80F), (1, "Groups", 0xE8B7), (2, "All apps", 0xE8A9)] {
        if i == 1 && m.cfg.start_hidden.iter().any(|k| k == SEC_PINNED) {
            continue;
        }
        let hit = Hit::StartTab(i);
        let w = (cv.measure(label, 14.0 * s, 600) + 48.0 * s).round();
        let r = R::new(x, area.y, w, (36.0 * s).round());
        let on = m.fx.get(&format!("st:tab:{i}"), if i == active { 1.0 } else { 0.0 }, 0.16);
        let ink = t.text2.mix(t.text, on.max(m.hot(hit)));
        plate(cv, t, m, r, hit, m.sel_on && m.sel == out.nav.len(), 9.0 * s);
        cv.glyph(icon, R::new(x + 10.0 * s, r.y, 16.0 * s, r.h), 14.0 * s, ink.mix(t.accent, on));
        cv.text(label, R::new(x + 34.0 * s, r.y, w - 34.0 * s, r.h), 14.0 * s, 600, Align::Left, ink);
        if on > 0.001 {
            let line = (w - 20.0 * s) * on;
            cv.fill_round(R::new(r.cx() - line * 0.5, r.b(), line, 3.0 * s).snap(), 1.5 * s, t.accent.a(on));
        }
        out.hits.push((r, hit));
        out.nav.push((r, hit, 5));
        x += w + 8.0 * s;
    }
}

/// The home view in the middle part `area`. Gives its hits and where the selection is.
pub fn draw_home(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, area: R, s: f32) -> (Vec<(R, Hit)>, Option<R>) {
    let edit_k = m.fx.get("st:edit", if m.start_edit { 1.0 } else { 0.0 }, 0.2);
    let mut out = Out { open: running(m), ..Default::default() };
    let frame = area;
    let tab_h = if m.start_edit { 0.0 } else { (48.0 * s).round() };
    let area = R::new(area.x, area.y + tab_h, area.w, (area.h - tab_h).max(0.0));
    let mut shown = m.cfg.start_shown();
    if !m.start_edit {
        if !shown.iter().any(|k| k == SEC_PINNED) {
            m.browse_groups = false;
        }
        shown.retain(|k| !m.all_wide && (k == SEC_PINNED) == m.browse_groups);
    }
    let appear = m.fx.get("st:appear", 1.0, 0.16);
    let transition = appear < 0.999 && cv.push_opacity(area, 0.35 + 0.65 * appear);
    // a section takes the whole width, above the columns: as set, or while it is carried up there
    let carried = m.secdrag.clone().filter(|d| d.moved && d.key != SEC_ALL);
    let is_wide = |m: &Model, k: &str| match &carried {
        Some(d) if d.key == k => d.wide,
        _ => m.cfg.st.wide.iter().any(|x| x == k),
    };
    let (mut top, mut col): (Vec<String>, Vec<String>) = shown.into_iter().partition(|k| {
        is_wide(m, k) && (m.start_edit || (!m.all_wide && k != SEC_PINNED && !m.cfg.start_hidden.iter().any(|x| x == SEC_ALL)))
    });
    m.start_secs.clear();
    m.start_grps.clear();
    m.new_group_r = None;
    // 1. the sections over the whole width
    let mut gt = Geo { right: area, me: boxed(met(m, area.w, s), area.w, edit_k, s), ..Default::default() };
    let (top_glays, top_gh, top_nh) = if top.iter().any(|k| k == SEC_PINNED) { lay_groups(cv, m, &gt.me, s) } else { (vec![], 0.0, 0.0) };
    let mut lays = lay_sections(cv, m, &top, &gt.me, edit_k, &top_glays, top_gh + top_nh, s);
    let mut band: f32 = lays.iter().map(|l| l.h + (GAP * s).round()).sum();
    if band > area.h * 0.6 && !m.start_edit {
        // A tall fixed section would clip its last row. Let it scroll instead.
        top.append(&mut col);
        col = top;
        lays.clear();
        band = 0.0;
    }
    band = band.min(area.h * 0.6);
    let band = if m.all_wide { 0.0 } else { m.fx.get("st:band", band, 0.24).round() };
    gt.right = R::new(area.x, area.y, area.w, band);
    let below = R::new(area.x, area.y + band, area.w, area.h - band);
    // 2. the two columns under them
    let alone = col.iter().all(|k| !section_has(m, k)) && m.cfg.start_hidden.iter().all(|k| k != SEC_ALL);
    let g = geo(m, below, alone, s);
    let g = Geo { me: boxed(g.me, g.right.w, edit_k, s), ..g };
    let fold_k = m.fx.get("fp:k", if m.open_folder.is_some() { 1.0 } else { 0.0 }, 0.26);
    // a folder open over it: the page steps back
    let dim = if fold_k > 0.001 { cv.push_opacity(area.inset(-20.0 * s, -20.0 * s), 1.0 - 0.80 * fold_k) } else { false };
    if g.wide < 0.999 {
        let k = 1.0 - g.wide;
        let fade = g.wide > 0.001 && cv.push_opacity(area, k * k);
        cv.clip(R::new(area.x, below.y, area.w, below.h));
        draw_right(cv, t, m, icons, &g, &col, edit_k, &mut out, s);
        cv.unclip();
        if fade {
            cv.pop_layer();
            out.hits.clear();
            out.nav.clear();
        }
    } else {
        m.sec_target = 0.0;
    }
    if g.list.w > 1.0 {
        draw_list(cv, t, m, icons, &g, edit_k, &mut out, s);
    }
    if !lays.is_empty() {
        let mut y = 0.0;
        cv.clip(R::new(area.x - 4.0 * s, area.y - 2.0 * s, area.w + 8.0 * s, band + 2.0 * s));
        for mut l in lays {
            l.y = y;
            y += l.h + (GAP * s).round();
            let si = m.start_secs.len();
            if carried.as_ref().is_some_and(|d| d.key == l.key) {
                holder(cv, t, R::new(area.x, area.y + l.y, area.w, l.h), 1.0, s);
                m.start_secs.push(SecDrawn { key: l.key.clone(), ids: l.ids.clone(), r: R::new(area.x, area.y + l.y, area.w, l.h), grid: None });
                continue;
            }
            draw_section(cv, t, m, icons, &gt, &l, si, area.y + l.y, edit_k, false, &top_glays, &mut out, s);
        }
        cv.unclip();
    }
    // 3. a carried section, over everything
    if let Some(d) = &carried {
        let (me, w) = if d.wide { (gt.me, area.w) } else { (g.me, g.right.w) };
        let glays = lay_groups(cv, m, &me, s);
        let l = lay_sections(cv, m, &[d.key.clone()], &me, 1.0, &glays.0, glays.1, s);
        if let Some(l) = l.into_iter().next() {
            let mut gg = Geo { me, ..g };
            gg.right = R::new((d.x - d.grab.0.min(w * 0.5)).clamp(area.x, (area.r() - w).max(area.x)), area.y, w, area.h);
            let y = (d.y - d.grab.1).max(area.y - 10.0 * s);
            let n = m.start_secs.len();
            cv.clip(R::new(area.x - 12.0 * s, area.y - 12.0 * s, area.w + 24.0 * s, area.h + 12.0 * s));
            draw_section(cv, t, m, icons, &gg, &l, n, y, 1.0, true, &glays.0, &mut Out { open: out.open.clone(), ..Default::default() }, s);
            cv.unclip();
        }
    }
    if dim {
        cv.pop_layer();
    }
    if !m.start_edit && !m.all_wide && out.nav.is_empty() && g.wide < 0.001 && !m.browse_groups {
        cv.text("Right-click an app in All apps to pin it here", g.right, 14.0 * s, 400, Align::Center, t.text2);
    }
    if transition {
        cv.pop_layer();
    }
    if !m.start_edit && m.open_folder.is_none() {
        tabs(cv, t, m, frame, &mut out, s);
    }
    m.start_cols = (g.body, g.right);
    m.start_top = below.y;
    // Alt held: the first nine apps show their number
    let ak = m.fx.get("st:alt", if m.alt_on { 1.0 } else { 0.0 }, 0.14);
    if ak > 0.001 && m.open_folder.is_none() {
        for (i, r) in alt_apps(m, &out.nav).into_iter().enumerate() {
            let q = R::new(r.x + 2.0 * s, r.y + (4.0 - 3.0 * ak) * s, 18.0 * s, 18.0 * s).snap();
            cv.shadow(q, 9.0 * s, 1.0 * s, 3.0 * s, 0.4 * ak);
            cv.fill_round(q, 6.0 * s, t.accent.a(ak));
            cv.text(&(i + 1).to_string(), q, 11.0 * s, 700, Align::Center, t.on_accent.a(ak));
        }
    }
    let mut hits = vec![];
    let mut nav = std::mem::take(&mut out.nav);
    if fold_k > 0.001 {
        let mut fo = Out { open: std::mem::take(&mut out.open), ..Default::default() };
        draw_folder(cv, t, m, icons, area, &g.me, fold_k, &mut fo, s);
        if m.open_folder.is_some() {
            hits.extend(fo.hits);
            nav = fo.nav;
            out.cut = fo.cut;
        }
    }
    if m.open_folder.is_none() {
        hits.extend(std::mem::take(&mut out.hits));
    }
    full_name(cv, t, m, &out.cut, area, s);
    let sel = nav.get(m.sel).filter(|_| m.sel_on).map(|x| x.0).filter(|r| {
        let v = match nav[m.sel].2 {
            0 => g.body,
            2 => m.fold_r,
            3 | 5 => frame,
            _ => g.right,
        };
        r.y >= v.y - 1.0 && r.b() <= v.b() + 1.0
    });
    m.start_nav = nav;
    (hits, sel)
}

/// The first nine apps the page shows beside All apps (Alt + 1 to 9 open them): their rectangles.
fn alt_apps(m: &Model, nav: &[(R, Hit, u8)]) -> Vec<R> {
    alt_order(m, nav).into_iter().map(|i| nav[i].0).collect()
}
pub fn alt_order(m: &Model, nav: &[(R, Hit, u8)]) -> Vec<usize> {
    let mut v: Vec<usize> = (0..nav.len()).filter(|&i| nav[i].2 != 0 && hit_app(m, nav[i].1).is_some()).collect();
    if v.is_empty() {
        v = (0..nav.len()).filter(|&i| hit_app(m, nav[i].1).is_some()).collect();
    }
    v.sort_by_key(|&i| (nav[i].0.y as i32, nav[i].0.x as i32));
    v.truncate(9);
    v
}

/// The app a hit stands for.
pub fn hit_app(m: &Model, h: Hit) -> Option<String> {
    let item = |gi: usize, ii: usize| m.start_grps.iter().find(|x| x.gi == gi).and_then(|x| x.items.get(ii)).cloned();
    match h {
        Hit::Tile(si, i) => m.start_secs.get(si)?.ids.get(i).cloned(),
        Hit::AllApp(ai) => m.apps.get(ai).map(|a| a.id.clone()),
        Hit::GItem(gi, ii) => item(gi, ii).filter(|x| !x.starts_with(FOLDER)),
        Hit::GSub(gi, ii, k) => m.folder_list(item(gi, ii)?.strip_prefix(FOLDER)?).get(k).cloned(),
        Hit::FApp(i) => m.folder_list(m.open_folder.as_deref()?).get(i).cloned(),
        _ => None,
    }
}

/// The whole name of the thing under the pointer when its cell cuts it: a small label over it, after a moment.
fn full_name(cv: &Canvas, t: &Theme, m: &mut Model, cut: &[(R, Hit, String)], area: R, s: f32) {
    let at = m.hover.filter(|_| m.ctx.is_none() && m.sdrag.is_none() && m.pressed.is_none()).and_then(|h| cut.iter().find(|x| x.1 == h)).cloned();
    if m.tip_for.as_ref().map(|x| &x.1) != at.as_ref().map(|x| &x.2) {
        if let Some(x) = &at {
            // from name to name it moves at once; the first one waits
            let warm = m.fx.peek("fn:k") > 0.5;
            m.tip_for = Some((x.0, x.2.clone()));
            if !warm {
                m.fx.snap("fn:w", 0.0);
                m.fx.snap("fn:k", 0.0);
            }
        }
    }
    let wait = m.fx.get("fn:w", if at.is_some() { 1.0 } else { 0.0 }, if at.is_some() { 0.6 } else { 0.01 });
    let k = m.fx.get("fn:k", if at.is_some() && wait > 0.985 { 1.0 } else { 0.0 }, 0.16);
    if at.is_none() && k < 0.004 {
        m.tip_for = None;
    }
    let Some((r, name)) = m.tip_for.clone().filter(|_| k > 0.004) else { return };
    let size = 12.0 * s;
    let w = (cv.measure(&name, size, 500) + 20.0 * s).min(area.w - 16.0 * s).round();
    let h = (26.0 * s).round();
    let x = within(r.cx() - w / 2.0, area.x + 4.0 * s, area.r() - w - 4.0 * s);
    let y = if r.b() + 4.0 * s + h < area.b() { r.b() + 2.0 * s } else { r.y - h - 2.0 * s };
    let b = R::new(x, y + (1.0 - k) * 5.0 * s, w, h).snap();
    cv.shadow(b, 8.0 * s, 2.0 * s, 8.0 * s, t.shadow * 0.8 * k);
    cv.fill_round(b, 8.0 * s, t.solid.mix(t.lift, 0.10).a(k));
    cv.stroke_round(b, 8.0 * s, t.tile_border.a(t.tile_border.3 * k), 1.0);
    cv.text(&name, b.inset(8.0 * s, 0.0), size, 500, Align::Center, t.text.a(k));
}

/// Has the section anything to show?
fn section_has(m: &Model, key: &str) -> bool {
    match key {
        SEC_FAVS => m.cfg.st.favs.iter().any(|id| m.apps.iter().any(|a| a.id == *id)),
        SEC_FREQ => !crate::usage::scores().is_empty(),
        SEC_FILES => !m.recent.is_empty(),
        SEC_RECENT => m.new_apps.iter().any(|x| !m.cfg.is_away(&x.0)),
        _ => !m.cfg.groups().is_empty(),
    }
}

/// The sizes of the sections `keys` in a column with the grid `me` (y is not set yet). An empty one shows only in edit
/// mode, as an outline.
#[allow(clippy::too_many_arguments)]
fn lay_sections(cv: &Canvas, m: &mut Model, keys: &[String], me: &Met, edit_k: f32, glays: &[GLay], groups_h: f32, s: f32) -> Vec<Lay> {
    let _ = cv;
    let head = (HEAD * s).round();
    let have: HashSet<String> = m.apps.iter().map(|a| a.id.clone()).collect();
    let mut out = vec![];
    for key in keys {
        let pad = (EDIT_PAD * s * edit_k).round();
        let (ids, hd, body): (Vec<String>, f32, f32) = match key.as_str() {
            SEC_FAVS | SEC_FREQ => {
                let ids = if key == SEC_FREQ { frequent(m, me.cols) } else { m.cfg.st.favs.iter().filter(|x| have.contains(*x)).cloned().collect() };
                let rows = ids.len().div_ceil(me.cols) as f32;
                let body = if ids.is_empty() {
                    (EMPTY_H * s).round()
                } else if key == SEC_FREQ && ids.len() <= recent_cols(me) && m.cfg.st.names {
                    (REC_H * s).round()
                } else {
                    rows * (me.unit + me.gap) - me.gap
                };
                (ids, head, body)
            }
            SEC_RECENT | SEC_FILES => {
                let ids: Vec<String> = if key == SEC_FILES {
                    m.recent.iter().take(RECENT_MAX).map(|x| x.lnk.clone()).collect()
                } else {
                    m.new_apps.iter().filter(|(id, age)| *age < 7 * 86400 && have.contains(id) && !m.cfg.is_away(id)
                        && (!m.cfg.st.favs.contains(id) || m.cfg.start_hidden.iter().any(|k| k == SEC_FAVS)))
                        .map(|x| x.0.clone()).take(RECENT_MAX).collect()
                };
                let rows = ids.len().div_ceil(recent_cols(me)) as f32;
                let body = if ids.is_empty() { (EMPTY_H * s).round() } else { rows * (REC_H * s).round() };
                (ids, head, body)
            }
            _ => {
                let h = if glays.is_empty() && groups_h == 0.0 { let (_, h, n) = lay_groups(cv, m, me, s); h + n } else { groups_h };
                (vec![], (head * edit_k).round(), h)
            }
        };
        if ids.is_empty() && key != SEC_PINNED && !m.start_edit {
            continue;
        }
        out.push(Lay { key: key.clone(), ids, y: 0.0, h: hd + body + 2.0 * pad, head: hd, body, pad });
    }
    out
}

/// Recently added: rows of this many apps.
fn recent_cols(me: &Met) -> usize {
    if me.cols >= 11 { 4 } else { 2 }
}

/// The dashed place something carried would take.
fn holder(cv: &Canvas, t: &Theme, r: R, k: f32, s: f32) {
    let r = r.inset(1.0 * s, 1.0 * s).snap();
    cv.fill_round(r, R_CARD * s, t.accent.a(0.08 * k));
    cv.stroke_round_dots(r, R_CARD * s, t.accent.a(0.7 * k), 1.4 * s);
}

/// A thin scroll mark in the strip `r` (it answers to the pointer near it).
pub fn scroll_mark(cv: &Canvas, t: &Theme, m: &mut Model, key: &str, r: R, total: f32, scroll: f32, moving: bool, s: f32) {
    if total <= r.h + 1.0 {
        return;
    }
    let k = m.fx.get(&format!("sm:{key}"), if moving { 1.0 } else { 0.0 }, if moving { 0.12 } else { 0.7 });
    let th = (r.h * r.h / total).max(28.0 * s);
    let y = r.y + (r.h - th) * (scroll / (total - r.h)).clamp(0.0, 1.0);
    let w = (2.5 + 1.0 * k) * s;
    cv.fill_round(R::new(r.r() - w, y, w, th), w / 2.0, t.text3.a(0.30 + 0.40 * k));
}

#[allow(clippy::too_many_arguments)]
fn draw_right(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, keys: &[String], edit_k: f32, out: &mut Out, s: f32) {
    let col = g.right;
    let gap = (GAP * s).round();
    let (glays, groups_h, new_h) = if keys.iter().any(|k| k == SEC_PINNED) {
        lay_groups(cv, m, &g.me, s)
    } else { (vec![], 0.0, 0.0) };
    let mut lays = lay_sections(cv, m, keys, &g.me, edit_k, &glays, groups_h + new_h, s);
    // hidden sections wait at the top in edit mode (shown again with a click)
    let hidden = m.cfg.start_hidden.clone();
    let mut row_w = 0.0;
    let mut rows = 1;
    for key in &hidden {
        let w = (cv.measure(&sec_title(key), 12.5 * s, 500) + 40.0 * s).round();
        if row_w > 0.0 && row_w + w > col.w {
            rows += 1;
            row_w = 0.0;
        }
        row_w += w + 8.0 * s;
    }
    let hid_h = if hidden.is_empty() { 0.0 } else { ((HEAD + 2.0 + rows as f32 * 36.0) * s * edit_k).round() };
    let lead = if hid_h > 0.0 { (hid_h + gap * edit_k).round() } else { 0.0 };
    // a section carried by its handle: the others open a gap where it would land
    let carried = m.secdrag.clone().filter(|d| d.moved && d.key != SEC_ALL && !d.wide);
    let ci = carried.as_ref().and_then(|d| lays.iter().position(|l| l.key == d.key));
    if let (Some(d), Some(ci)) = (&carried, ci) {
        let ch = lays[ci].h;
        let centre = d.y - d.grab.1 - col.y + m.sec_scroll + ch.min(120.0 * s) / 2.0;
        let (mut y, mut to) = (lead, 0);
        for (i, l) in lays.iter().enumerate() {
            if i == ci {
                continue;
            }
            if y + l.h / 2.0 < centre {
                to += 1;
            }
            y += l.h + gap;
        }
        if let Some(sd) = m.secdrag.as_mut() {
            sd.to = to;
        }
        let l = lays.remove(ci);
        lays.insert(to.min(lays.len()), l);
    }
    let mut y = lead;
    for l in lays.iter_mut() {
        l.y = y;
        y += l.h + gap;
    }
    let total = (y - gap).max(0.0);
    let max = (total - col.h).max(0.0);
    // at the end of the column while something is carried: it slides on to show the room for a new group
    if new_h > 0.0 && m.sec_target >= (max - new_h).max(0.0) - 1.0 {
        m.sec_target = max;
    }
    m.sec_target = m.sec_target.clamp(0.0, max);
    m.sec_scroll = m.sec_scroll.clamp(0.0, max);
    let scroll = m.sec_scroll.round();
    for l in lays.iter_mut() {
        l.y = m.fx.get(&format!("sy:{}", l.key), l.y, 0.18).round();
    }
    let view = R::new(col.x - 8.0 * s, col.y, col.w + 10.0 * s, col.h);
    let fade = cv.push_fade(view, (scroll.min(14.0 * s)).max(0.0), (max - scroll).min(26.0 * s).max(0.0));
    for l in &lays {
        let si = m.start_secs.len();
        let sy = col.y + l.y - scroll;
        if carried.as_ref().is_some_and(|d| d.key == l.key) {
            holder(cv, t, R::new(col.x, sy, col.w, l.h), 1.0, s);
            m.start_secs.push(SecDrawn { key: l.key.clone(), ids: l.ids.clone(), r: R::new(col.x, sy, col.w, l.h), grid: None });
            continue;
        }
        draw_section(cv, t, m, icons, g, l, si, sy, edit_k, false, &glays, out, s);
    }
    if hid_h > 0.0 {
        let hy = col.y - scroll;
        let layer = edit_k < 0.999 && cv.push_opacity(R::new(col.x, hy, col.w, hid_h), edit_k);
        heading(cv, t, R::new(col.x + 2.0 * s, hy, col.w, (HEAD * s).round()), "Hidden", s);
        let mut x = col.x;
        let mut y = hy + (HEAD * s).round();
        let ph = (30.0 * s).round();
        for (k, key) in hidden.iter().enumerate() {
            let label = sec_title(key);
            let w = (cv.measure(&label, 12.5 * s, 500) + 40.0 * s).round();
            if x > col.x && x + w > col.r() {
                x = col.x;
                y += ph + 6.0 * s;
            }
            let r = R::new(x, y, w, ph).snap();
            let hk = m.hot(Hit::SecShow(k));
            cv.fill_round(r, r.h / 2.0, t.tile);
            cv.stroke_round_dots(r, r.h / 2.0, t.text3.a(0.7), 1.2 * s);
            cv.fill_round(r, r.h / 2.0, t.hover.a(t.hover.3 * hk));
            cv.glyph(g::ADD, R::new(r.x + 9.0 * s, r.y, 14.0 * s, r.h), 10.0 * s, t.accent);
            cv.text(&label, R::new(r.x + 27.0 * s, r.y, r.w - 32.0 * s, r.h), 12.5 * s, 500, Align::Left, t.text2.mix(t.text, hk));
            if edit_k > 0.5 && r.y >= col.y && r.b() <= col.b() {
                out.hits.push((r, Hit::SecShow(k)));
            }
            x += w + 8.0 * s;
        }
        if layer {
            cv.pop_layer();
        }
    }
    if fade {
        cv.pop_layer();
    }
    // what lies outside the column cannot be clicked
    let sc = (m.sec_target - m.sec_scroll).abs() > 0.5 || m.hover.is_some() && m.fx.peek("sm:hot") > 0.5;
    scroll_mark(cv, t, m, "sec", R::new(col.x, col.y + 2.0 * s, col.w + 8.0 * s, col.h - 4.0 * s), total, scroll, sc, s);
}

/// One section at screen y `sy`: its heading (a handle and a hide button in edit mode), then its apps or the groups.
/// `lifted`: carried by its handle (drawn over the others, no hits).
#[allow(clippy::too_many_arguments)]
fn draw_section(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, l: &Lay, si: usize, sy: f32, edit_k: f32, lifted: bool, glays: &[GLay], out: &mut Out, s: f32) {
    let col = g.right;
    let me = g.me;
    let grid_w = me.cw * me.cols as f32 - me.gap;
    let box_r = R::new(col.x - 0.0, sy, (grid_w + 2.0 * l.pad).min(col.w), l.h);
    let visible = box_r.b() >= col.y - 40.0 * s && box_r.y <= col.b();
    let key = l.key.clone();
    let ek = if lifted { 1.0 } else { edit_k };
    if lifted {
        cv.shadow(box_r, R_CARD * s, 6.0 * s, 18.0 * s, 0.3);
        cv.fill_round(box_r, R_CARD * s, t.solid.mix(t.accent, 0.12).a(0.96));
        cv.stroke_round(box_r, R_CARD * s, t.accent.a(0.6), 1.0);
    } else if edit_k > 0.001 && visible {
        cv.fill_round(box_r, R_CARD * s, t.tile.a(t.tile.3 * 0.7 * edit_k));
        cv.stroke_round(box_r.inset(0.5, 0.5), R_CARD * s, t.tile_border.a(t.tile_border.3 * edit_k), 1.0);
    }
    let x0 = col.x + l.pad;
    let hr = R::new(x0, sy + l.pad, grid_w, l.head);
    let mut sec_hits: Vec<(R, Hit)> = vec![];
    if visible && l.head > 0.5 {
        let layer = key == SEC_PINNED && ek < 0.999 && cv.push_opacity(hr, ek);
        if ek > 0.001 {
            let gr = R::new(hr.x - 2.0 * s, hr.y, 24.0 * s, hr.h).snap();
            let hk = if lifted { 1.0 } else { m.hot(Hit::SecGrip(si)) };
            cv.fill_round(gr, 8.0 * s, t.hover.a(t.hover.3 * hk));
            cv.glyph(GRIP, gr, 13.0 * s, t.text2.a(ek));
            sec_hits.push((gr, Hit::SecGrip(si)));
        }
        let tx = hr.x + 2.0 * s + (26.0 * s * ek).round();
        cv.text(&sec_title(&key), R::new(tx + 6.0 * s, hr.y, hr.w * 0.6, hr.h), 15.0 * s, 600, Align::Left, t.text);
        if ek > 0.001 {
            let b = (22.0 * s).round();
            let xr = R::new(hr.r() - b, hr.cy() - b / 2.0, b, b).snap();
            let hh = Hit::SecHide(si);
            cv.fill_round(xr, b / 2.0, t.hover.a(t.hover.3 * m.hot(hh)));
            cv.fill_round(xr, b / 2.0, t.press.a(t.press.3 * m.down(hh)));
            cv.glyph(g::CLOSE, xr, 9.0 * s, t.text2.a(ek));
            sec_hits.push((xr, hh));
        }
        if layer {
            cv.pop_layer();
        }
        sec_hits.push((hr, Hit::SecHead(si)));
    }
    let by = sy + l.pad + l.head;
    let nav_c = if g.list.w > 0.0 || g.body.h > 0.0 { 1 } else { 3 };
    let shows = |r: &R| r.b() > col.y + 1.0 && r.y < col.b() - 1.0;
    // a section is known by its place in this list: the groups' own list follows
    m.start_secs.push(SecDrawn { key: key.clone(), ids: l.ids.clone(), r: box_r, grid: None });
    match key.as_str() {
        SEC_PINNED => draw_groups(cv, t, m, icons, g, glays, R::new(x0, by, grid_w, l.body), lifted, out, s),
        _ if l.ids.is_empty() => {
            if visible {
                let r = R::new(x0, by, grid_w, l.body).snap();
                cv.stroke_round_dots(r, R_CELL * s, t.text3.a(0.6), 1.2 * s);
                let msg = match key.as_str() {
                    SEC_FREQ => "Apps you open often show here",
                    SEC_RECENT => "Apps you install show here",
                    SEC_FILES => "Recent files appear here",
                    _ => "Right-click an app to pin it here",
                };
                cv.text(msg, r, 12.0 * s, 400, Align::Center, t.text3);
            }
        }
        _ if key == SEC_RECENT || key == SEC_FILES || (key == SEC_FREQ && l.ids.len() <= recent_cols(&me) && m.cfg.st.names) => {
            let n = recent_cols(&me);
            let cw = (grid_w + me.gap) / n as f32;
            let rh = (REC_H * s).round();
            let lim = (x0 + grid_w).round();
            for (j, id) in l.ids.iter().enumerate() {
                let rx0 = (x0 + (j % n) as f32 * cw).round();
                let rx1 = (x0 + (j % n) as f32 * cw + cw - me.gap).round().min(lim);
                let ry0 = (by + (j / n) as f32 * rh).round();
                let r = R::new(rx0, ry0, (rx1 - rx0).max(0.0), (rh - 2.0 * s).round());
                let hit = if key == SEC_FILES { Hit::Recent(j) } else { Hit::Tile(si, j) };
                let sel = !lifted && m.sel_on && out.nav.len() == m.sel;
                if !lifted {
                    out.nav.push((r, hit, nav_c));
                }
                if !shows(&r) {
                    continue;
                }
                plate(cv, t, m, r, hit, sel, R_CELL * s);
                let d = (1.5 * s * m.down(hit)).round();
                let isz = (28.0 * s).round();
                let ir = R::new(r.x + (8.0 * s).round(), (r.cy() - isz / 2.0).round(), isz, isz).inset(d, d);
                let (label, detail) = if key == SEC_FILES {
                    let rc = &m.recent[j];
                    let path = if rc.target.is_empty() { &rc.lnk } else { &rc.target };
                    let icon = format!("file:{path}");
                    let detail = rc.folder.clone();
                    let name = rc.name.clone();
                    icon_or_letter(cv, t, m, icons, &icon, &name, ir, s);
                    (name, detail)
                } else if key == SEC_FREQ {
                    app_icon(cv, t, m, icons, id, ir, true, s);
                    (m.app_label(id), String::new())
                } else {
                    app_icon(cv, t, m, icons, id, ir, true, s);
                    let age = m.new_apps.iter().find(|x| &x.0 == id).map(|x| x.1).unwrap_or(0);
                    (m.app_label(id), installed_ago(age))
                };
                let tx = r.x + (48.0 * s).round();
                let tw = r.r() - tx - 8.0 * s;
                let cut = cv.measure(&label, 13.0 * s, 500) > tw;
                let label_y = if key == SEC_FREQ { r.cy() - 9.5 * s } else { r.y + 5.0 * s };
                cv.text(&label, R::new(tx, label_y.round(), tw, 19.0 * s), 13.0 * s, 500, Align::Left, t.text);
                let mut sub = R::new(tx, r.y + 24.0 * s, tw, 17.0 * s);
                if key == SEC_FILES {
                    // Keep the age in its own LTR run beside a Persian folder.
                    let age = &m.recent[j].age;
                    let age_w = cv.measure(age, 12.0 * s, 400).ceil() + 2.0 * s;
                    let folder_w = cv.measure(&detail, 12.0 * s, 400).ceil().min((tw - age_w - 18.0 * s).max(0.0));
                    let mut ax = tx;
                    if folder_w > 1.0 {
                        sub.w = folder_w;
                        let dot = tx + folder_w + 8.0 * s;
                        cv.circle(dot, sub.cy(), s, t.text3, true, 0.0);
                        ax = dot + 8.0 * s;
                    } else {
                        sub.w = 0.0;
                    }
                    cv.text(age, R::new(ax, sub.y, age_w, sub.h), 12.0 * s, 400, Align::Left, t.text2);
                }
                cv.text(&detail, sub, 12.0 * s, 400, Align::Left, t.text2);
                if cut {
                    out.cut.push((r, hit, label));
                }
                if !lifted {
                    sec_hits.push((r, hit));
                }
            }
        }
        _ => {
            let drag = m.sdrag.clone().filter(|d| d.moved);
            let lim = (x0 + grid_w).round();
            for (i, id) in l.ids.iter().enumerate() {
                let r0 = R::new(x0 + (i % me.cols) as f32 * me.cw, by + (i / me.cols) as f32 * (me.unit + me.gap), me.cw - me.gap, me.unit);
                // it glides to a new place
                let kx = m.fx.get(&format!("s{key}:{id}:x"), r0.x - x0, 0.2);
                let ky = m.fx.get(&format!("s{key}:{id}:y"), r0.y - by, 0.2);
                let raw = if lifted { r0 } else { R::new(x0 + kx, by + ky, r0.w, r0.h) };
                let rx0 = raw.x.round();
                let rx1 = (raw.x + raw.w).round().min(lim);
                let ry0 = raw.y.round();
                let r = R::new(rx0, ry0, (rx1 - rx0).max(0.0), raw.h.round());
                let hit = Hit::Tile(si, i);
                let sel = !lifted && m.sel_on && out.nav.len() == m.sel;
                if !lifted {
                    out.nav.push((r, hit, nav_c));
                }
                if !shows(&r) {
                    continue;
                }
                if !lifted {
                    sec_hits.push((r, hit));
                }
                let ghost = drag.as_ref().is_some_and(|d| d.id == *id && d.src.as_deref() == Some("favs"));
                let layer = ghost && cv.push_opacity(r, 0.25);
                app_cell(cv, t, m, icons, out, r, id, hit, sel, &me, s);
                if layer {
                    cv.pop_layer();
                }
                // where a carried app would be pinned
                if key == SEC_FAVS {
                    let at = drag.as_ref().filter(|d| d.over.as_deref() == Some("favs")).and_then(|d| if let DropAt::Gap { at, .. } = d.at { Some(at) } else { None });
                    for (e, on) in [(0usize, at == Some(i)), (1, at == Some(i + 1) && i + 1 == l.ids.len())] {
                        let k = m.fx.get(&format!("fvm:{i}:{e}"), if on { 1.0 } else { 0.0 }, 0.14);
                        if k > 0.001 {
                            let mx = if e == 0 { r0.x - me.gap / 2.0 } else { r0.r() + me.gap / 2.0 };
                            cv.fill_round(R::new(mx - 1.5 * s, r0.cy() - r0.h * 0.4 * k, 3.0 * s, r0.h * 0.8 * k), 1.5 * s, t.accent.a(k));
                        }
                    }
                }
            }
        }
    }
    if !lifted {
        // the tiles and buttons first: the heading's own hit last
        out.hits.extend(sec_hits.into_iter().filter(|(r, _)| r.y < col.b() && r.b() > col.y));
    }
}

/// The groups in `area` (its top is the first group's top): each title (a click renames it; a text box while it is
/// renamed), then its folders and apps on the grid, gliding to new places and widths; the carried item's place shows
/// as a dashed cell of its size; while something is carried, the room below the last group takes it as a new group.
#[allow(clippy::too_many_arguments)]
fn draw_groups(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, glays: &[GLay], area: R, lifted: bool, out: &mut Out, s: f32) {
    let col = g.right;
    let me = g.me;
    let head = (HEAD * s).round();
    let drag = m.sdrag.clone().filter(|d| d.moved);
    let merge_on = drag.as_ref().and_then(|d| d.merge_on());
    let live = !lifted;
    let mut groups_drawn: Vec<GroupDrawn> = vec![];
    for gl in glays {
        let top = area.y + gl.y;
        let gr = R::new(area.x, top, area.w, gl.h);
        let visible = gr.b() >= col.y - 60.0 * s && gr.y <= col.b() + 60.0 * s;
        let over = drag.as_ref().is_some_and(|d| d.over.as_deref() == Some(format!("grp:{}", gl.gi).as_str()));
        let zk = m.fx.get(&format!("gz:{}", gl.gi), if over { 1.0 } else { 0.0 }, 0.14);
        if zk > 0.001 && visible {
            let zr = gr.inset(-6.0 * s, -4.0 * s);
            cv.fill_round(zr, (R_CARD + 4.0) * s, t.accent.a(0.07 * zk));
            cv.stroke_round(zr, (R_CARD + 4.0) * s, t.accent.a(0.35 * zk), 1.0);
        }
        // the title: a click renames it (a text box while typing)
        let renaming = m.rename_key.as_deref() == Some(format!("group:{}", gl.gi).as_str()) && m.renaming.is_some();
        let th = R::new(area.x, top, area.w, head);
        if visible {
            if renaming {
                let w = (cv.measure(&m.renaming.as_ref().map(|f| f.text.clone()).unwrap_or_default(), 12.5 * s, 600) + 32.0 * s).max(170.0 * s).min(area.w * 0.7).round();
                let f = R::new(th.x + 1.0 * s, th.y - 1.0 * s, w, th.h).snap();
                name_box(cv, t, m, f, 12.5 * s, s);
                if live {
                    out.hits.push((f, Hit::FolderName));
                }
            } else {
                let hh = Hit::GTitle(gl.gi);
                let (hk, pk) = (m.hot(hh), m.down(hh));
                let tw = (cv.measure(&gl.name, 12.5 * s, 600) + 16.0 * s).min(area.w * 0.7).round();
                let tr = R::new(th.x - (6.0 * s * hk).round(), th.y, tw + 18.0 * s * hk, th.h - 1.0 * s);
                cv.fill_round(tr, 8.0 * s, t.hover.a(t.hover.3 * hk));
                cv.fill_round(tr, 8.0 * s, t.press.a(t.press.3 * pk));
                // a pencil says the title can be typed over
                cv.glyph(0xE70F, R::new(th.x + tw - 8.0 * s, tr.y, 16.0 * s, tr.h), 10.0 * s, t.text2.a(hk));
                let tint = colour_of(m, &format!("group:{}", gl.name));
                let mut x = th.x + 2.0 * s;
                if let Some(c) = tint {
                    cv.circle(x + 4.0 * s, th.cy(), 4.0 * s, c, true, 0.0);
                    x += 14.0 * s;
                }
                cv.text(&gl.name, R::new(x, tr.y, tw + 10.0 * s, tr.h), 12.5 * s, 600, Align::Left, t.title.mix(t.text, hk));
                if live && tr.b() > col.y && tr.y < col.b() {
                    out.hits.push((R::new(th.x, tr.y, tw, tr.h), hh));
                }
            }
        }
        let grid_y = top + head;
        let abs = |r: &R| R::new(area.x + r.x, grid_y + r.y, r.w, r.h);
        // where each item rests (a drop lands by these), and the items drawn
        let rest: Vec<(String, R)> = gl.rest.iter().zip(&gl.rest_pos).map(|(x, p)| (x.clone(), abs(p))).collect();
        let mut drawn_items: Vec<String> = vec![];
        for (x, p) in gl.shown.iter().zip(&gl.pos) {
            let r0 = abs(p);
            if x == HOLDER {
                let hk = m.fx.get(&format!("hold:{}", gl.gi), 1.0, 0.16);
                holder(cv, t, r0, hk, s);
                continue;
            }
            let ii = drawn_items.len();
            drawn_items.push(x.clone());
            let hit = Hit::GItem(gl.gi, ii);
            // it glides to a new place and width (in the block's own coordinates: also from one group to another)
            let ex = m.fx.get(&format!("gi:{x}:x"), r0.x - area.x, 0.2);
            let ey = m.fx.get(&format!("gi:{x}:y"), r0.y - area.y, 0.2);
            let ew = m.fx.get(&format!("gi:{x}:w"), r0.w, 0.2);
            let eh = m.fx.get(&format!("gi:{x}:h"), r0.h, 0.2);
            let rx0 = (area.x + ex).round();
            let rx1 = (area.x + ex + ew).round().min(area.r().round());
            let ry0 = (area.y + ey).round();
            let ry1 = (area.y + ey + eh).round();
            let r = R::new(rx0, ry0, (rx1 - rx0).max(0.0), (ry1 - ry0).max(0.0));
            if r.b() < col.y - 20.0 * s || r.y > col.b() + 20.0 * s {
                // not on screen: still in the arrows' list
                if live {
                    out.nav.push((r0, hit, 1));
                }
                continue;
            }
            crate::pages::landing_plate(cv, t, m, x, r, s);
            // resting on it with an app: the two make a folder (or it joins the folder): a ring
            let on = merge_on.is_some_and(|k| over && gl.rest.get(k) == Some(x));
            let mk = m.fx.get(&format!("gm:{x}"), if on { 1.0 } else { 0.0 }, 0.16);
            if mk > 0.001 {
                let ring = r.inset(-3.0 * s * mk, -3.0 * s * mk);
                cv.fill_round(ring, (R_CARD + 2.0) * s, t.accent.a(0.16 * mk));
                cv.stroke_round(ring, (R_CARD + 2.0) * s, t.accent.a(0.85 * mk), 1.5 * s);
            }
            let sel = live && m.sel_on && out.nav.len() == m.sel && drag.is_none();
            match x.strip_prefix(FOLDER) {
                Some(name) => {
                    let apps = m.folder_list(name);
                    // a half-high item is a small folder, a high one a card as many cells wide as it lies on
                    if r0.h < me.card - 1.0 {
                        if live {
                            out.nav.push((r, hit, 1));
                        }
                        folder_small(cv, t, m, icons, out, r, name, &apps, hit, sel, &me, s);
                        if live {
                            out.hits.push((r, hit));
                        }
                    } else {
                        let cells = (((r0.w + me.gap) / me.cw).round() as usize).max(1);
                        folder_card(cv, t, m, icons, out, r, name, &apps, cells, gl.gi, ii, live && drag.is_none(), &me, s);
                    }
                }
                None => {
                    if live {
                        out.nav.push((r, hit, 1));
                    }
                    app_cell(cv, t, m, icons, out, r, x, hit, sel, &me, s);
                    if live {
                        out.hits.push((r, hit));
                    }
                }
            }
        }
        groups_drawn.push(GroupDrawn { gi: gl.gi, r: gr, title: th, items: drawn_items, rest });
    }
    // the room below the last group: let go there, a new group
    if drag.is_some() {
        let y = area.y + glays.last().map(|g| g.y + g.h + (GAP * s).round()).unwrap_or(0.0);
        let r = R::new(area.x, y, area.w, me.unit).snap();
        let on = drag.as_ref().is_some_and(|d| d.over.as_deref() == Some("new"));
        let k = m.fx.get("newg", if on { 1.0 } else { 0.0 }, 0.14);
        let a = m.fx.get("newg:in", 1.0, 0.18);
        cv.fill_round(r, R_CARD * s, t.accent.a((0.04 + 0.08 * k) * a));
        cv.stroke_round_dots(r, R_CARD * s, t.accent.a((0.45 + 0.4 * k) * a), 1.4 * s);
        let tw = cv.measure("New group", 12.5 * s, 500);
        cv.glyph(g::ADD, R::new(r.cx() - tw / 2.0 - 22.0 * s, r.y, 16.0 * s, r.h), 11.0 * s, t.accent.a(a));
        cv.text("New group", R::new(r.cx() - tw / 2.0, r.y, tw + 8.0 * s, r.h), 12.5 * s, 500, Align::Left, t.text.a(a));
        m.new_group_r = Some(r.inset(-4.0 * s, -4.0 * s));
    } else {
        m.fx.forget("newg:in");
    }
    if live {
        m.start_grps = groups_drawn;
        m.grp_origin = (area.x, area.y);
    }
}

/// The open folder over the page: its card grows out of the folder it belongs to, with the folder's name (a click
/// renames it) and all its apps. A click beside it closes it; an app carried out of it closes it too.
#[allow(clippy::too_many_arguments)]
fn draw_folder(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, area: R, me: &Met, k: f32, out: &mut Out, s: f32) {
    // the name it had while it closes
    if let Some(n) = m.open_folder.clone() {
        m.fold_last = n;
    }
    let name = m.fold_last.clone();
    let apps = m.folder_list(&name);
    let cols = apps.len().clamp(3, if apps.len() > 20 { 7 } else { 5 });
    let cw = (92.0 * s).max(me.cw).min((area.w - 60.0 * s) / cols as f32).floor();
    let big = Met { icon: (me.icon + (4.0 * s).round()).round(), ..*me };
    let ch = (big.icon + 34.0 * s).round();
    let rows = apps.len().div_ceil(cols).max(1);
    let head = (48.0 * s).round();
    let pad = (12.0 * s).round();
    let max_rows = ((area.h - head - pad - 16.0 * s) / ch).floor().max(1.0) as usize;
    let vis_rows = rows.min(max_rows);
    let w = (cols as f32 * cw + 2.0 * pad).round();
    let h = (head + vis_rows as f32 * ch + pad).round();
    let full = R::new((area.cx() - w / 2.0).round(), (area.y + (area.h - h) * 0.42).round(), w, h);
    // it grows out of its folder
    let from = if m.fold_from.w > 1.0 { m.fold_from } else { full.inset(w * 0.08, h * 0.08) };
    let l = |a: f32, b: f32| a + (b - a) * k;
    let card_r = R::new(l(from.x, full.x), l(from.y, full.y), l(from.w, full.w), l(from.h, full.h));
    m.fold_r = full;
    let rad = l(R_CARD, 20.0) * s;
    let layer = k < 0.999 && cv.push_opacity(card_r.inset(-40.0 * s, -40.0 * s), (k * 2.2).min(1.0));
    let tint = colour_of(m, &format!("{FOLDER}{name}"));
    cv.shadow(card_r, rad, 8.0 * s, 26.0 * s, t.shadow * if t.dark { 0.8 } else { 0.6 } * k);
    let base = if t.dark { t.solid.mix(t.lift, 0.12) } else { t.solid.mix(t.accent, 0.02) };
    cv.fill_round(card_r, rad, tint.map(|c| base.mix(c, if t.dark { 0.16 } else { 0.10 })).unwrap_or(base).a(0.985));
    cv.stroke_round(card_r, rad, if t.dark { t.lift.a(0.20) } else { t.sink.a(0.14) }, 1.0);
    // its content comes with it, a little smaller
    let old = cv.push_scale(card_r.x, card_r.y, card_r.w / full.w, card_r.h / full.h, full.x, full.y);
    let inner = k < 0.999 && cv.push_opacity(full, ((k - 0.25) / 0.75).max(0.0));
    let cb = (28.0 * s).round();
    let close_r = R::new(full.r() - pad - cb, full.y + (head - cb) / 2.0 + 1.0 * s, cb, cb).snap();
    cv.fill_round(close_r, cb / 2.0, t.hover.a(t.hover.3 * m.hot(Hit::FOut)));
    cv.glyph(g::CLOSE, close_r, 10.0 * s, t.text2);
    out.hits.push((close_r, Hit::FOut));
    // the title: the folder's name; a click turns it into a text box
    let renaming = m.rename_key.as_deref() == Some(format!("{FOLDER}{name}").as_str()) && m.renaming.is_some();
    let ty = full.y + (9.0 * s).round();
    let th = (32.0 * s).round();
    if renaming {
        let text = m.renaming.as_ref().map(|f| f.text.clone()).unwrap_or_default();
        let fw = (cv.measure(&text, 15.0 * s, 600) + 36.0 * s).max(200.0 * s).min(close_r.x - full.x - pad - 8.0 * s).round();
        let f = R::new(full.x + pad, ty, fw, th).snap();
        name_box(cv, t, m, f, 15.0 * s, s);
        out.hits.push((f, Hit::FolderName));
    } else {
        let hh = Hit::FTitle;
        let (hk, pk) = (m.hot(hh), m.down(hh));
        let tw = (cv.measure(&name, 15.0 * s, 600) + 38.0 * s).min(close_r.x - full.x - pad - 8.0 * s).round();
        let tr = R::new(full.x + pad, ty, tw, th).snap();
        cv.fill_round(tr, R_CELL * s, t.hover.a(t.hover.3 * hk));
        cv.fill_round(tr, R_CELL * s, t.press.a(t.press.3 * pk));
        cv.text(&name, R::new(tr.x + 8.0 * s, tr.y, tr.w - 14.0 * s, tr.h), 15.0 * s, 600, Align::Left, t.text);
        cv.glyph(0xE70F, R::new(tr.r() - 26.0 * s, tr.y, 18.0 * s, tr.h), 11.0 * s, t.text2.a(hk));
        out.hits.push((tr, hh));
    }
    // the apps (they scroll inside the card when there are many)
    let body = R::new(full.x + pad, full.y + head, cols as f32 * cw, vis_rows as f32 * ch);
    let max = ((rows - vis_rows) as f32 * ch).max(0.0);
    m.fold_scroll = m.fold_scroll.clamp(0.0, max);
    let sc = m.fx.get("fp:sc", m.fold_scroll, 0.2);
    let fade = max > 0.5 && cv.push_fade(body, sc.min(12.0 * s), (max - sc).clamp(0.0, 20.0 * s));
    if !fade {
        cv.clip(body);
    }
    let names_lines = 2;
    for (i, id) in apps.iter().enumerate() {
        let r = R::new(body.x + (i % cols) as f32 * cw, body.y + (i / cols) as f32 * ch - sc, cw, ch).inset(1.0 * s, 1.0 * s).snap();
        let hit = Hit::FApp(i);
        let sel = m.sel_on && out.nav.len() == m.sel;
        out.nav.push((r, hit, 2));
        if r.b() < body.y || r.y > body.b() {
            continue;
        }
        plate(cv, t, m, r, hit, sel, R_CELL * s);
        let (hk, pk) = (m.hot(hit), m.down(hit));
        let d = (2.0 * s * pk).round();
        let ir = R::new((r.cx() - big.icon / 2.0).round(), r.y + (4.0 * s).round() - (1.0 * s * hk).round(), big.icon, big.icon).inset(d, d);
        app_icon(cv, t, m, icons, id, ir, true, s);
        let label = m.app_label(id);
        let nr = R::new(r.x + 3.0 * s, r.y + (5.0 * s).round() + big.icon, r.w - 6.0 * s, (15.0 * s).round() * names_lines as f32);
        cv.text_wrap(&label, nr, NAME_PX * s, 400, t.text, names_lines);
        if out.open.contains(id) {
            cv.fill_round(R::new(r.cx() - 6.0 * s, r.b() - 2.0 * s, 12.0 * s, 2.0 * s), 1.0 * s, t.accent.a(0.9));
        }
        if cv.measure(&label, NAME_PX * s, 400) > nr.w * 1.7 {
            out.cut.push((r, hit, label));
        }
        if let Some(v) = crate::pages::seen_part(r, body) {
            out.hits.push((v, hit));
        }
    }
    if fade {
        cv.pop_layer();
    } else {
        cv.unclip();
    }
    scroll_mark(cv, t, m, "fold", R::new(full.x, body.y, full.w - 4.0 * s, body.h), rows as f32 * ch, sc, (sc - m.fold_scroll).abs() > 0.5, s);
    if inner {
        cv.pop_layer();
    }
    cv.set_transform(old);
    if layer {
        cv.pop_layer();
    }
    // the card's own glass takes a click (nothing happens); a click beside it closes the folder
    out.hits.push((full, Hit::FCard));
    out.hits.push((area, Hit::FOut));
}

/// The All apps panel: its title (with the arrows that spread it over the page), the A-Z list, or the letter grid.
#[allow(clippy::too_many_arguments)]
fn draw_list(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, edit_k: f32, out: &mut Out, s: f32) {
    let (panel, list) = (g.list, g.body);
    let lifted = m.secdrag.as_ref().is_some_and(|d| d.moved && d.key == SEC_ALL);
    let rad = R_CARD * s;
    if lifted {
        cv.shadow(panel, rad, 6.0 * s, 18.0 * s, 0.3);
        cv.fill_round(panel, rad, t.solid.mix(t.accent, 0.10).a(0.94));
        cv.stroke_round(panel, rad, t.accent.a(0.6), 1.0);
    } else {
        // a quiet tint of its own: the two parts read apart without a line
        cv.fill_round(panel, rad, if t.dark { t.lift.a(0.055) } else { t.tile.a(0.42) });
        cv.stroke_round(panel.inset(0.5, 0.5), rad, if t.dark { t.lift.a(0.08) } else { t.sink.a(0.06) }, 1.0);
    }
    let clip = cv.clip_round(panel, rad);
    // the title: click it to spread the list or to bring the column back
    let hr = R::new(panel.x, panel.y, panel.w, list.y - panel.y);
    let gk = (26.0 * s * edit_k).round();
    let hh = Hit::ListWide;
    let hk = m.hot(hh);
    if edit_k > 0.001 {
        let gr = R::new(hr.x + 8.0 * s, hr.cy() - 11.0 * s, 24.0 * s, 22.0 * s).snap();
        cv.fill_round(gr, 8.0 * s, t.hover.a(t.hover.3 * m.hot(Hit::SecGrip(ALL_SEC)).max(if lifted { 1.0 } else { 0.0 })));
        cv.glyph(GRIP, gr, 13.0 * s, t.text2.a(edit_k));
        out.hits.push((gr, Hit::SecGrip(ALL_SEC)));
        let b = (22.0 * s).round();
        let xr = R::new(hr.r() - b - 8.0 * s, hr.cy() - b / 2.0, b, b).snap();
        cv.fill_round(xr, b / 2.0, t.hover.a(t.hover.3 * m.hot(Hit::SecHide(ALL_SEC))));
        cv.glyph(g::CLOSE, xr, 9.0 * s, t.text2.a(edit_k));
        out.hits.push((xr, Hit::SecHide(ALL_SEC)));
    }
    heading(cv, t, R::new(hr.x + 14.0 * s + gk, hr.y, hr.w * 0.6, hr.h), "All apps", s);
    if edit_k < 0.999 {
        let b = (24.0 * s).round();
        let br = R::new(hr.r() - b - 8.0 * s, hr.cy() - b / 2.0, b, b).snap();
        cv.fill_round(br, 8.0 * s, t.hover.a(t.hover.3 * hk * (1.0 - edit_k)));
        cv.fill_round(br, 8.0 * s, t.press.a(t.press.3 * m.down(hh)));
        cv.glyph(if m.all_wide { 0xE73F } else { 0xE740 }, br, 11.0 * s, t.text2.mix(t.text, hk).a(1.0 - edit_k));
        if edit_k < 0.5 {
            out.hits.push((br, hh));
        }
    }
    out.hits.push((hr, Hit::SecHead(ALL_SEC)));
    let groups = list_groups(m);
    // the letter grid grows over the list, which steps back
    let lk = m.fx.get("st:let", if m.letters { 1.0 } else { 0.0 }, 0.22);
    if lk > 0.001 {
        let gap = (6.0 * s).round();
        let cols = (((list.w + gap) / (52.0 * s)).floor() as usize).clamp(4, 12);
        let cw = ((list.w - gap * (cols as f32 + 1.0)) / cols as f32).floor();
        let rows = groups.len().div_ceil(cols) as f32;
        let ch = (((list.h - gap) / rows.max(1.0)) - gap).min(38.0 * s).floor();
        let layer = lk < 0.999 && cv.push_opacity(list, lk);
        for (gi, (l, _)) in groups.iter().enumerate() {
            let c = R::new(list.x + gap + (gi % cols) as f32 * (cw + gap), list.y + (gi / cols) as f32 * (ch + gap), cw, ch);
            let d = (1.0 - lk) * 0.18;
            let r = c.inset(c.w * d, c.h * d).snap();
            let hh = Hit::LetterPick(gi);
            let (hk, pk) = (m.hot(hh), m.down(hh));
            card(cv, t, r, R_CELL * s, None, hk, pk, s);
            cv.text(l, r, 14.0 * s, 600, Align::Center, t.accent);
            if m.letters {
                out.hits.push((r, hh));
            }
        }
        if layer {
            cv.pop_layer();
        }
        if m.letters {
            out.hits.push((list, Hit::ListOut));
        }
    }
    let (narrow, tn) = list_lines(&groups, false, list.w, s);
    let (wide, tw) = if g.wide > 0.001 { list_lines(&groups, true, list.w, s) } else { (narrow.clone(), tn) };
    let total = tn + (tw - tn) * g.wide;
    let max = (total + 8.0 * s - list.h).max(0.0);
    if max < m.all_target {
        m.all_target = max;
    }
    m.all_target = m.all_target.clamp(0.0, max);
    m.all_scroll = m.all_scroll.clamp(0.0, max);
    let scroll = m.all_scroll.round();
    let fade = cv.push_fade(list, scroll.min(12.0 * s), (max - scroll).clamp(0.0, 24.0 * s));
    let layer = lk > 0.001 && cv.push_opacity(list, 1.0 - lk);
    let k = g.wide;
    for ((ln, a), (_, b)) in narrow.iter().zip(&wide) {
        let r = R::new(a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k, a.w + (b.w - a.w) * k, a.h + (b.h - a.h) * k);
        let r = R::new(list.x + r.x, list.y + r.y - scroll, r.w, r.h).snap();
        match *ln {
            LLine::Head(gi) => {
                if r.b() < list.y || r.y > list.b() {
                    continue;
                }
                let hh = Hit::Letter(gi);
                let q = R::new(r.x + 2.0 * s, r.cy() - 11.0 * s, 32.0 * s, 22.0 * s).snap();
                cv.fill_round(q, 8.0 * s, t.hover.a(t.hover.3 * m.hot(hh)));
                cv.fill_round(q, 8.0 * s, t.press.a(t.press.3 * m.down(hh)));
                cv.text(&groups[gi].0, q, 13.0 * s, 600, Align::Center, t.accent);
                if let Some(v) = crate::pages::seen_part(q, list).filter(|_| !m.letters) {
                    out.hits.push((v, hh));
                }
            }
            LLine::App(ai) => {
                let hit = Hit::AllApp(ai);
                let sel = !lifted && m.sel_on && out.nav.len() == m.sel && m.sdrag.as_ref().is_none_or(|d| !d.moved);
                out.nav.push((r, hit, 0));
                if r.b() < list.y || r.y > list.b() || lk > 0.99 {
                    continue;
                }
                let Some(id) = m.apps.get(ai).map(|a| a.id.clone()) else { continue };
                let r = r.inset(0.0, 1.0 * s).snap();
                plate(cv, t, m, r, hit, sel, R_CELL * s);
                let isz = (22.0 * s).round();
                let d = (1.0 * s * m.down(hit)).round();
                let ir = R::new(r.x + (7.0 * s).round(), (r.cy() - isz / 2.0).round(), isz, isz).inset(d, d);
                app_icon(cv, t, m, icons, &id, ir, true, s);
                let label = m.app_label(&id);
                let open = out.open.contains(&id);
                let tx = r.x + (38.0 * s).round();
                let w = r.r() - tx - if open { 16.0 * s } else { 6.0 * s };
                let (txt, cut) = fit(cv, &label, 13.0 * s, 400, w);
                cv.text(&txt, R::new(tx, r.y, w, r.h), 13.0 * s, 400, Align::Left, t.text);
                if open {
                    cv.fill_round(R::new(r.r() - 9.0 * s, r.cy() - 6.0 * s, 2.0 * s, 12.0 * s), 1.0 * s, t.accent.a(0.9));
                }
                if cut {
                    out.cut.push((r, hit, label));
                }
                if let Some(v) = crate::pages::seen_part(r, list).filter(|v| v.h > r.h * 0.4 && !lifted && !m.letters) {
                    out.hits.push((v, hit));
                }
            }
        }
    }
    if layer {
        cv.pop_layer();
    }
    if fade {
        cv.pop_layer();
    }
    if clip {
        cv.pop_layer();
    }
    if lk < 0.5 {
        let moving = (m.all_target - m.all_scroll).abs() > 0.5;
        scroll_mark(cv, t, m, "all", R::new(panel.x, list.y, panel.w - 3.0 * s, list.h - 8.0 * s), total + 8.0 * s, scroll, moving, s);
    }
}

/// The item under the pointer while it is carried: lifted (a shadow, a little bigger). Over a drop place it turns to
/// glass (the place is seen under it); resting on another app or a folder it shrinks a little (they join); over the
/// bar it fades.
pub fn carried_tile(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, d: &SDrag, s: f32) {
    let mk = m.fx.get("sd:m", if d.merge_on().is_some() { 1.0 } else { 0.0 }, 0.16);
    let gk = m.fx.get("sd:g", if d.over.is_some() && matches!(d.at, DropAt::Gap { .. }) { 1.0 } else { 0.0 }, 0.16);
    let grow = (8.0 * mk - 4.0) * s;
    let r = R::new(d.x - d.grab.0, d.y - d.grab.1, d.size.0, d.size.1).inset(grow, grow);
    let a = if d.bar_at.is_some() { 0.6 } else { 1.0 };
    let pa = a * (1.0 - 0.7 * mk - 0.25 * gk);
    let me = Met { icon: (m.cfg.st.icon_px() * s).round(), ..Default::default() };
    match d.id.strip_prefix(FOLDER) {
        Some(name) => {
            let apps = m.folder_list(name);
            let bw = (52.0 * s).min(r.w).round();
            let b = R::new((d.x - bw / 2.0).round(), (d.y - bw / 2.0).round(), bw, bw);
            cv.shadow(b, R_CARD * s, 5.0 * s, 16.0 * s, 0.45 * pa);
            cv.fill_round(b, R_CARD * s, t.solid.a(0.94 * pa));
            card(cv, t, b, R_CARD * s, colour_of(m, &d.id), 1.0, 0.0, s);
            mini_icons(cv, t, m, icons, b.inset((bw * 0.13).round(), (bw * 0.13).round()), &apps, s);
            let tw = cv.measure(name, NAME_PX * s, 600) + 14.0 * s;
            let nr = R::new(b.cx() - tw / 2.0, b.b() + 3.0 * s, tw, 18.0 * s).snap();
            cv.fill_round(nr, 6.0 * s, t.solid.a(0.9 * pa));
            cv.text(name, nr, NAME_PX * s, 600, Align::Center, t.text.a(a));
        }
        None => {
            cv.shadow(r, R_CELL * s, 6.0 * s, 16.0 * s, 0.32 * pa);
            cv.fill_round(r, R_CELL * s, t.solid.mix(t.accent, 0.20).a(0.94 * pa));
            cv.stroke_round(r, R_CELL * s, t.tile_border.a(t.tile_border.3 * (1.0 + mk)), 1.0);
            let nh = (NAME_H * s).round();
            let isz = me.icon.min(r.h - nh);
            let ir = R::new((r.cx() - isz / 2.0).round(), (r.y + (r.h - isz - nh) / 2.0).round(), isz, isz);
            app_icon(cv, t, m, icons, &d.id, ir, false, s);
            let ta = a * (1.0 - mk);
            if ta > 0.01 {
                let (txt, _) = fit(cv, &d.name, NAME_PX * s, 500, r.w - 4.0 * s);
                cv.text(&txt, R::new(r.x + 2.0 * s, ir.b() + 1.0 * s, r.w - 4.0 * s, nh), NAME_PX * s, 500, Align::Center, t.text.a(ta));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cell(x: f32, y: f32) -> R {
        R::new(x, y, 80.0, 80.0)
    }

    #[test]
    fn arrows_move_to_the_nearest() {
        // column 1: a row of three, a wide row under it; column 0: a list at the left
        let items = [(cell(100.0, 0.0), 1u8), (cell(190.0, 0.0), 1), (cell(280.0, 0.0), 1), (R::new(100.0, 90.0, 260.0, 40.0), 1), (R::new(0.0, 0.0, 80.0, 30.0), 0), (R::new(0.0, 30.0, 80.0, 30.0), 0)];
        let views = (R::new(0.0, 0.0, 80.0, 200.0), R::new(100.0, 0.0, 300.0, 200.0));
        assert_eq!(nav_step(&items, 0, Nav::Right, views), 1);
        assert_eq!(nav_step(&items, 1, Nav::Down, views), 3);
        assert_eq!(nav_step(&items, 3, Nav::Up, views), 1);
        assert_eq!(nav_step(&items, 0, Nav::Left, views), 5);
        assert_eq!(nav_step(&items, 4, Nav::Down, views), 5);
        assert_eq!(nav_step(&items, 2, Nav::Right, views), 2);
    }

    fn me() -> Met {
        Met { cols: 8, cw: 78.0, gap: 8.0, icon: 32.0, row: 54.0, title: 23.0, card: 136.0, unit: 64.0 }
    }
    /// how many cells wide each item is
    fn cells(v: &[R]) -> Vec<usize> {
        v.iter().map(|r| ((r.w + 8.0) / 78.0).round() as usize).collect()
    }

    #[test]
    fn a_group_never_has_a_hole_beside_a_card() {
        use Want::*;
        // the user's own Work: two folders full of apps, one of nine, a small one and a single app
        let (v, h) = lay_items(&[Auto(14, false), Auto(19, false), Auto(9, false), Unit, Unit], &me());
        assert_eq!(cells(&v), [2, 3, 2, 1, 1], "the folder hiding the most apps gets the free cell");
        assert_eq!(h, 136.0);
        // the last two stand over one another, together as high as a card
        assert_eq!((v[3].x, v[4].x), (v[4].x, 7.0 * 78.0));
        assert_eq!((v[3].y, v[4].b()), (0.0, 136.0));
        // nothing overlaps, nothing leaves the grid
        for (i, a) in v.iter().enumerate() {
            assert!(a.x >= 0.0 && a.r() <= 8.0 * 78.0 - 8.0 + 0.01);
            for b in &v[i + 1..] {
                assert!(a.r() <= b.x || b.r() <= a.x || a.b() <= b.y || b.b() <= a.y, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn cards_take_only_what_they_need_and_wrap() {
        use Want::*;
        // six apps need three cells: the rest of the band stays free
        let (v, _) = lay_items(&[Auto(2, true), Auto(6, false), Auto(4, false)], &me());
        assert_eq!(cells(&v), [1, 3, 2]);
        // a size the user pulled stays; what does not fit starts a new band
        let (v, h) = lay_items(&[Card(5), Card(4), Auto(54, false)], &me());
        assert_eq!(cells(&v), [5, 4, 4]);
        assert_eq!((v[1].y, h), (144.0, 280.0));
        // wider than the grid: the grid's width
        assert_eq!(cells(&lay_items(&[Card(12)], &me()).0), [8]);
        // only single apps: plain rows, left to right
        let (v, h) = lay_items(&[Unit; 10], &me());
        assert_eq!((v[1].x, v[1].y, v[8].x, v[8].y), (78.0, 0.0, 0.0, 72.0));
        assert_eq!(h, 136.0);
        assert_eq!(lay_items(&[], &me()).1, 64.0);
    }

    #[test]
    fn the_list_in_one_column_and_over_the_page() {
        let g = vec![("A".to_string(), vec![0, 1, 2]), ("B".to_string(), vec![3])];
        let (v, h) = list_lines(&g, false, 200.0, 1.0);
        assert_eq!(v.len(), 6);
        assert_eq!(h, 2.0 * LET_H + 4.0 * LIST_ROW);
        // two columns beside the letters: A takes two rows, B starts under them
        let (w, hw) = list_lines(&g, true, 440.0, 1.0);
        assert_eq!(w.iter().map(|x| x.0).collect::<Vec<_>>(), v.iter().map(|x| x.0).collect::<Vec<_>>(), "the same order: each line glides to its place");
        assert_eq!((w[0].1.y, w[1].1.y, w[2].1.y, w[3].1.y), (0.0, 0.0, 0.0, LIST_ROW));
        assert_eq!(w[4].1.y, 2.0 * LIST_ROW + 4.0);
        assert!(hw < h);
    }

    #[test]
    fn the_grid_follows_the_choices() {
        let mut m = Model::new(Config::default());
        let a = met(&m, 640.0, 1.0);
        assert_eq!((a.cols, a.icon), (5, 44.0));
        assert_eq!(met(&m, PAGE_W - 40.0, 1.0).cols, 6);
        assert_eq!(a.card, 2.0 * a.unit + a.gap, "two single apps are as high as a card");
        m.cfg.st.icon = 2;
        m.cfg.st.dense = 2;
        let b = met(&m, 640.0, 1.0);
        assert!(b.cols < a.cols && b.card > a.card);
        m.cfg.st.names = false;
        assert!(met(&m, 640.0, 1.0).card < b.card);
        // never more columns than icons have room for
        m.cfg.st.cols = 14;
        let c = met(&m, 640.0, 1.0);
        assert!(c.cw >= c.icon + 10.0);
    }

    #[test]
    fn edit_mode_right_column_stays_inside_box_at_every_page_size() {
        use Want::*;
        let sample = [Auto(14, false), Auto(19, false), Auto(9, false), Card(4), Unit, Unit, Unit];
        for s in [1.0f32, 1.25, 1.5, 2.0] {
            for icon in 0..=2u8 {
                for cols_opt in [0u8, 4, 8, 12] {
                    let mut m = Model::new(Config::default());
                    m.start_edit = true;
                    m.cfg.show_section(SEC_ALL);
                    m.cfg.st.icon = icon;
                    m.cfg.st.cols = cols_opt;
                    for pw in (560..=1900).step_by(37) {
                        let pad_page = (20.0 * s).round();
                        let area = R::new(pad_page, 80.0 * s, (pw as f32 * s).round() - 2.0 * pad_page, 700.0 * s);
                        let g = geo(&mut m, area, false, s);
                        let me = boxed(g.me, g.right.w, 1.0, s);
                        let pad = (EDIT_PAD * s).round();
                        let grid_w = me.cw * me.cols as f32 - me.gap;
                        let box_r = R::new(g.right.x, 0.0, (grid_w + 2.0 * pad).min(g.right.w), 200.0);
                        assert!(box_r.r() <= area.r() + 0.01, "box past area at pw={pw} s={s}");
                        assert!(grid_w + 2.0 * pad <= g.right.w + 0.01, "grid_w past col at pw={pw} s={s}");
                        let x0 = g.right.x + pad;
                        let inner_r = box_r.r() - pad;
                        let (pos, _) = lay_items(&sample, &me);
                        for p in pos {
                            let rx0 = (x0 + p.x).round();
                            let rx1 = (x0 + p.x + p.w).round().min((x0 + grid_w).round());
                            assert!(rx0 >= x0 - 0.5 && rx1 <= inner_r.round() + 0.01, "item past box at pw={pw} s={s} icon={icon} cols={cols_opt}: {rx0}..{rx1} vs {inner_r}");
                        }
                    }
                }
            }
        }
    }
}
