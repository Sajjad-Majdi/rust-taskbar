//! The Start page's home: two columns.
//!   All apps: one A-Z column with letter headings that scrolls on its own (a heading opens the letter grid), on a
//!   tint of its own so the two parts read apart.
//!   The right column (0.4.17, Sajjad 2026-12-01: real folders, Windows 10 style): the pinned area, with no title of
//!   its own, holds named groups; a group holds folders and single apps side by side on one grid of cells. A folder
//!   is small (one cell: a click opens it), medium (2 x 2: three apps start with one click, the fourth cell opens it)
//!   or large (3 x 3: eight apps and the "more" cell); its most used apps come first. Frequent and Recently added are
//!   sections the user may show from edit mode (hidden at first).
//! Direct handling, no edit mode needed: a click on a group's title renames it; folders and apps are dragged within
//! a group, between groups, and below the last group (a new group); the others move aside while one is carried.
//! Edit mode (the pencil) only moves, hides and shows whole sections (Frequent, Recently added, All apps).
use crate::gfx::*;
use crate::model::*;
use crate::pages::{app_groups, heading, icon_or_letter, installed_ago, plate, Nav};
use crate::theme::Theme;
use crate::ui::*;
use std::collections::{HashMap, HashSet};

/// The All apps column in section hits (SecHead, SecGrip, SecHide).
pub const ALL_SEC: usize = 1000;
pub const LIST_ROW: f32 = 36.0;
pub const LIST_HEAD: f32 = 30.0;
const LET_H: f32 = 30.0;
const SEC_HEAD: f32 = 30.0;
const SEC_GAP: f32 = 10.0;
const REC_H: f32 = 48.0;
const EMPTY_H: f32 = 52.0;
/// a group's title band, and the room between two groups
const GROUP_HEAD: f32 = 28.0;
const GROUP_GAP: f32 = 14.0;
/// Recently added shows this many apps (two rows of two)
pub const RECENT_MAX: usize = 4;
/// a cell of the groups' grid is at least this wide: eight to a row on a normal Start page (Sajjad 2026-12-01:
/// «همه فولدرها رو کوچیک کن»: a large folder takes what a medium one took, and a cell is its tile, its name and a
/// tight gap, nothing more)
const CELL_MIN: f32 = 70.0;
/// a cell's height for its width: an icon and one line of name fill it
const CELL_ASPECT: f32 = 0.86;
/// a name's line under an icon, and its size
const NAME_H: f32 = 15.0;
const NAME_PX: f32 = 11.5;
/// icons: an app's cell on the grid, an app inside a medium or large folder
const ICON_CELL: f32 = 32.0;
const ICON_IN: f32 = 30.0;
const EDIT_PAD: f32 = 8.0;
const GRIP: u32 = 0xE76F;
const MORE_GLYPH: u32 = 0xE712;
/// the place a carried item would take (a dashed cell of its size)
const HOLDER: &str = "\u{1}holder";

// ---------------------------------------------------------------------------------------------------------------
// All apps: one column

/// One line of the All apps column: a letter heading or an app. `y` from the list's top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LLine {
    Head(usize, f32),
    App(usize, f32),
}

pub fn list_lines(groups: &[(String, Vec<usize>)], s: f32) -> (Vec<LLine>, f32) {
    let (mut v, mut y) = (vec![], 0.0);
    let (lh, rh) = ((LET_H * s).round(), (LIST_ROW * s).round());
    for (gi, (_, ids)) in groups.iter().enumerate() {
        v.push(LLine::Head(gi, y));
        y += lh;
        for &a in ids {
            v.push(LLine::App(a, y));
            y += rh;
        }
    }
    (v, y)
}

/// Scroll offset of letter group `gi` in the All apps column.
pub fn letter_y(m: &Model, gi: usize, s: f32) -> f32 {
    let (lines, _) = list_lines(&app_groups(&m.apps), s);
    lines.iter().find_map(|l| if let LLine::Head(g, y) = l { (*g == gi).then_some(*y) } else { None }).unwrap_or(0.0)
}

// ---------------------------------------------------------------------------------------------------------------
// geometry

/// Where the two columns are (page coordinates) and the size of a grid cell.
#[derive(Clone, Copy, Debug, Default)]
pub struct Geo {
    /// the All apps column (its heading included), and its list under the heading
    pub list: R,
    pub body: R,
    pub right: R,
    pub cols: usize,
    pub cw: f32,
    pub ch: f32,
}

/// The columns in the middle part `area`, eased while the All apps column comes, goes or changes sides. The All
/// apps column is a little narrower than before (Sajjad 2026-12-01).
pub fn geo(m: &mut Model, area: R, s: f32) -> Geo {
    let shown = !m.cfg.start_hidden.iter().any(|k| k == SEC_ALL);
    let carried = m.secdrag.clone().filter(|d| d.moved && d.key == SEC_ALL);
    let right_side = match &carried {
        Some(d) => d.to == 1,
        None => m.cfg.start_all_right,
    };
    let ak = m.fx.get("st:all", if shown { 1.0 } else { 0.0 }, 0.22);
    let side = m.fx.get("st:side", if right_side { 1.0 } else { 0.0 }, 0.22);
    let gap = (20.0 * s).round();
    let lw_full = (area.w * 0.27).clamp(196.0 * s, 236.0 * s).round();
    let lw = (lw_full * ak).round();
    let rw = (area.w - lw - gap * ak).round();
    let mut lx = area.x + side * (rw + gap * ak);
    // carried by its handle it follows the pointer; let go, it glides into its side
    match &carried {
        Some(d) => {
            let off = (d.x - d.grab.0).clamp(area.x, area.r() - lw) - lx;
            m.fx.snap("st:lxo", off);
            lx += off;
        }
        None => lx += m.fx.get("st:lxo", 0.0, 0.18),
    }
    let rx = (area.x + (1.0 - side) * (lw + gap * ak)).round();
    // the cells in a row stay as many while the column moves (no reflow): counted with All apps shown
    let rw_shown = area.w - lw_full - gap;
    let cols = ((rw_shown / (CELL_MIN * s)).floor() as usize).clamp(4, 10);
    let cw = (rw / cols as f32).floor();
    let ch = (cw * CELL_ASPECT).clamp(56.0 * s, 80.0 * s).round();
    let list = R::new(lx.round(), area.y, lw, area.h);
    let lh = (LIST_HEAD * s).round();
    Geo { list, body: R::new(list.x, area.y + lh, lw, area.h - lh), right: R::new(rx, area.y, rw, area.h), cols, cw, ch }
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

/// An item's span in cells (an app 1; a folder 1, 2 or 3 by its size), at most the grid's width.
pub fn span_of(m: &Model, item: &str, cols: usize) -> usize {
    let k = match item.strip_prefix(FOLDER) {
        Some(n) => m.cfg.fsize(n) as usize + 1,
        None => 1,
    };
    k.min(cols.max(1))
}

/// Is a group item on show: an installed app, or a folder that is there?
fn item_shows(m: &Model, have: &HashSet<&str>, item: &str) -> bool {
    match item.strip_prefix(FOLDER) {
        Some(n) => m.cfg.start_folders.iter().any(|f| f.0 == n),
        None => have.contains(item),
    }
}

/// One group laid out: its index, the items drawn (with the carried one's place held), where they lie (row,
/// column), the items with the carried one left out and where they would lie (drops land by these), and its rows.
struct GLay {
    gi: usize,
    name: String,
    shown: Vec<String>,
    pos: Vec<(usize, usize)>,
    rows: usize,
    rest: Vec<String>,
    rest_pos: Vec<(usize, usize)>,
    /// top of the group in the block (from the block's top), and its height
    y: f32,
    h: f32,
}

/// The pinned area laid out: every group, with the carried item's place held where it would land now. Gives the
/// groups, the block's height and the height of the room for a new group (only while something is carried).
fn lay_groups(m: &Model, cols: usize, ch: f32, s: f32) -> (Vec<GLay>, f32, f32) {
    let have: HashSet<&str> = m.apps.iter().map(|a| a.id.as_str()).collect();
    let drag = m.sdrag.as_ref().filter(|d| d.moved);
    let head = (GROUP_HEAD * s).round();
    let gap = (GROUP_GAP * s).round();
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
        let spans = |v: &[String]| -> Vec<usize> { v.iter().map(|x| if x == HOLDER { drag.map(|d| d.span).unwrap_or(1).min(cols) } else { span_of(m, x, cols) }).collect() };
        let (pos, rows) = pack(&spans(&shown), cols);
        let (rest_pos, _) = pack(&spans(&rest), cols);
        let h = head + rows.max(1) as f32 * ch;
        out.push(GLay { gi, name: name.clone(), shown, pos, rows, rest, rest_pos, y, h });
        y += h + gap;
    }
    let total = (y - gap).max(0.0);
    let new_h = if drag.is_some() { (head + ch * 0.75).round() } else { 0.0 };
    (out, total, new_h)
}

// ---------------------------------------------------------------------------------------------------------------
// drawing

/// One section of the right column, laid out (content coordinates: 0 = the column's top, not scrolled).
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

/// The home view in the middle part `area`: the right column, then All apps, then an open folder over both.
/// Returns its hits and where the selection is.
pub fn draw_home(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, area: R, s: f32) -> (Vec<(R, Hit)>, Option<R>) {
    let mut hits = vec![];
    let mut nav: Vec<(R, Hit, u8)> = vec![];
    let edit_k = m.fx.get("st:edit", if m.start_edit { 1.0 } else { 0.0 }, 0.2);
    let g = geo(m, area, s);
    // an open folder: its own hits come first, and the page under it takes none
    let fold_k = m.fx.get("fp:k", if m.open_folder.is_some() { 1.0 } else { 0.0 }, 0.18);
    let mut under: Vec<(R, Hit)> = vec![];
    draw_right(cv, t, m, icons, &g, edit_k, &mut under, &mut nav, s);
    if g.list.w > 1.0 {
        draw_list(cv, t, m, icons, &g, edit_k, &mut under, &mut nav, s);
    }
    m.start_cols = (g.body, g.right);
    if fold_k > 0.001 {
        let (fh, fnav) = draw_folder(cv, t, m, icons, area, &g, fold_k, s);
        if m.open_folder.is_some() {
            hits.extend(fh);
            nav = fnav;
        }
    }
    if m.open_folder.is_none() {
        hits.extend(under);
    }
    let sel = nav.get(m.sel).map(|x| x.0).filter(|r| {
        let v = if nav[m.sel].2 == 0 { g.body } else if nav[m.sel].2 == 2 { m.fold_r } else { g.right };
        r.y >= v.y - 1.0 && r.b() <= v.b() + 1.0
    });
    m.start_nav = nav;
    (hits, sel)
}

/// Where an app tile's icon and name go in `r`: a grid cell (low) holds the icon and one line of name with only a
/// hair of air; a roomy tile (the open folder) a bigger icon and two lines. Gives (icon, name box, name lines).
pub(crate) fn tile_parts(r: R, s: f32) -> (R, R, u32) {
    let lh = (NAME_H * s).round();
    if r.h < 70.0 * s {
        let isz = (ICON_CELL * s).round().min((r.h - lh - 4.0 * s).max(12.0 * s)).floor();
        let top = ((r.h - isz - lh - 2.0 * s) / 2.0).max(1.0).round();
        let ir = R::new((r.cx() - isz / 2.0).round(), r.y + top, isz, isz);
        (ir, R::new(r.x + 2.0 * s, ir.b() + 2.0 * s, r.w - 4.0 * s, lh), 1)
    } else {
        let isz = (36.0 * s).round();
        let top = ((r.h - isz - 2.0 * lh - 3.0 * s) / 2.0).max(2.0 * s).round();
        let ir = R::new((r.cx() - isz / 2.0).round(), r.y + top, isz, isz);
        (ir, R::new(r.x + 3.0 * s, ir.b() + 3.0 * s, r.w - 6.0 * s, 2.0 * lh), 2)
    }
}

/// An app tile: the icon over its name; a press dips the icon.
#[allow(clippy::too_many_arguments)]
fn tile(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, r: R, id: &str, name: &str, hit: Hit, sel: bool, s: f32) {
    plate(cv, t, m, r, hit, sel, 10.0 * s);
    let dip = if m.pressed == Some(hit) { 1.5 * s } else { 0.0 };
    let (ir, nr, lines) = tile_parts(r, s);
    icon_or_letter(cv, t, m, icons, &format!("app:{id}"), name, R::new(ir.x, ir.y + dip, ir.w, ir.h), s);
    if lines == 1 {
        cv.text(name, nr, NAME_PX * s, 400, Align::Center, t.text);
    } else {
        cv.text_wrap(name, nr, NAME_PX * s, 400, t.text, 2);
    }
}

/// The app's name (or the last part of its id).
fn app_name(m: &Model, id: &str) -> String {
    m.apps.iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_else(|| lost_pin_name(id))
}

/// A folder's glass: elevated tactile card with soft contact shadow, overhead sheen, inner top-lit bevel,
/// and subtle dark contour; hover lifts it brighter, a press sinks it.
fn folder_glass(cv: &Canvas, t: &Theme, r: R, hot: f32, pressed: bool, s: f32) {
    let rad = (13.0 * s).min(r.h * 0.28);
    let sw = 1.0_f32.max(s.floor());
    let inner = r.inset(sw, sw);
    let irad = (rad - sw).max(0.0);
    if !pressed {
        cv.shadow_outside(r, rad, 2.0 * s, 7.0 * s, if t.dark { 0.42 + 0.14 * hot } else { 0.16 + 0.08 * hot });
    }
    if t.dark {
        cv.fill_round(r, rad, t.lift.a(0.095 + 0.055 * hot));
        cv.fill_round_vgrad_stops(r, rad, &[
            (0.0, t.lift.a(0.065 + 0.035 * hot)),
            (0.32, t.lift.a(0.015)),
            (0.65, t.lift.a(0.0)),
            (1.0, t.sink.a(0.18)),
        ]);
        if pressed {
            cv.fill_round(r, rad, t.sink.a(0.28));
        }
        cv.stroke_round_vgrad_stops(inner, irad, &[
            (0.0, t.lift.a(0.26 + 0.16 * hot)),
            (0.25, t.lift.a(0.10 + 0.08 * hot)),
            (0.85, C(0.0, 0.0, 0.0, 0.12)),
            (1.0, C(0.0, 0.0, 0.0, 0.24)),
        ], sw);
        cv.stroke_round_vgrad_stops(r, rad, &[
            (0.0, C(0.01, 0.02, 0.05, 0.18)),
            (1.0, C(0.01, 0.02, 0.05, 0.42)),
        ], sw);
    } else {
        cv.fill_round(r, rad, t.tile.mix(t.accent, 0.04).a(0.86));
        cv.fill_round_vgrad_stops(r, rad, &[
            (0.0, C(1.0, 1.0, 1.0, 0.50)),
            (0.35, C(1.0, 1.0, 1.0, 0.08)),
            (0.70, C(1.0, 1.0, 1.0, 0.0)),
            (1.0, C(0.06, 0.12, 0.22, 0.045)),
        ]);
        if hot > 0.001 {
            cv.fill_round(r, rad, t.hover.a(t.hover.3 * 0.8 * hot));
        }
        if pressed {
            cv.fill_round(r, rad, t.press);
        }
        cv.stroke_round_vgrad_stops(inner, irad, &[
            (0.0, C(1.0, 1.0, 1.0, 0.90)),
            (0.30, C(1.0, 1.0, 1.0, 0.35)),
            (1.0, C(0.06, 0.12, 0.22, 0.04)),
        ], sw);
        cv.stroke_round(r, rad, t.tile_border.mix(t.accent, 0.25 * hot).a(0.16 + 0.10 * hot), sw);
    }
}

/// Up to four small icons in the square `r` (a closed folder's face, a "more" cell): four or three in a 2 x 2 grid,
/// two side by side, one alone in the middle (never one small icon in the corner of an empty square).
fn mini_icons(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, r: R, ids: &[String], s: f32) {
    let gap = (2.0 * s).round();
    let n = ids.len().min(4);
    let isz = ((r.w - gap) / 2.0).floor();
    for (k, id) in ids.iter().take(4).enumerate() {
        let name = app_name(m, id);
        let ir = match n {
            1 => {
                let one = (r.w * 0.66).round();
                R::new((r.cx() - one / 2.0).round(), (r.cy() - one / 2.0).round(), one, one)
            }
            2 => R::new((r.x + k as f32 * (isz + gap)).round(), (r.cy() - isz / 2.0).round(), isz, isz),
            _ => R::new((r.x + (k % 2) as f32 * (isz + gap)).round(), (r.y + (k / 2) as f32 * (isz + gap)).round(), isz, isz),
        };
        icon_or_letter(cv, t, m, icons, &format!("app:{id}"), &name, ir, s);
    }
}

/// A small folder's glass square in its cell `r` (the cell is the square, the name's line and a hair of air).
pub(crate) fn small_box(r: R, s: f32) -> R {
    let lh = (NAME_H * s).round();
    let bw = (r.h - lh - 3.0 * s).min(r.w - 6.0 * s).max(16.0 * s).round();
    R::new((r.cx() - bw / 2.0).round(), (r.y + 1.0 * s).round(), bw, bw)
}

/// A small folder (one cell): a glass square with four of its apps, its name under it.
#[allow(clippy::too_many_arguments)]
fn folder_small(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, r: R, name: &str, apps: &[String], hit: Hit, sel: bool, s: f32) {
    plate(cv, t, m, r, hit, sel, 10.0 * s);
    let dip = if m.pressed == Some(hit) { 1.5 * s } else { 0.0 };
    let b0 = small_box(r, s);
    let b = R::new(b0.x, b0.y + dip, b0.w, b0.h);
    let hot = if m.hover == Some(hit) { 1.0 } else { 0.0 };
    folder_glass(cv, t, b, hot, false, s);
    let pad = (b.w * 0.11).round();
    mini_icons(cv, t, m, icons, b.inset(pad, pad), apps, s);
    cv.text(name, R::new(r.x + 1.0 * s, b0.b() + 1.0 * s, r.w - 2.0 * s, (NAME_H * s).round()), NAME_PX * s, 500, Align::Center, t.text);
}

/// The cells inside a medium (n = 2) or large (n = 3) folder that lies on `r`: its card, its title band and its
/// n x n cells (each an icon, a name and a hair of air).
pub(crate) fn big_cells(r: R, n: usize, s: f32) -> (R, R, Vec<R>) {
    let card = r.inset(2.0 * s, 2.0 * s).snap();
    let head = (22.0 * s).round();
    let body = R::new(card.x + 2.0 * s, card.y + head, card.w - 4.0 * s, card.h - head - 2.0 * s);
    let (cw, chh) = ((body.w / n as f32).floor(), (body.h / n as f32).floor());
    let cells = (0..n * n).map(|k| R::new(body.x + (k % n) as f32 * cw, body.y + (k / n) as f32 * chh, cw, chh).inset(1.0 * s, 1.0 * s).snap()).collect();
    (card, R::new(card.x, card.y, card.w, head), cells)
}

/// The icon of an app inside a medium or large folder, in its cell `c`.
pub(crate) fn big_icon(c: R, s: f32) -> R {
    let lh = (NAME_H * s).round();
    let isz = (ICON_IN * s).round().min(((c.h - lh - 3.0 * s) / 2.0).floor() * 2.0);
    let top = ((c.h - isz - lh - 1.0 * s) / 2.0).max(1.0).round();
    R::new((c.cx() - isz / 2.0).round(), c.y + top, isz, isz)
}

/// A medium (n = 2) or large (n = 3) folder: its name on top, then n x n cells: its first apps (each starts with
/// one click) and, when it holds more than fit, the "more" cell (it opens the folder; a click on the name opens it
/// too). A folder whose apps all fit shows them all (Sajjad 2026-12-01: no "more" cell with one small icon in its
/// corner). Sub-hits come before the card's own.
#[allow(clippy::too_many_arguments)]
fn folder_big(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, r: R, name: &str, apps: &[String], n: usize, gi: usize, ii: usize, hits: &mut Vec<(R, Hit)>, nav: &mut Vec<(R, Hit, u8)>, live: bool, s: f32) {
    let (card, head, cells) = big_cells(r, n, s);
    let hit = Hit::GItem(gi, ii);
    let hot = m.fx.get(&format!("fh:{name}"), if m.hover == Some(hit) { 1.0 } else { 0.0 }, 0.12);
    folder_glass(cv, t, card, hot, m.pressed == Some(hit), s);
    cv.glyph(g::FOLDER, R::new(card.x + 8.0 * s, head.y + 1.0 * s, 14.0 * s, head.h - 2.0 * s), 10.5 * s, t.accent);
    cv.text(name, R::new(card.x + 25.0 * s, head.y + 1.0 * s, card.w - 32.0 * s, head.h - 2.0 * s), 11.5 * s, 600, Align::Left, t.text);
    cv.line(card.x + 8.0 * s, head.b() - 0.5, card.r() - 8.0 * s, head.b() - 0.5, t.line.a(0.45), 1.0);
    let direct = if apps.len() > n * n { n * n - 1 } else { n * n };
    let lh = (NAME_H * s).round();
    for (k, &c) in cells.iter().enumerate() {
        if k < direct {
            let Some(id) = apps.get(k) else { continue };
            let sh = Hit::GSub(gi, ii, k);
            let sel = live && nav.len() == m.sel;
            plate(cv, t, m, c, sh, sel, 8.0 * s);
            let dip = if m.pressed == Some(sh) { 1.5 * s } else { 0.0 };
            let ir = big_icon(c, s);
            let nm = app_name(m, id);
            icon_or_letter(cv, t, m, icons, &format!("app:{id}"), &nm, R::new(ir.x, ir.y + dip, ir.w, ir.h), s);
            cv.text(&nm, R::new(c.x + 1.0 * s, ir.b() + 1.0 * s, c.w - 2.0 * s, lh), NAME_PX * s, 400, Align::Center, t.text);
            if live {
                hits.push((c, sh));
                nav.push((c, sh, 1));
            }
        } else {
            // the "more" cell: the next apps small
            let mh = Hit::GMore(gi, ii);
            let sel = live && nav.len() == m.sel;
            plate(cv, t, m, c, mh, sel, 8.0 * s);
            let rest: Vec<String> = apps.iter().skip(direct).cloned().collect();
            let b = big_icon(c, s);
            cv.fill_round(b.inset(-2.0 * s, -2.0 * s), 7.0 * s, if t.dark { t.lift.a(0.09) } else { t.tile });
            mini_icons(cv, t, m, icons, b, &rest, s);
            cv.text("More", R::new(c.x + 1.0 * s, b.b() + 1.0 * s, c.w - 2.0 * s, lh), NAME_PX * s, 500, Align::Center, t.text2);
            if live {
                hits.push((c, mh));
                nav.push((c, mh, 1));
            }
        }
    }
    if live {
        hits.push((card, hit));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_right(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, edit_k: f32, hits: &mut Vec<(R, Hit)>, nav: &mut Vec<(R, Hit, u8)>, s: f32) {
    let col = g.right;
    let score = crate::usage::scores();
    let have: HashSet<&str> = m.apps.iter().map(|a| a.id.as_str()).collect();
    let head = (SEC_HEAD * s).round();
    let gap = (SEC_GAP * s).round();
    let (glays, groups_h, new_h) = lay_groups(m, g.cols, g.ch, s);
    // 1. each section's size (the groups: no title of their own, only a small one in edit mode)
    let mut lays: Vec<Lay> = vec![];
    for key in m.cfg.start_shown() {
        let pad = (EDIT_PAD * s * edit_k).round();
        let (ids, hd, body): (Vec<String>, f32, f32) = match key.as_str() {
            SEC_FREQ => {
                let ids = crate::usage::top(&score, |k| have.contains(k), g.cols);
                let body = if ids.is_empty() { (EMPTY_H * s).round() } else { g.ch };
                (ids, head, body)
            }
            SEC_RECENT => {
                let ids: Vec<String> = m.new_apps.iter().filter(|(id, _)| have.contains(id.as_str())).map(|x| x.0.clone()).take(RECENT_MAX).collect();
                let body = if ids.is_empty() { (EMPTY_H * s).round() } else { ids.len().div_ceil(2) as f32 * (REC_H * s).round() };
                (ids, head, body)
            }
            _ => (vec![], (head * edit_k).round(), groups_h + new_h),
        };
        // an empty Frequent or Recently added shows only in edit mode (as a drop-less outline)
        if ids.is_empty() && key != SEC_PINNED && !m.start_edit {
            continue;
        }
        lays.push(Lay { key, ids, y: 0.0, h: hd + body + 2.0 * pad, head: hd, body, pad });
    }
    // hidden sections wait at the top in edit mode (shown again with a click)
    let hidden = m.cfg.start_hidden.clone();
    let hid_h = if hidden.is_empty() { 0.0 } else { ((SEC_HEAD + 40.0) * s * edit_k).round() };
    let lead = if hid_h > 0.0 { (hid_h + gap * edit_k).round() } else { 0.0 };
    // 2. their places: a section carried by its handle leaves its place, the others open a gap where it would land
    let carried = m.secdrag.clone().filter(|d| d.moved && d.key != SEC_ALL);
    let ci = carried.as_ref().and_then(|d| lays.iter().position(|l| l.key == d.key));
    if let (Some(d), Some(ci)) = (&carried, ci) {
        let ch = lays[ci].h;
        let centre = d.y - d.grab.1 - col.y + m.sec_scroll + ch / 2.0;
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
        let (mut y, mut k) = (lead, 0);
        for i in 0..lays.len() {
            if i == ci {
                continue;
            }
            if k == to {
                y += ch + gap;
            }
            lays[i].y = y;
            y += lays[i].h + gap;
            k += 1;
        }
        lays[ci].y = d.y - d.grab.1 - col.y + m.sec_scroll;
    } else {
        let mut y = lead;
        for l in lays.iter_mut() {
            l.y = y;
            y += l.h + gap;
        }
    }
    let total = lead + lays.iter().map(|l| l.h).sum::<f32>() + gap * lays.len().saturating_sub(1) as f32;
    let max = (total - col.h).max(0.0);
    // at the end of the column while something is carried: it slides on to show the room for a new group
    if new_h > 0.0 && m.sec_target >= (max - new_h).max(0.0) - 1.0 {
        m.sec_target = max;
    }
    m.sec_target = m.sec_target.clamp(0.0, max);
    m.sec_scroll = m.sec_scroll.clamp(0.0, max);
    let scroll = m.sec_scroll.round();
    for (i, l) in lays.iter_mut().enumerate() {
        let k = format!("sy:{}", l.key);
        if Some(i) == ci {
            m.fx.snap(&k, l.y);
        } else {
            l.y = m.fx.get(&k, l.y, 0.18).round();
        }
    }
    // 3. drawing, clipped to the column
    cv.clip(col);
    m.start_secs.clear();
    m.start_grps.clear();
    m.new_group_r = None;
    for (si, l) in lays.iter().enumerate() {
        let sy = col.y + l.y - scroll;
        if Some(si) == ci {
            m.start_secs.push(SecDrawn { key: l.key.clone(), ids: l.ids.clone(), r: R::new(col.x, sy, col.w, l.h), grid: None });
            continue;
        }
        draw_section(cv, t, m, icons, g, l, si, sy, edit_k, false, &glays, hits, nav, s);
    }
    if hid_h > 0.0 {
        let hy = col.y - scroll;
        let layer = edit_k < 0.999 && cv.push_opacity(R::new(col.x, hy, col.w, hid_h), edit_k);
        heading(cv, t, R::new(col.x + 6.0 * s, hy, col.w, (SEC_HEAD * s).round()), "Hidden", s);
        let mut x = col.x + 2.0 * s;
        let mut y = hy + (SEC_HEAD * s).round();
        let ph = (30.0 * s).round();
        for (k, key) in hidden.iter().enumerate() {
            let label = sec_title(key);
            let w = (cv.measure(&label, 12.5 * s, 500) + 40.0 * s).round();
            if x > col.x + 2.0 * s && x + w > col.r() {
                x = col.x + 2.0 * s;
                y += ph + 6.0 * s;
            }
            let r = R::new(x, y, w, ph).snap();
            let hk = m.fx.get(&format!("hid:{k}"), if m.hover == Some(Hit::SecShow(k)) || m.pressed == Some(Hit::SecShow(k)) { 1.0 } else { 0.0 }, 0.12);
            cv.fill_round(r, r.h / 2.0, t.tile);
            cv.stroke_round_dots(r, r.h / 2.0, t.text3.a(0.7), 1.2 * s);
            if hk > 0.001 {
                cv.fill_round(r, r.h / 2.0, t.hover.a(t.hover.3 * hk));
            }
            cv.glyph(g::ADD, R::new(r.x + 9.0 * s, r.y, 14.0 * s, r.h), 10.0 * s, t.accent);
            cv.text(&label, R::new(r.x + 27.0 * s, r.y, r.w - 32.0 * s, r.h), 12.5 * s, 500, Align::Left, t.text2);
            if edit_k > 0.5 && r.y >= col.y && r.b() <= col.b() {
                hits.push((r, Hit::SecShow(k)));
            }
            x += w + 6.0 * s;
        }
        if layer {
            cv.pop_layer();
        }
    }
    if let Some(ci) = ci {
        let l = &lays[ci];
        let sy = col.y + l.y - scroll;
        draw_section(cv, t, m, icons, g, l, ci, sy, edit_k, true, &glays, hits, nav, s);
    }
    cv.unclip();
    // a thin scroll mark
    if total > col.h + 1.0 {
        let track = R::new(col.r() - 3.0 * s, col.y + 2.0 * s, 3.0 * s, col.h - 4.0 * s);
        let th = (track.h * col.h / total).max(24.0 * s);
        let pos = if max > 0.0 { scroll / max } else { 0.0 };
        cv.fill_round(R::new(track.x, track.y + (track.h - th) * pos, track.w, th), 1.5 * s, t.text3.a(0.5));
    }
}

/// One section at screen y `sy`: its heading (a handle and, but for the groups, a hide button in edit mode), then
/// Frequent's tiles, Recently added's rows or the groups. `lifted`: carried by its handle (drawn over the others,
/// no hits).
#[allow(clippy::too_many_arguments)]
fn draw_section(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, l: &Lay, si: usize, sy: f32, edit_k: f32, lifted: bool, glays: &[GLay], hits: &mut Vec<(R, Hit)>, nav: &mut Vec<(R, Hit, u8)>, s: f32) {
    let col = g.right;
    let card = R::new(col.x, sy, col.w - 2.0 * s, l.h);
    let visible = card.b() >= col.y && card.y <= col.b();
    let key = l.key.clone();
    if lifted {
        cv.shadow(card, 16.0 * s, 6.0 * s, 18.0 * s, 0.3);
        cv.fill_round(card, 16.0 * s, t.solid.mix(t.accent, 0.12).a(0.97));
        cv.stroke_round(card, 16.0 * s, t.accent.a(0.6), 1.0);
    } else if edit_k > 0.001 && visible {
        cv.fill_round(card, 16.0 * s, t.tile.a(t.tile.3 * 0.8 * edit_k));
        cv.stroke_round(card, 16.0 * s, t.tile_border.a(t.tile_border.3 * edit_k), 1.0);
    }
    let hx = col.x + l.pad + 4.0 * s;
    let hr = R::new(col.x, sy + l.pad, col.w, l.head);
    let mut sec_hits: Vec<(R, Hit)> = vec![];
    let ek = if lifted { 1.0 } else { edit_k };
    if visible && l.head > 0.5 {
        let layer = key == SEC_PINNED && ek < 0.999 && cv.push_opacity(hr, ek);
        if ek > 0.001 {
            let gr = R::new(hx - 2.0 * s, hr.y + 2.0 * s, 26.0 * s, hr.h - 4.0 * s).snap();
            let hk = m.fx.get(&format!("grip:{key}"), if m.hover == Some(Hit::SecGrip(si)) || m.pressed == Some(Hit::SecGrip(si)) || lifted { 1.0 } else { 0.0 }, 0.12);
            if hk > 0.001 {
                cv.fill_round(gr, 8.0 * s, t.hover.a(t.hover.3 * hk));
            }
            cv.glyph(GRIP, gr, 13.0 * s, t.text2.a(ek));
            sec_hits.push((gr, Hit::SecGrip(si)));
        }
        let tx = hx + (30.0 * s * ek).round();
        let title = sec_title(&key);
        let tw = (cv.measure(&title, 12.5 * s, 600) + 12.0 * s).min(col.w * 0.6);
        heading(cv, t, R::new(tx, hr.y, tw, hr.h), &title, s);
        // Frequent and Recently added can be hidden; the groups cannot
        if ek > 0.001 && key != SEC_PINNED {
            let b = (24.0 * s).round();
            let xr = R::new(hr.r() - l.pad - b - 6.0 * s, hr.cy() - b / 2.0, b, b).snap();
            let hk = m.fx.get(&format!("hide:{key}"), if m.hover == Some(Hit::SecHide(si)) || m.pressed == Some(Hit::SecHide(si)) { 1.0 } else { 0.0 }, 0.12);
            cv.fill_round(xr, b / 2.0, t.hover.a(t.hover.3 * hk));
            if m.pressed == Some(Hit::SecHide(si)) {
                cv.fill_round(xr, b / 2.0, t.press);
            }
            cv.glyph(g::CLOSE, xr, 10.0 * s, t.text2.a(ek));
            sec_hits.push((xr, Hit::SecHide(si)));
        }
        if layer {
            cv.pop_layer();
        }
        if key != SEC_PINNED {
            sec_hits.push((hr, Hit::SecHead(si)));
        }
    }
    let by = sy + l.pad + l.head;
    let body = R::new(col.x, by, col.w, l.body);
    let vis = R::new(col.x, by.max(col.y), col.w, (body.b().min(col.b()) - by.max(col.y)).max(0.0));
    let shows = |r: &R| r.y >= vis.y - 0.5 && r.b() <= vis.b() + 0.5 && vis.h > 0.0;
    match key.as_str() {
        SEC_PINNED => draw_groups(cv, t, m, icons, g, glays, R::new(col.x + l.pad, by, col.w - 2.0 * l.pad, l.body), lifted, hits, nav, s),
        _ if l.ids.is_empty() => {
            if visible {
                let r = R::new(col.x + l.pad + 4.0 * s, by + 4.0 * s, col.w - 2.0 * l.pad - 10.0 * s, l.body - 8.0 * s).snap();
                cv.stroke_round_dots(r, 12.0 * s, t.text3.a(0.6), 1.2 * s);
                let msg = if key == SEC_FREQ { "Apps you open often show here" } else { "Apps you install show here" };
                cv.text(msg, r, 12.0 * s, 400, Align::Center, t.text3);
            }
        }
        SEC_RECENT => {
            let cw = ((col.w - 2.0 * l.pad) / 2.0).floor();
            let rh = (REC_H * s).round();
            for (j, id) in l.ids.iter().enumerate() {
                let r = R::new(col.x + l.pad + (j % 2) as f32 * cw, by + (j / 2) as f32 * rh, cw - 4.0 * s, rh - 2.0 * s).snap();
                let hit = Hit::Tile(si, j);
                let sel = !lifted && nav.len() == m.sel;
                if !lifted {
                    nav.push((r, hit, 1));
                }
                if r.b() < col.y || r.y > col.b() {
                    continue;
                }
                plate(cv, t, m, r, hit, sel, 10.0 * s);
                let name = app_name(m, id);
                let isz = (28.0 * s).round();
                let dip = if m.pressed == Some(hit) { 1.0 * s } else { 0.0 };
                let ir = R::new(r.x + (10.0 * s).round(), (r.cy() - isz / 2.0).round() + dip, isz, isz);
                icon_or_letter(cv, t, m, icons, &format!("app:{id}"), &name, ir, s);
                let tx = ir.r() + 12.0 * s;
                let age = m.new_apps.iter().find(|x| &x.0 == id).map(|x| x.1).unwrap_or(0);
                cv.text(&name, R::new(tx, r.y + 6.0 * s, r.r() - tx - 8.0 * s, 19.0 * s), 13.0 * s, 500, Align::Left, t.text);
                cv.text(&installed_ago(age), R::new(tx, r.y + 25.0 * s, r.r() - tx - 8.0 * s, 17.0 * s), 11.5 * s, 400, Align::Left, t.text3);
                if !lifted && shows(&r) {
                    sec_hits.push((r, hit));
                }
            }
        }
        _ => {
            // Frequent: one row of tiles
            let cw = ((col.w - 2.0 * l.pad - 2.0 * s) / g.cols as f32).floor().min(g.cw);
            let gx = (col.x + l.pad).floor();
            cv.clip(body);
            for (i, id) in l.ids.iter().enumerate().take(g.cols) {
                let r = R::new(gx + i as f32 * cw, by, cw, g.ch).inset(1.0 * s, 1.0 * s).snap();
                let hit = Hit::Tile(si, i);
                let sel = !lifted && nav.len() == m.sel;
                if !lifted {
                    nav.push((r, hit, 1));
                }
                if r.b() < col.y || r.y > col.b() {
                    continue;
                }
                if !lifted && shows(&r) {
                    sec_hits.push((r, hit));
                }
                let name = app_name(m, id);
                tile(cv, t, m, icons, r, id, &name, hit, sel, s);
            }
            cv.unclip();
        }
    }
    if !lifted {
        // the tiles and buttons first: the heading's own hit last
        hits.extend(sec_hits.into_iter().filter(|(r, _)| r.y < col.b() && r.b() > col.y));
        m.start_secs.push(SecDrawn { key, ids: l.ids.clone(), r: card, grid: None });
    } else if let Some(d) = m.start_secs.get_mut(si) {
        d.r = card;
    }
}

/// The groups in `area` (its top is the first group's top): each title (a click renames it; a text box while it is
/// renamed), then its folders and apps on the cell grid, gliding to new places; the carried item's place shows as a
/// dashed cell of its size; while something is carried, the room below the last group takes it as a new group.
#[allow(clippy::too_many_arguments)]
fn draw_groups(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, glays: &[GLay], area: R, lifted: bool, hits: &mut Vec<(R, Hit)>, nav: &mut Vec<(R, Hit, u8)>, s: f32) {
    let col = g.right;
    let cols = g.cols;
    let cw = (area.w / cols as f32).floor().min(g.cw);
    let ch = g.ch;
    let gx = area.x.floor();
    let head = (GROUP_HEAD * s).round();
    let score = crate::usage::scores();
    let drag = m.sdrag.clone().filter(|d| d.moved);
    let merge_on = drag.as_ref().and_then(|d| d.merge_on());
    let live = !lifted;
    let mut groups_drawn: Vec<GroupDrawn> = vec![];
    for gl in glays {
        let top = area.y + gl.y;
        let gr = R::new(area.x, top, area.w, gl.h);
        let visible = gr.b() >= col.y && gr.y <= col.b();
        let over = drag.as_ref().is_some_and(|d| d.over.as_deref() == Some(format!("grp:{}", gl.gi).as_str()));
        let zk = m.fx.get(&format!("gz:{}", gl.gi), if over { 1.0 } else { 0.0 }, 0.14);
        if zk > 0.001 && visible {
            let zr = gr.inset(-4.0 * s, -2.0 * s);
            cv.fill_round(zr, 16.0 * s, t.accent.a(0.06 * zk));
            cv.stroke_round(zr, 16.0 * s, t.accent.a(0.4 * zk), 1.0);
        }
        // the title: a click renames it (a text box while typing)
        let renaming = m.rename_key.as_deref() == Some(format!("group:{}", gl.gi).as_str()) && m.renaming.is_some();
        let th = R::new(gx + 2.0 * s, top, area.w - 4.0 * s, head);
        if visible {
            if renaming {
                let size = 13.0 * s;
                let caret_on = m.caret;
                let ptr = m.fptr.take();
                if let Some(fld) = m.renaming.as_mut() {
                    let w = (cv.measure(&fld.text, size, 600) + 28.0 * s).max(180.0 * s).min(area.w * 0.7).round();
                    let f = R::new(th.x, th.y + 3.0 * s, w, th.h - 6.0 * s).snap();
                    cv.fill_round(f, 8.0 * s, t.field);
                    cv.stroke_round(f, 8.0 * s, t.accent.a(0.7), 1.0);
                    let view = R::new(f.x + 8.0 * s, f.y, f.w - 16.0 * s, f.h);
                    crate::ui::field_body(cv, t, fld, ptr, view, size, 600, t.text, false, true, caret_on, s);
                    if live {
                        hits.push((f, Hit::FolderName));
                    }
                }
            } else {
                let tw = (cv.measure(&gl.name, 13.0 * s, 600) + 18.0 * s).min(area.w * 0.7).round();
                let tr = R::new(th.x, th.y + 2.0 * s, tw, th.h - 4.0 * s).snap();
                let hk = m.fx.get(&format!("gt:{}", gl.gi), if m.hover == Some(Hit::GTitle(gl.gi)) { 1.0 } else { 0.0 }, 0.12);
                if hk > 0.001 {
                    cv.fill_round(tr, 8.0 * s, t.hover.a(t.hover.3 * hk));
                    // a pencil says the title can be typed over
                    cv.glyph(0xE70F, R::new(tr.r() + 2.0 * s, tr.y, 18.0 * s, tr.h), 10.0 * s, t.text3.a(hk));
                }
                if m.pressed == Some(Hit::GTitle(gl.gi)) {
                    cv.fill_round(tr, 8.0 * s, t.press);
                }
                cv.text(&gl.name, R::new(tr.x + 6.0 * s, tr.y, tr.w - 8.0 * s, tr.h), 13.0 * s, 600, Align::Left, t.text.a(0.92));
                let lx = (tr.r() + if hk > 0.001 { 22.0 * s } else { 8.0 * s }).round();
                if lx + 20.0 * s < th.r() {
                    cv.line(lx, th.cy().round() + 0.5, th.r() - 4.0 * s, th.cy().round() + 0.5, t.line.a(0.32), 1.0);
                }
                if live && tr.y >= col.y && tr.b() <= col.b() {
                    hits.push((tr, Hit::GTitle(gl.gi)));
                }
            }
        }
        let grid_y = top + head;
        let cell = |p: (usize, usize), sp: usize| R::new(gx + p.1 as f32 * cw, grid_y + p.0 as f32 * ch, cw * sp as f32, ch * sp as f32);
        // where each item rests (a drop lands by these), and the items drawn
        let rest: Vec<(String, R)> = gl.rest.iter().zip(&gl.rest_pos).map(|(x, p)| (x.clone(), cell(*p, span_of(m, x, cols)))).collect();
        let mut drawn_items: Vec<String> = vec![];
        for (x, p) in gl.shown.iter().zip(&gl.pos) {
            if x == HOLDER {
                let sp = drag.as_ref().map(|d| d.span).unwrap_or(1).min(cols);
                let r = cell(*p, sp).inset(3.0 * s, 3.0 * s).snap();
                let hk = m.fx.get(&format!("hold:{}", gl.gi), 1.0, 0.16);
                let r = R::new(r.x, r.y, r.w, r.h * (0.6 + 0.4 * hk));
                cv.fill_round(r, 10.0 * s, t.accent.a(0.08 * hk));
                cv.stroke_round_dots(r, 10.0 * s, t.accent.a(0.75 * hk), 1.4 * s);
                continue;
            }
            let ii = drawn_items.len();
            drawn_items.push(x.clone());
            let sp = span_of(m, x, cols);
            let r0 = cell(*p, sp);
            // it glides to a new place (in the block's own coordinates: also from one group to another)
            let kx = format!("gi:{x}:x");
            let ky = format!("gi:{x}:y");
            let ex = m.fx.get(&kx, r0.x - col.x, 0.2);
            let ey = m.fx.get(&ky, r0.y - area.y, 0.2);
            let r = R::new((col.x + ex).round(), (area.y + ey).round(), r0.w, r0.h);
            if r.b() < col.y || r.y > col.b() {
                // not on screen: still in the arrows' list
                if live {
                    nav.push((r0.inset(1.0 * s, 1.0 * s), Hit::GItem(gl.gi, ii), 1));
                }
                continue;
            }
            let rr = r.inset(1.0 * s, 1.0 * s).snap();
            crate::pages::landing_plate(cv, t, m, x, rr, s);
            let hit = Hit::GItem(gl.gi, ii);
            // resting on it with an app: the two make a folder (or it joins the folder): a ring
            let on = merge_on.is_some_and(|k| over && gl.rest.get(k) == Some(x));
            let mk = m.fx.get(&format!("gm:{x}"), if on { 1.0 } else { 0.0 }, 0.16);
            if mk > 0.001 {
                let ring = rr.inset(-2.0 * s * mk, -2.0 * s * mk);
                cv.fill_round(ring, 12.0 * s, t.accent.a(0.16 * mk));
                cv.stroke_round(ring, 12.0 * s, t.accent.a(0.85 * mk), 1.5 * s);
            }
            match x.strip_prefix(FOLDER) {
                Some(name) => {
                    let apps: Vec<String> = m.cfg.folder_shown(name, &score).into_iter().filter(|id| m.apps.iter().any(|a| a.id == *id)).collect();
                    let sz = m.cfg.fsize(name) as usize;
                    if sz == 0 || sp < 2 {
                        let sel = live && nav.len() == m.sel && drag.is_none();
                        if live {
                            nav.push((rr, hit, 1));
                        }
                        folder_small(cv, t, m, icons, rr, name, &apps, hit, sel, s);
                        if live {
                            hits.push((rr, hit));
                        }
                    } else {
                        folder_big(cv, t, m, icons, r, name, &apps, sp, gl.gi, ii, hits, nav, live && drag.is_none(), s);
                    }
                }
                None => {
                    let sel = live && nav.len() == m.sel && drag.is_none();
                    if live {
                        nav.push((rr, hit, 1));
                    }
                    let name = app_name(m, x);
                    tile(cv, t, m, icons, rr, x, &name, hit, sel, s);
                    if live {
                        hits.push((rr, hit));
                    }
                }
            }
        }
        groups_drawn.push(GroupDrawn { gi: gl.gi, r: R::new(area.x, top, area.w, gl.h), title: th, items: drawn_items, rest });
    }
    // the room below the last group: let go there, a new group
    if drag.is_some() {
        let y = area.y + glays.last().map(|g| g.y + g.h + (GROUP_GAP * s).round()).unwrap_or(0.0);
        let r = R::new(area.x + 4.0 * s, y, area.w - 8.0 * s, (head + ch * 0.75).round() - 6.0 * s).snap();
        let on = drag.as_ref().is_some_and(|d| d.over.as_deref() == Some("new"));
        let k = m.fx.get("newg", if on { 1.0 } else { 0.0 }, 0.14);
        let a = m.fx.get("newg:in", 1.0, 0.18);
        cv.fill_round(r, 16.0 * s, t.accent.a((0.04 + 0.08 * k) * a));
        cv.stroke_round_dots(r, 16.0 * s, t.accent.a((0.45 + 0.4 * k) * a), 1.4 * s);
        cv.glyph(g::ADD, R::new(r.cx() - 90.0 * s, r.y, 20.0 * s, r.h), 12.0 * s, t.accent.a(a));
        cv.text("Drop here for a new group", R::new(r.cx() - 66.0 * s, r.y, 220.0 * s, r.h), 12.5 * s, 500, Align::Left, t.text2.a(a));
        m.new_group_r = Some(r.inset(-4.0 * s, -6.0 * s));
    } else {
        m.fx.forget("newg:in");
    }
    if live {
        m.start_grps = groups_drawn;
        m.grp_origin = (col.x, area.y - m.sec_scroll);
    }
}

/// The open folder over the page (Sajjad 2026-12-01: a click on a small folder or a "more" cell opens it): the
/// page dims, a glass card rises with the folder's name (a click renames it) and all its apps, the most used first.
/// A click beside it closes it; an app carried out of it closes it too. Returns its hits and its arrows' list.
#[allow(clippy::too_many_arguments)]
fn draw_folder(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, area: R, g: &Geo, k: f32, s: f32) -> (Vec<(R, Hit)>, Vec<(R, Hit, u8)>) {
    let mut hits = vec![];
    let mut nav = vec![];
    // the name it had while it closes
    if let Some(n) = m.open_folder.clone() {
        m.fold_last = n;
    }
    let name = m.fold_last.clone();
    let score = crate::usage::scores();
    let apps: Vec<String> = m.cfg.folder_shown(&name, &score).into_iter().filter(|id| m.apps.iter().any(|a| a.id == *id)).collect();
    // the veil over the columns
    cv.fill_round(area.inset(-6.0 * s, -4.0 * s), 18.0 * s, if t.dark { t.sink.a(0.46 * k) } else { C(0.0, 0.0, 0.0, 0.16 * k) });
    // its tiles are roomier than the grid's cells (a bigger icon, two lines of name), still close together
    let cols = apps.len().clamp(3, 5);
    let cw = (94.0 * s).min((area.w - 56.0 * s) / cols as f32).floor();
    let ch = (84.0 * s).round();
    let _ = g;
    let rows = apps.len().div_ceil(cols).max(1);
    let head = (54.0 * s).round();
    let pad = (18.0 * s).round();
    let max_rows = ((area.h - head - 2.0 * pad - 24.0 * s) / ch).floor().max(1.0) as usize;
    let vis_rows = rows.min(max_rows);
    let w = (cols as f32 * cw + 2.0 * pad).round();
    let h = (head + vis_rows as f32 * ch + pad).round();
    let lift = ((1.0 - k) * 14.0 * s).round();
    let card = R::new((area.cx() - w / 2.0).round(), (area.y + (area.h - h) * 0.42).round() + lift, w, h);
    m.fold_r = card;
    let layer = k < 0.999 && cv.push_opacity(card.inset(-30.0 * s, -30.0 * s), k);
    let sw = 1.0_f32.max(s.floor());
    cv.shadow(card, 22.0 * s, 9.0 * s, 28.0 * s, if t.dark { 0.85 } else { 0.45 });
    cv.fill_round(card, 22.0 * s, if t.dark { t.solid.mix(t.lift, 0.13).a(0.98) } else { t.solid.mix(t.accent, 0.03).a(0.98) });
    if t.dark {
        cv.fill_round_vgrad_stops(card, 22.0 * s, &[
            (0.0, C(1.0, 1.0, 1.0, 0.08)),
            (0.25, C(1.0, 1.0, 1.0, 0.0)),
            (1.0, t.sink.a(0.20)),
        ]);
        cv.stroke_round_vgrad_stops(card.inset(sw, sw), (22.0 * s - sw).max(0.0), &[
            (0.0, C(1.0, 1.0, 1.0, 0.30)),
            (0.20, C(1.0, 1.0, 1.0, 0.12)),
            (0.85, C(0.0, 0.0, 0.0, 0.14)),
            (1.0, C(0.0, 0.0, 0.0, 0.28)),
        ], sw);
        cv.stroke_round(card, 22.0 * s, C(0.01, 0.02, 0.05, 0.52), sw);
    } else {
        cv.fill_round_vgrad_stops(card, 22.0 * s, &[
            (0.0, C(1.0, 1.0, 1.0, 0.48)),
            (0.30, C(1.0, 1.0, 1.0, 0.0)),
            (1.0, C(0.06, 0.12, 0.22, 0.05)),
        ]);
        cv.stroke_round_vgrad_stops(card.inset(sw, sw), (22.0 * s - sw).max(0.0), &[
            (0.0, C(1.0, 1.0, 1.0, 0.94)),
            (0.30, C(1.0, 1.0, 1.0, 0.35)),
            (1.0, C(0.06, 0.12, 0.22, 0.06)),
        ], sw);
        cv.stroke_round(card, 22.0 * s, C(0.06, 0.12, 0.22, 0.22), sw);
    }
    // close button in the top-right of the open folder card
    let cb = (26.0 * s).round();
    let close_r = R::new(card.r() - pad - cb + 4.0 * s, card.y + (head - cb) / 2.0, cb, cb).snap();
    if m.hover == Some(Hit::FOut) {
        cv.fill_round(close_r, cb / 2.0, t.hover);
    }
    cv.glyph(g::CLOSE, close_r, 10.0 * s, t.text2);
    hits.push((close_r, Hit::FOut));
    // the title: the folder's name; a click turns it into a text box
    let renaming = m.rename_key.as_deref() == Some(format!("{FOLDER}{name}").as_str()) && m.renaming.is_some();
    let tr0 = R::new(card.x + pad, card.y + 10.0 * s, card.w - 2.0 * pad, head - 16.0 * s);
    if renaming {
        let size = 15.0 * s;
        let caret_on = m.caret;
        let ptr = m.fptr.take();
        if let Some(fld) = m.renaming.as_mut() {
            let fw = (cv.measure(&fld.text, size, 600) + 36.0 * s).max(220.0 * s).min(tr0.w).round();
            let f = R::new((card.cx() - fw / 2.0).round(), tr0.y, fw, tr0.h).snap();
            cv.fill_round(f, 10.0 * s, t.field);
            cv.stroke_round(f, 10.0 * s, t.accent.a(0.7), 1.0);
            let view = R::new(f.x + 10.0 * s, f.y, f.w - 20.0 * s, f.h);
            crate::ui::field_body(cv, t, fld, ptr, view, size, 600, t.text, false, true, caret_on, s);
            hits.push((f, Hit::FolderName));
        }
    } else {
        let tw = (cv.measure(&name, 15.0 * s, 600) + 44.0 * s).min(tr0.w).round();
        let tr = R::new((card.cx() - tw / 2.0).round(), tr0.y, tw, tr0.h).snap();
        let hk = m.fx.get("fp:title", if m.hover == Some(Hit::FTitle) { 1.0 } else { 0.0 }, 0.12);
        if hk > 0.001 {
            cv.fill_round(tr, 10.0 * s, t.hover.a(t.hover.3 * hk));
        }
        if m.pressed == Some(Hit::FTitle) {
            cv.fill_round(tr, 10.0 * s, t.press);
        }
        cv.text(&name, R::new(tr.x + 10.0 * s, tr.y, tr.w - 34.0 * s, tr.h), 15.0 * s, 600, Align::Center, t.text);
        cv.glyph(0xE70F, R::new(tr.r() - 26.0 * s, tr.y, 18.0 * s, tr.h), 11.0 * s, t.text3.mix(t.accent, hk));
        hits.push((tr, Hit::FTitle));
    }
    // the apps (they scroll inside the card when there are many)
    let body = R::new(card.x + pad, card.y + head, cols as f32 * cw, vis_rows as f32 * ch);
    let max = ((rows - vis_rows) as f32 * ch).max(0.0);
    m.fold_scroll = m.fold_scroll.clamp(0.0, max);
    cv.clip(body);
    for (i, id) in apps.iter().enumerate() {
        let r = R::new(body.x + (i % cols) as f32 * cw, body.y + (i / cols) as f32 * ch - m.fold_scroll, cw, ch).inset(1.0 * s, 1.0 * s).snap();
        let hit = Hit::FApp(i);
        let sel = nav.len() == m.sel;
        nav.push((r, hit, 2));
        if r.b() < body.y || r.y > body.b() {
            continue;
        }
        let nm = app_name(m, id);
        tile(cv, t, m, icons, r, id, &nm, hit, sel, s);
        if r.y >= body.y - 1.0 && r.b() <= body.b() + 1.0 {
            hits.push((r, hit));
        }
    }
    cv.unclip();
    if max > 0.5 {
        let th = (body.h * body.h / (body.h + max)).max(24.0 * s);
        let ty = body.y + (body.h - th) * (m.fold_scroll / max);
        cv.fill_round(R::new(card.r() - 7.0 * s, ty, 3.0 * s, th), 1.5 * s, t.text3.a(0.5));
    }
    if layer {
        cv.pop_layer();
    }
    // the card's own glass takes a click (nothing happens); a click beside it closes the folder
    hits.push((card, Hit::FCard));
    hits.push((area.inset(-12.0 * s, -12.0 * s), Hit::FOut));
    (hits, nav)
}

#[allow(clippy::too_many_arguments)]
fn draw_list(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, edit_k: f32, hits: &mut Vec<(R, Hit)>, nav: &mut Vec<(R, Hit, u8)>, s: f32) {
    let col = g.list;
    let lifted = m.secdrag.as_ref().is_some_and(|d| d.moved && d.key == SEC_ALL);
    // a tint of its own (Sajjad 2026-12-01: the two parts visibly apart, not jarring)
    let tint = col.inset(-6.0 * s, -2.0 * s);
    // a refined recessed sidebar tint with a delicate rim so it separates cleanly in both dark and light themes
    cv.fill_round(tint, 14.0 * s, if t.dark { t.lift.a(0.045) } else { t.tile.mix(t.accent, 0.06).a(0.55) });
    cv.stroke_round(tint, 14.0 * s, if t.dark { t.lift.a(0.08) } else { t.tile_border.a(0.6) }, 1.0);
    if lifted {
        cv.shadow(col, 16.0 * s, 6.0 * s, 18.0 * s, 0.3);
        cv.fill_round(col, 16.0 * s, t.solid.mix(t.accent, 0.12).a(0.97));
        cv.stroke_round(col, 16.0 * s, t.accent.a(0.6), 1.0);
    } else if edit_k > 0.001 {
        cv.stroke_round(tint, 16.0 * s, t.tile_border.a(t.tile_border.3 * edit_k), 1.0);
    }
    let hr = R::new(col.x, col.y, col.w, (LIST_HEAD * s).round());
    let ek = if lifted { 1.0 } else { edit_k };
    let pad = (EDIT_PAD * s * ek).round();
    let hx = col.x + 4.0 * s + pad;
    if ek > 0.001 {
        let gr = R::new(hx - 2.0 * s, hr.y + 2.0 * s, 26.0 * s, hr.h - 4.0 * s).snap();
        let hk = m.fx.get("grip:all", if m.hover == Some(Hit::SecGrip(ALL_SEC)) || lifted { 1.0 } else { 0.0 }, 0.12);
        if hk > 0.001 {
            cv.fill_round(gr, 8.0 * s, t.hover.a(t.hover.3 * hk));
        }
        cv.glyph(GRIP, gr, 13.0 * s, t.text2.a(ek));
        hits.push((gr, Hit::SecGrip(ALL_SEC)));
        let b = (24.0 * s).round();
        let xr = R::new(hr.r() - pad - b - 6.0 * s, hr.cy() - b / 2.0, b, b).snap();
        let hk = m.fx.get("hide:all", if m.hover == Some(Hit::SecHide(ALL_SEC)) || m.pressed == Some(Hit::SecHide(ALL_SEC)) { 1.0 } else { 0.0 }, 0.12);
        cv.fill_round(xr, b / 2.0, t.hover.a(t.hover.3 * hk));
        if m.pressed == Some(Hit::SecHide(ALL_SEC)) {
            cv.fill_round(xr, b / 2.0, t.press);
        }
        cv.glyph(g::CLOSE, xr, 10.0 * s, t.text2.a(ek));
        hits.push((xr, Hit::SecHide(ALL_SEC)));
    }
    let tx = hx + (30.0 * s * ek).round();
    heading(cv, t, R::new(tx, hr.y, col.w - 80.0 * s, hr.h), "All apps", s);
    hits.push((hr, Hit::SecHead(ALL_SEC)));
    let list = R::new(col.x + pad, g.body.y, col.w - 2.0 * pad, g.body.h - pad).snap();
    let groups = app_groups(&m.apps);
    if m.letters {
        // the letter grid: every heading as a button
        let cols = 4;
        let cw = (list.w / cols as f32).floor();
        let chh = (42.0 * s).round();
        for (gi, (l, _)) in groups.iter().enumerate() {
            let r = R::new(list.x + (gi % cols) as f32 * cw, list.y + (gi / cols) as f32 * chh, cw, chh).inset(3.0 * s, 3.0 * s).snap();
            if r.b() > list.b() {
                break;
            }
            cv.fill_round(r, 10.0 * s, t.tile);
            if m.hover == Some(Hit::LetterPick(gi)) {
                cv.fill_round(r, 10.0 * s, t.hover);
            }
            if m.pressed == Some(Hit::LetterPick(gi)) {
                cv.fill_round(r, 10.0 * s, t.press);
            }
            cv.text(l, r, 15.0 * s, 600, Align::Center, t.accent);
            hits.push((r, Hit::LetterPick(gi)));
        }
        return;
    }
    let (lines, total) = list_lines(&groups, s);
    let max = (total - list.h).max(0.0);
    m.all_scroll = m.all_scroll.clamp(0.0, max);
    m.all_target = m.all_target.clamp(0.0, max);
    let scroll = m.all_scroll.round();
    let rh = (LIST_ROW * s).round();
    let lh = (LET_H * s).round();
    cv.clip(list);
    for ln in &lines {
        match *ln {
            LLine::Head(gi, y) => {
                let y = list.y + y - scroll;
                if y + lh < list.y || y > list.b() {
                    continue;
                }
                let r = R::new(list.x + 4.0 * s, y + 3.0 * s, 36.0 * s, lh - 6.0 * s).snap();
                if m.hover == Some(Hit::Letter(gi)) {
                    cv.fill_round(r, 8.0 * s, t.hover);
                }
                if m.pressed == Some(Hit::Letter(gi)) {
                    cv.fill_round(r, 8.0 * s, t.press);
                }
                cv.text(&groups[gi].0, r, 13.5 * s, 600, Align::Center, t.accent);
                if y >= list.y - 1.0 && y + lh <= list.b() + 1.0 {
                    hits.push((r, Hit::Letter(gi)));
                }
            }
            LLine::App(ai, y) => {
                let r = R::new(list.x, list.y + y - scroll, list.w - 6.0 * s, rh).snap();
                let hit = Hit::AllApp(ai);
                let sel = !lifted && nav.len() == m.sel && m.sdrag.as_ref().is_none_or(|d| !d.moved);
                nav.push((r, hit, 0));
                if r.b() < list.y || r.y > list.b() {
                    continue;
                }
                let Some(a) = m.apps.get(ai).cloned() else { continue };
                plate(cv, t, m, r, hit, sel, 10.0 * s);
                let isz = (24.0 * s).round();
                let dip = if m.pressed == Some(hit) { 1.0 * s } else { 0.0 };
                let ir = R::new(r.x + (8.0 * s).round() + dip, (r.cy() - isz / 2.0).round(), isz, isz);
                icon_or_letter(cv, t, m, icons, &format!("app:{}", a.id), &a.name, ir, s);
                cv.text(&a.name, R::new(ir.r() + 11.0 * s, r.y, r.r() - ir.r() - 16.0 * s, r.h), 13.0 * s, 400, Align::Left, t.text);
                let vis = R::new(r.x, r.y.max(list.y), r.w, r.b().min(list.b()) - r.y.max(list.y));
                if vis.h > rh * 0.5 && !lifted {
                    hits.push((vis, hit));
                }
            }
        }
    }
    cv.unclip();
    if total > list.h {
        let track = R::new(list.r() - 3.0 * s, list.y + 2.0 * s, 3.0 * s, list.h - 4.0 * s);
        let th = (track.h * list.h / total).max(24.0 * s);
        let pos = if max > 0.0 { scroll / max } else { 0.0 };
        cv.fill_round(R::new(track.x, track.y + (track.h - th) * pos, track.w, th), 1.5 * s, t.text3.a(0.5));
    }
}

/// The item under the pointer while it is carried: lifted (a shadow, a little bigger). An app over a drop place
/// turns to glass (the place is seen under it); resting on another app or a folder it shrinks a little (they join);
/// over the bar it fades. A folder is carried as its own face.
pub fn carried_tile(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, d: &SDrag, s: f32) {
    let mk = m.fx.get("sd:m", if d.merge_on().is_some() { 1.0 } else { 0.0 }, 0.16);
    let gk = m.fx.get("sd:g", if d.over.is_some() && matches!(d.at, DropAt::Gap { .. }) { 1.0 } else { 0.0 }, 0.16);
    let see = mk.max(gk * 0.6);
    let grow = (8.0 * mk - 3.0) * s;
    let r = R::new(d.x - d.grab.0, d.y - d.grab.1, d.size.0, d.size.1).inset(grow, grow);
    let a = if d.bar_at.is_some() { 0.6 } else { 1.0 };
    let pa = a * (1.0 - 0.7 * see);
    cv.shadow(r, 10.0 * s, 6.0 * s, 16.0 * s, 0.28 * pa);
    cv.fill_round(r, 10.0 * s, t.solid.mix(t.accent, 0.22).a(0.96 * pa));
    cv.stroke_round(r, 10.0 * s, t.tile_border.a(t.tile_border.3 * (1.0 + see)), 1.0);
    match d.id.strip_prefix(FOLDER) {
        Some(name) => {
            let score: HashMap<String, f64> = crate::usage::scores();
            let apps = m.cfg.folder_shown(name, &score);
            let lh = (NAME_H * s).round();
            let bw = (r.w.min(r.h - lh) * 0.72).clamp(28.0 * s, 96.0 * s).round();
            let b = R::new((r.cx() - bw / 2.0).round(), (r.y + (r.h - bw - lh - 2.0 * s) / 2.0).round(), bw, bw);
            folder_glass(cv, t, b, 0.0, false, s);
            mini_icons(cv, t, m, icons, b.inset((bw * 0.12).round(), (bw * 0.12).round()), &apps, s);
            cv.text(name, R::new(r.x + 2.0 * s, b.b() + 2.0 * s, r.w - 4.0 * s, lh), NAME_PX * s, 600, Align::Center, t.text.a(a));
        }
        None => {
            let (ir, nr, lines) = tile_parts(r, s);
            icon_or_letter(cv, t, m, icons, &format!("app:{}", d.id), &d.name, ir, s);
            let ta = a * (1.0 - see);
            if ta > 0.01 {
                if lines == 1 {
                    cv.text(&d.name, nr, NAME_PX * s, 500, Align::Center, t.text.a(ta));
                } else {
                    cv.text_wrap(&d.name, nr, NAME_PX * s, 500, t.text.a(ta), 2);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cell(x: f32, y: f32) -> R {
        R::new(x, y, 90.0, 90.0)
    }
    #[test]
    fn arrows_move_to_the_nearest() {
        // a list at the left (col 0), two rows of tiles at the right (col 1): 5 then 2
        let mut items: Vec<(R, u8)> = (0..5).map(|i| (cell(300.0 + i as f32 * 100.0, 0.0), 1)).collect();
        items.extend((0..2).map(|i| (cell(300.0 + i as f32 * 100.0, 100.0), 1)));
        items.extend((0..10).map(|i| (R::new(0.0, i as f32 * 36.0, 250.0, 36.0), 0)));
        let views = (R::new(0.0, 0.0, 250.0, 200.0), R::new(300.0, 0.0, 500.0, 400.0));
        assert_eq!(nav_step(&items, 0, Nav::Right, views), 1);
        assert_eq!(nav_step(&items, 1, Nav::Down, views), 6);
        assert_eq!(nav_step(&items, 4, Nav::Down, views), 6);
        assert_eq!(nav_step(&items, 6, Nav::Up, views), 1);
        assert_eq!(nav_step(&items, 0, Nav::Left, views), 8);
        assert_eq!(nav_step(&items, 5, Nav::Left, views), 11);
        assert_eq!(nav_step(&items, 7, Nav::Down, views), 8);
        assert_eq!(nav_step(&items, 9, Nav::Right, views), 0);
        assert_eq!(nav_step(&items, 0, Nav::Up, views), 0);
        assert_eq!(nav_step(&[], 3, Nav::Down, views), 0);
    }
    #[test]
    fn cells_hug_their_content() {
        // a normal Start page (860 wide, 18 px pads): eight cells of 72 x 62 to a row
        let mut m = Model::new(Config::default());
        let g = geo(&mut m, R::new(18.0, 74.0, 824.0, 560.0), 1.0);
        assert_eq!((g.cols, g.cw, g.ch), (8, 72.0, 62.0));
        // a small folder: its square and its name fill the cell's height but 3 px
        let cell = R::new(0.0, 0.0, g.cw, g.ch).inset(1.0, 1.0);
        let b = small_box(cell, 1.0);
        assert_eq!((b.w, b.h), (42.0, 42.0));
        assert!(cell.h - (b.h + NAME_H) <= 4.0);
        // an app's cell: icon, name and under 6 px of air above and below
        let (ir, nr, lines) = tile_parts(cell, 1.0);
        assert_eq!((ir.w, lines), (ICON_CELL, 1));
        assert!(ir.y - cell.y <= 6.0 && cell.b() - nr.b() <= 6.0, "{ir:?} {nr:?}");
        // a large folder is 3 x 3 cells (216 x 186: what a medium one took before), a medium one 2 x 2 (144 x 124)
        let (card, _, cells) = big_cells(R::new(0.0, 0.0, 3.0 * g.cw, 3.0 * g.ch), 3, 1.0);
        assert_eq!((card.w, card.h, cells.len()), (212.0, 182.0, 9));
        // its cells touch (2 px between two plates) and each holds its icon and name with a few px of air
        assert!(cells[1].x - cells[0].r() <= 2.0 && cells[3].y - cells[0].b() <= 2.0);
        for (n, r) in [(3usize, R::new(0.0, 0.0, 3.0 * g.cw, 3.0 * g.ch)), (2, R::new(0.0, 0.0, 2.0 * g.cw, 2.0 * g.ch))] {
            let (_, _, cells) = big_cells(r, n, 1.0);
            let c = cells[0];
            let ir = big_icon(c, 1.0);
            assert!(ir.w >= 26.0 && ir.y - c.y <= 5.0 && c.b() - (ir.b() + 1.0 + NAME_H) <= 5.0 && c.b() >= ir.b() + 1.0 + NAME_H, "{n}: {c:?} {ir:?}");
        }
    }

    #[test]
    fn one_column_list() {
        let apps: Vec<rtbcore::apps::App> = ["a1", "a2", "b1"].iter().map(|n| rtbcore::apps::App { name: n.to_string(), id: n.to_string(), ..Default::default() }).collect();
        let (lines, total) = list_lines(&app_groups(&apps), 1.0);
        assert_eq!(total, 2.0 * LET_H + 3.0 * LIST_ROW);
        assert_eq!(lines[2], LLine::App(1, LET_H + LIST_ROW));
    }
    #[test]
    fn groups_hold_the_carried_items_place() {
        let mut m = Model::new(Config::default());
        m.apps = ["a", "b", "c"].iter().map(|n| rtbcore::apps::App { name: n.to_string(), id: n.to_string(), ..Default::default() }).collect();
        m.cfg.start_groups = Some(vec![("G".into(), vec!["a".into(), "folder:F".into()])]);
        m.cfg.start_folders = vec![("F".into(), vec!["b".into(), "c".into()])];
        m.cfg.set_fsize("F", 2);
        let (gl, h, new_h) = lay_groups(&m, 5, 100.0, 1.0);
        // a (one cell) and a large folder (3 x 3) side by side: three rows
        assert_eq!(gl[0].pos, [(0, 0), (0, 1)]);
        assert_eq!(gl[0].rows, 3);
        assert_eq!(h, GROUP_HEAD + 300.0);
        assert_eq!(new_h, 0.0);
        // "a" carried before the folder of its own group: its place is held there, the rest lies without it
        let now = std::time::Instant::now();
        m.sdrag = Some(SDrag { id: "a".into(), name: "a".into(), src: Some("grp".into()), span: 1, x0: 0.0, y0: 0.0, x: 0.0, y: 0.0, grab: (0.0, 0.0), size: (90.0, 90.0), moved: true, over: Some("grp:0".into()), at: DropAt::Gap { at: 1, tail: true }, since: now, bar_at: None });
        let (gl, _, new_h) = lay_groups(&m, 5, 100.0, 1.0);
        assert_eq!(gl[0].rest, ["folder:F"]);
        assert_eq!(gl[0].shown, ["folder:F", HOLDER]);
        assert_eq!(gl[0].pos, [(0, 0), (0, 3)]);
        assert!(new_h > 0.0, "room for a new group while carrying");
    }
}
