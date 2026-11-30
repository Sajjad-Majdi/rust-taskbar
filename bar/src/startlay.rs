//! The Start page's home (0.4.16, Sajjad 2026-11-30): two columns.
//!   All apps: one A-Z column with letter headings that scrolls on its own (a heading opens the letter grid).
//!   The right column: sections in the user's order, each with a small heading: Frequent (one row of the apps used
//!   most), Pinned (the apps he pinned himself), Recently added (apps installed lately; gone when there are none)
//!   and one group per folder, open like Windows 10's tile groups. A group shows its first row; "Show all" (or a
//!   click on its heading) opens the rest in place. Big tiles, four or five to a row.
//! Edit mode (the pencil in the footer): every section, the All apps column too, shows a handle (drag it to a new
//! place) and a hide button; hidden sections wait at the end of the right column to be shown again; Reset layout
//! puts everything back. The layout lives in bar.json ("start_layout").
use crate::gfx::*;
use crate::model::*;
use crate::pages::{app_groups, drop_marks, heading, icon_or_letter, installed_ago, landing_plate, plate, Nav};
use crate::theme::Theme;
use crate::ui::*;
use std::collections::{HashMap, HashSet};

/// The All apps column in section hits (SecHead, SecGrip, SecHide).
pub const ALL_SEC: usize = 1000;
pub const LIST_ROW: f32 = 36.0;
pub const LIST_HEAD: f32 = 30.0;
const LET_H: f32 = 30.0;
const SEC_HEAD: f32 = 30.0;
const SEC_GAP: f32 = 12.0;
const REC_H: f32 = 48.0;
const EMPTY_H: f32 = 52.0;
/// Recently added shows this many apps (two rows of two)
pub const RECENT_MAX: usize = 4;
/// a tile column is at least this wide (four or five to a row)
const CELL_MIN: f32 = 100.0;
const EDIT_PAD: f32 = 8.0;
const GRIP: u32 = 0xE76F;
const CHEVRON_DOWN: u32 = 0xE70D;
/// how far the two tiles next to a drop mark move aside
const PART: f32 = 12.0;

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

/// Where the two columns are (page coordinates) and the size of a tile.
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

/// The columns in the middle part `area`, eased while the All apps column comes, goes or changes sides.
pub fn geo(m: &mut Model, area: R, s: f32) -> Geo {
    let shown = !m.cfg.start_hidden.iter().any(|k| k == SEC_ALL);
    let carried = m.secdrag.clone().filter(|d| d.moved && d.key == SEC_ALL);
    let right_side = match &carried {
        Some(d) => d.to == 1,
        None => m.cfg.start_all_right,
    };
    let ak = m.fx.get("st:all", if shown { 1.0 } else { 0.0 }, 0.22);
    let side = m.fx.get("st:side", if right_side { 1.0 } else { 0.0 }, 0.22);
    let gap = (18.0 * s).round();
    let lw_full = (area.w * 0.32).clamp(210.0 * s, 264.0 * s).round();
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
    // the tiles in a row stay as many while the column moves (no reflow): counted with All apps shown
    let rw_shown = area.w - lw_full - gap;
    let cols = ((rw_shown / (CELL_MIN * s)).floor() as usize).clamp(4, 5);
    let cw = (rw / cols as f32).floor();
    let ch = (cw * 0.9).clamp(84.0 * s, 104.0 * s).round();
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
    rows: usize,
    open_k: f32,
}

/// The sections shown with their apps (as they show): Frequent from use, Recently added from the installs, the
/// groups as stored (most used first unless arranged by hand). Apps that are no longer installed drop out.
fn section_apps(m: &Model, cols: usize, score: &HashMap<String, f64>) -> Vec<(String, Vec<String>)> {
    let have: HashSet<&str> = m.apps.iter().map(|a| a.id.as_str()).collect();
    m.cfg
        .start_shown()
        .into_iter()
        .map(|key| {
            let ids: Vec<String> = match key.as_str() {
                SEC_FREQ => crate::usage::top(score, |k| have.contains(k), cols),
                SEC_RECENT => m.new_apps.iter().filter(|(id, _)| have.contains(id.as_str())).map(|x| x.0.clone()).take(RECENT_MAX).collect(),
                k => m.cfg.group_shown(k, score).into_iter().filter(|id| have.contains(id.as_str())).collect(),
            };
            (key, ids)
        })
        .collect()
}

/// The home view in the middle part `area`: the right column, then All apps. Returns its hits and where the
/// selection is.
pub fn draw_home(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, area: R, s: f32) -> (Vec<(R, Hit)>, Option<R>) {
    let mut hits = vec![];
    let mut nav: Vec<(R, Hit, u8)> = vec![];
    let edit_k = m.fx.get("st:edit", if m.start_edit { 1.0 } else { 0.0 }, 0.2);
    let g = geo(m, area, s);
    draw_right(cv, t, m, icons, &g, edit_k, &mut hits, &mut nav, s);
    if g.list.w > 1.0 {
        draw_list(cv, t, m, icons, &g, edit_k, &mut hits, &mut nav, s);
    }
    m.start_cols = (g.body, g.right);
    let sel = nav.get(m.sel).map(|x| x.0).filter(|r| {
        let v = if nav[m.sel].2 == 0 { g.body } else { g.right };
        r.y >= v.y - 1.0 && r.b() <= v.b() + 1.0
    });
    m.start_nav = nav;
    (hits, sel)
}

/// A big app tile: the icon over its name (two lines at most).
#[allow(clippy::too_many_arguments)]
fn tile(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, r: R, id: &str, name: &str, hit: Hit, sel: bool, s: f32) {
    plate(cv, t, m, r, hit, sel, 14.0 * s);
    let dip = if m.pressed == Some(hit) { 1.0 * s } else { 0.0 };
    let isz = if r.w >= 88.0 * s { (40.0 * s).round() } else { (32.0 * s).round() };
    let top = ((r.h - isz - 32.0 * s) / 2.0).max(6.0 * s).round();
    let ir = R::new((r.cx() - isz / 2.0).round(), r.y + top + dip, isz, isz);
    icon_or_letter(cv, t, m, icons, &format!("app:{id}"), name, ir, s);
    cv.text_wrap(name, R::new(r.x + 4.0 * s, ir.b() + 6.0 * s, r.w - 8.0 * s, 34.0 * s), 12.5 * s, 400, t.text, 2);
}

/// The app's name (or the last part of its id).
fn app_name(m: &Model, id: &str) -> String {
    m.apps.iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_else(|| lost_pin_name(id))
}

#[allow(clippy::too_many_arguments)]
fn draw_right(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, edit_k: f32, hits: &mut Vec<(R, Hit)>, nav: &mut Vec<(R, Hit, u8)>, s: f32) {
    let col = g.right;
    let score = crate::usage::scores();
    let secs = section_apps(m, g.cols, &score);
    let dragging = m.sdrag.as_ref().is_some_and(|d| d.moved);
    let head = (SEC_HEAD * s).round();
    let gap = (SEC_GAP * s).round();
    // 1. each section's size
    let mut lays: Vec<Lay> = vec![];
    for (key, ids) in secs {
        let empty = ids.is_empty();
        // an empty section shows only in edit mode (and an empty group while an app is carried: it can be dropped
        // there); else it is not there at all (Recently added with nothing new, Frequent before any use)
        if empty && !(m.start_edit || (dragging && is_group(&key))) {
            continue;
        }
        let n = ids.len();
        let rows = if key == SEC_RECENT { n.div_ceil(2) } else { n.div_ceil(g.cols) }.max(1);
        let can_open = is_group(&key) && rows > 1;
        let open = can_open && m.sec_open.contains(&key) && !m.start_edit;
        let open_k = m.fx.get(&format!("op:{key}"), if open { 1.0 } else { 0.0 }, 0.24);
        let body = if empty {
            (EMPTY_H * s).round()
        } else if key == SEC_RECENT {
            rows as f32 * (REC_H * s).round()
        } else if key == SEC_FREQ {
            g.ch
        } else {
            (g.ch * (1.0 + (rows as f32 - 1.0) * open_k)).round()
        };
        let pad = (EDIT_PAD * s * edit_k).round();
        lays.push(Lay { key, ids, y: 0.0, h: head + body + 2.0 * pad, head, body, pad, rows, open_k });
    }
    // hidden sections wait at the top in edit mode (shown again with a click)
    let hidden = m.cfg.start_hidden.clone();
    let hid_h = if hidden.is_empty() { 0.0 } else { ((SEC_HEAD + 40.0) * s * edit_k).round() };
    let lead = if hid_h > 0.0 { (hid_h + gap * edit_k).round() } else { 0.0 };
    // 2. their places: a section carried by its handle leaves its place, and the others open a gap where it
    // would land
    let carried = m.secdrag.clone().filter(|d| d.moved && d.key != SEC_ALL);
    let ci = carried.as_ref().and_then(|d| lays.iter().position(|l| l.key == d.key));
    if let (Some(d), Some(ci)) = (&carried, ci) {
        let ch = lays[ci].h;
        let centre = d.y - d.grab.1 - col.y + m.sec_scroll + ch / 2.0;
        let mut y = lead;
        let mut to = 0;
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
        let mut y = lead;
        let mut k = 0;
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
    // the same whether a section is carried or not: every section and the gaps between
    let total = lead + lays.iter().map(|l| l.h).sum::<f32>() + gap * lays.len().saturating_sub(1) as f32;
    let max = (total - col.h).max(0.0);
    m.sec_target = m.sec_target.clamp(0.0, max);
    m.sec_scroll = m.sec_scroll.clamp(0.0, max);
    let scroll = m.sec_scroll.round();
    // eased places (a section that moves glides); the carried one follows the pointer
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
    for (si, l) in lays.iter().enumerate() {
        let sy = col.y + l.y - scroll;
        let lifted = Some(si) == ci;
        if lifted {
            // drawn last, over the others
            m.start_secs.push(SecDrawn { key: l.key.clone(), ids: l.ids.clone(), r: R::new(col.x, sy, col.w, l.h), grid: None });
            continue;
        }
        draw_section(cv, t, m, icons, g, l, si, sy, edit_k, false, hits, nav, s);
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
        draw_section(cv, t, m, icons, g, l, ci, sy, edit_k, true, hits, nav, s);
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

/// One section at screen y `sy`: its heading (a handle and a hide button in edit mode, "Show all" on a group of
/// more than one row), its tiles or rows. `lifted`: it is carried by its handle (drawn over the others, no hits).
#[allow(clippy::too_many_arguments)]
fn draw_section(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, l: &Lay, si: usize, sy: f32, edit_k: f32, lifted: bool, hits: &mut Vec<(R, Hit)>, nav: &mut Vec<(R, Hit, u8)>, s: f32) {
    let col = g.right;
    let card = R::new(col.x, sy, col.w - 2.0 * s, l.h);
    let visible = card.b() >= col.y && card.y <= col.b();
    let key = l.key.clone();
    let drag = m.sdrag.clone().filter(|d| d.moved);
    // the group a carried app is over: it lights up
    let over = drag.as_ref().is_some_and(|d| d.over.as_deref() == Some(key.as_str()));
    let zk = m.fx.get(&format!("gz:{key}"), if over { 1.0 } else { 0.0 }, 0.14);
    if lifted {
        cv.shadow(card, 16.0 * s, 6.0 * s, 18.0 * s, 0.3);
        cv.fill_round(card, 16.0 * s, t.solid.mix(t.accent, 0.12).a(0.97));
        cv.stroke_round(card, 16.0 * s, t.accent.a(0.6), 1.0);
    } else if edit_k > 0.001 && visible {
        cv.fill_round(card, 16.0 * s, t.tile.a(t.tile.3 * 0.8 * edit_k));
        cv.stroke_round(card, 16.0 * s, t.tile_border.a(t.tile_border.3 * edit_k), 1.0);
    }
    if zk > 0.001 {
        cv.fill_round(card, 16.0 * s, t.accent.a(0.07 * zk));
        cv.stroke_round(card, 16.0 * s, t.accent.a(0.45 * zk), 1.0 + 0.5 * s * zk);
    }
    let hx = col.x + l.pad + 4.0 * s;
    let hr = R::new(col.x, sy + l.pad, col.w, l.head);
    let mut sec_hits: Vec<(R, Hit)> = vec![];
    // the heading: handle, name (a text box while it is renamed), and at the right "Show all" or the hide button
    if visible {
        let ek = if lifted { 1.0 } else { edit_k };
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
        let renaming = key.strip_prefix(FOLDER).is_some_and(|n| m.rename_key.as_deref() == Some(n)) && m.renaming.is_some();
        let title = sec_title(&key);
        if renaming {
            let size = 13.0 * s;
            let caret_on = m.caret;
            let ptr = m.fptr.take();
            if let Some(fld) = m.renaming.as_mut() {
                let w = (cv.measure(&fld.text, size, 600) + 28.0 * s).max(170.0 * s).min(col.w * 0.6).round();
                let f = R::new(tx - 6.0 * s, hr.y + 2.0 * s, w, hr.h - 4.0 * s).snap();
                cv.fill_round(f, 8.0 * s, t.field);
                cv.stroke_round(f, 8.0 * s, t.accent.a(0.7), 1.0);
                let view = R::new(f.x + 8.0 * s, f.y, f.w - 16.0 * s, f.h);
                crate::ui::field_body(cv, t, fld, ptr, view, size, 600, t.text, false, true, caret_on, s);
                sec_hits.push((f, Hit::FolderName));
            }
        } else {
            let tw = (cv.measure(&title, 12.5 * s, 600) + 12.0 * s).min(col.w * 0.6);
            let tr = R::new(tx - 6.0 * s, hr.y + 3.0 * s, tw + 6.0 * s, hr.h - 6.0 * s);
            // a folder's name in edit mode: a click renames it
            if ek > 0.5 && key.starts_with(FOLDER) && !lifted {
                if m.hover == Some(Hit::SecName(si)) {
                    cv.fill_round(tr, 7.0 * s, t.hover);
                }
                sec_hits.push((tr, Hit::SecName(si)));
            }
            heading(cv, t, R::new(tx, hr.y, tw, hr.h), &title, s);
        }
        if ek > 0.001 {
            let b = (24.0 * s).round();
            let xr = R::new(hr.r() - l.pad - b - 6.0 * s, hr.cy() - b / 2.0, b, b).snap();
            let hk = m.fx.get(&format!("hide:{key}"), if m.hover == Some(Hit::SecHide(si)) || m.pressed == Some(Hit::SecHide(si)) { 1.0 } else { 0.0 }, 0.12);
            cv.fill_round(xr, b / 2.0, t.hover.a(t.hover.3 * hk));
            cv.glyph(g::CLOSE, xr, 10.0 * s, t.text2.a(ek));
            sec_hits.push((xr, Hit::SecHide(si)));
        }
        if l.rows > 1 && is_group(&key) && ek < 0.999 {
            let label = if l.open_k > 0.5 { "Show less" } else { "Show all" };
            let pw = (cv.measure(label, 12.0 * s, 500) + 36.0 * s).round();
            let ph = (24.0 * s).round();
            let pr = R::new(hr.r() - pw - 8.0 * s, hr.cy() - ph / 2.0, pw, ph).snap();
            let hk = m.fx.get(&format!("more:{key}"), if m.hover == Some(Hit::SecMore(si)) || m.hover == Some(Hit::SecHead(si)) || m.pressed == Some(Hit::SecMore(si)) { 1.0 } else { 0.0 }, 0.12);
            let a = 1.0 - ek;
            let layer = a < 0.999 && cv.push_opacity(pr, a);
            cv.fill_round(pr, ph / 2.0, t.tile);
            if hk > 0.001 {
                cv.fill_round(pr, ph / 2.0, t.hover.a(t.hover.3 * hk));
            }
            cv.text(label, R::new(pr.x + 11.0 * s, pr.y, pr.w - 30.0 * s, pr.h), 12.0 * s, 500, Align::Left, t.text2);
            // the chevron turns as the group opens
            let gk = l.open_k;
            let gr = R::new(pr.r() - 22.0 * s, pr.y, 14.0 * s, pr.h);
            cv.glyph(if gk > 0.5 { g::CHEVRON_UP } else { CHEVRON_DOWN }, gr, 9.0 * s, t.text2);
            if layer {
                cv.pop_layer();
            }
            if ek < 0.5 {
                sec_hits.push((pr, Hit::SecMore(si)));
            }
        }
        sec_hits.push((hr, Hit::SecHead(si)));
    }
    // the body
    let by = sy + l.pad + l.head;
    let body = R::new(col.x, by, col.w, l.body);
    let vis = R::new(col.x, by.max(col.y), col.w, (body.b().min(col.b()) - by.max(col.y)).max(0.0));
    let shows = |r: &R| r.y >= vis.y - 0.5 && r.b() <= vis.b() + 0.5 && vis.h > 0.0;
    let mut grid = None;
    if l.ids.is_empty() {
        if visible {
            let r = R::new(col.x + l.pad + 4.0 * s, by + 4.0 * s, col.w - 2.0 * l.pad - 10.0 * s, l.body - 8.0 * s).snap();
            cv.stroke_round_dots(r, 12.0 * s, t.text3.a(0.6), 1.2 * s);
        }
        if is_group(&key) {
            grid = Some(SGrid { x: col.x + l.pad, y: by, cw: g.cw, ch: l.body, n: 0, cols: g.cols });
        }
    } else if key == SEC_RECENT {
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
            let ir = R::new(r.x + (10.0 * s).round(), (r.cy() - isz / 2.0).round(), isz, isz);
            icon_or_letter(cv, t, m, icons, &format!("app:{id}"), &name, ir, s);
            let tx = ir.r() + 12.0 * s;
            let age = m.new_apps.iter().find(|x| &x.0 == id).map(|x| x.1).unwrap_or(0);
            cv.text(&name, R::new(tx, r.y + 6.0 * s, r.r() - tx - 8.0 * s, 19.0 * s), 13.0 * s, 500, Align::Left, t.text);
            cv.text(&installed_ago(age), R::new(tx, r.y + 25.0 * s, r.r() - tx - 8.0 * s, 17.0 * s), 11.5 * s, 400, Align::Left, t.text3);
            if !lifted && shows(&r) {
                sec_hits.push((r, hit));
            }
        }
    } else {
        // tiles: Frequent shows one row; a group its first row, the rest as it opens (the body grows, a curtain)
        let cols = g.cols;
        // in edit mode the card's padding takes a little of the row: the tiles narrow with it
        let cw = ((col.w - 2.0 * l.pad - 2.0 * s) / cols as f32).floor().min(g.cw);
        let gx = (col.x + l.pad + ((col.w - 2.0 * l.pad - cw * cols as f32) / 2.0).max(0.0)).floor();
        let n_all = if key == SEC_FREQ { l.ids.len().min(cols) } else { l.ids.len() };
        let n = if l.open_k > 0.01 { n_all } else { n_all.min(cols) };
        let gr = SGrid { x: gx, y: by, cw, ch: g.ch, n, cols };
        if is_group(&key) {
            grid = Some(gr);
        }
        let hole = drag.as_ref().filter(|d| d.src.as_deref() == Some(key.as_str())).and_then(|d| l.ids.iter().position(|x| *x == d.id));
        let gap = drag.as_ref().filter(|_| over).and_then(|d| d.gap(hole));
        let stay = over && drag.as_ref().is_some_and(|d| matches!(d.at, DropAt::Gap { at, .. } if SGrid::stays(at, hole)));
        let merge_on = drag.as_ref().filter(|_| over && key == SEC_PINNED).and_then(|d| d.merge_on());
        cv.clip(body);
        if is_group(&key) && !lifted {
            drop_marks(cv, t, m, &gr, &format!("g:{key}"), hole, gap, stay, s);
        }
        for (i, id) in l.ids.iter().enumerate().take(n) {
            let r0 = gr.cell(i).inset(3.0 * s, 2.0 * s).snap();
            let hit = Hit::Tile(si, i);
            let sel = !lifted && nav.len() == m.sel && drag.is_none();
            if !lifted && (i < cols || l.open_k >= 0.999) {
                nav.push((r0, hit, 1));
            }
            if r0.b() < col.y || r0.y > col.b() || r0.y > body.b() {
                continue;
            }
            if !lifted && shows(&r0) {
                sec_hits.push((r0, hit));
            }
            if hole == Some(i) {
                continue;
            }
            // a tile glides to a new place; the two next to a drop mark move aside
            let part = m.fx.get(&format!("t:{key}:{id}:n"), gr.part(i, gap) * PART * s, 0.16);
            let r = R::new((gx + m.fx.get(&format!("t:{key}:{id}:x"), r0.x - gx, 0.18) + part).round(), (by + m.fx.get(&format!("t:{key}:{id}:y"), r0.y - by, 0.18)).round(), r0.w, r0.h);
            landing_plate(cv, t, m, id, r, s);
            let mk = m.fx.get(&format!("t:{key}:{id}:m"), if merge_on == Some(i) { 1.0 } else { 0.0 }, 0.16);
            if mk > 0.001 {
                let rr = r.inset(-3.0 * s * mk, -3.0 * s * mk);
                cv.fill_round(rr, 15.0 * s, t.accent.a(0.18 * mk));
                cv.stroke_round(rr, 15.0 * s, t.accent.a(0.85 * mk), 1.5 * s);
            }
            let name = app_name(m, id);
            tile(cv, t, m, icons, r, id, &name, hit, sel, s);
        }
        cv.unclip();
    }
    if !lifted {
        // the tiles and buttons first: the heading's own hit last
        hits.extend(sec_hits.into_iter().filter(|(r, _)| r.y < col.b() && r.b() > col.y));
        m.start_secs.push(SecDrawn { key, ids: l.ids.clone(), r: card, grid });
    } else if let Some(d) = m.start_secs.get_mut(si) {
        d.r = card;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_list(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, g: &Geo, edit_k: f32, hits: &mut Vec<(R, Hit)>, nav: &mut Vec<(R, Hit, u8)>, s: f32) {
    let col = g.list;
    let lifted = m.secdrag.as_ref().is_some_and(|d| d.moved && d.key == SEC_ALL);
    if lifted {
        cv.shadow(col, 16.0 * s, 6.0 * s, 18.0 * s, 0.3);
        cv.fill_round(col, 16.0 * s, t.solid.mix(t.accent, 0.12).a(0.97));
        cv.stroke_round(col, 16.0 * s, t.accent.a(0.6), 1.0);
    } else if edit_k > 0.001 {
        cv.fill_round(col, 16.0 * s, t.tile.a(t.tile.3 * 0.8 * edit_k));
        cv.stroke_round(col, 16.0 * s, t.tile_border.a(t.tile_border.3 * edit_k), 1.0);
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
            if m.hover == Some(Hit::LetterPick(gi)) || m.pressed == Some(Hit::LetterPick(gi)) {
                cv.fill_round(r, 10.0 * s, t.hover);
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
                if m.hover == Some(Hit::Letter(gi)) || m.pressed == Some(Hit::Letter(gi)) {
                    cv.fill_round(r, 8.0 * s, t.hover);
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
                let ir = R::new(r.x + (8.0 * s).round(), (r.cy() - isz / 2.0).round(), isz, isz);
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

/// The app under the pointer while it is carried: lifted (a shadow, a little bigger). Over a drop mark it turns to
/// glass (the mark is seen under it); on a pinned tile (a new group) it shrinks a little; over the bar it fades.
pub fn carried_tile(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, d: &SDrag, s: f32) {
    let mk = m.fx.get("sd:m", if d.merge_on().is_some() && d.over.as_deref() == Some(SEC_PINNED) { 1.0 } else { 0.0 }, 0.16);
    let gk = m.fx.get("sd:g", if d.over.is_some() && matches!(d.at, DropAt::Gap { .. }) { 1.0 } else { 0.0 }, 0.16);
    let see = mk.max(gk);
    let grow = (7.0 * mk - 3.0) * s;
    let r = R::new(d.x - d.grab.0, d.y - d.grab.1, d.size.0, d.size.1).inset(grow, grow);
    let a = if d.bar_at.is_some() { 0.6 } else { 1.0 };
    let pa = a * (1.0 - 0.78 * see);
    cv.shadow(r, 14.0 * s, 6.0 * s, 16.0 * s, 0.28 * pa);
    cv.fill_round(r, 14.0 * s, t.solid.mix(t.accent, 0.22).a(0.96 * pa));
    cv.stroke_round(r, 14.0 * s, t.tile_border.a(t.tile_border.3 * (1.0 + see)), 1.0);
    let isz = (40.0 * s).round();
    let ir = R::new((r.cx() - isz / 2.0).round(), r.y + ((14.0 - 4.0 * mk) * s).round(), isz, isz);
    icon_or_letter(cv, t, m, icons, &format!("app:{}", d.id), &d.name, ir, s);
    let ta = a * (1.0 - see);
    if ta > 0.01 {
        cv.text_wrap(&d.name, R::new(r.x + 4.0 * s, ir.b() + 6.0 * s, r.w - 8.0 * s, 34.0 * s), 12.5 * s, 500, t.text.a(ta), 2);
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
        // from the far right of the first row down: the nearest of the short row
        assert_eq!(nav_step(&items, 4, Nav::Down, views), 6);
        assert_eq!(nav_step(&items, 6, Nav::Up, views), 1);
        // left of the first tile: the list, at about the same height (only rows that show)
        assert_eq!(nav_step(&items, 0, Nav::Left, views), 8);
        assert_eq!(nav_step(&items, 5, Nav::Left, views), 11);
        // the list: down, and right back into the tiles
        assert_eq!(nav_step(&items, 7, Nav::Down, views), 8);
        assert_eq!(nav_step(&items, 9, Nav::Right, views), 0);
        // up and down never leave their column
        assert_eq!(nav_step(&items, 0, Nav::Up, views), 0);
        assert_eq!(nav_step(&[], 3, Nav::Down, views), 0);
    }
    #[test]
    fn one_column_list() {
        let apps: Vec<rtbcore::apps::App> = ["a1", "a2", "b1"].iter().map(|n| rtbcore::apps::App { name: n.to_string(), id: n.to_string(), ..Default::default() }).collect();
        let (lines, total) = list_lines(&app_groups(&apps), 1.0);
        assert_eq!(total, 2.0 * LET_H + 3.0 * LIST_ROW);
        assert_eq!(lines[2], LLine::App(1, LET_H + LIST_ROW));
    }
}
