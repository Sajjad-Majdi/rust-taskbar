//! The Start page and the search page (v4, Sajjad's review round 3: rethought from zero, sharp, smooth).
//!
//! Start page (Start button or Win; beside the island it opens from), top to bottom:
//!   search field (typing or a click moves to the search page) · the home in two columns (startlay.rs: an A-Z
//!   All apps column, and Frequent, Pinned, Recently added and the open groups) · footer: the user on the left,
//!   the edit-layout pencil (and Reset layout while editing), Downloads, Settings and ONE small power button on
//!   the right (its menu: Lock, Sleep, Sign out, Restart, Shut down). Right-click on any app: an in-page menu.
//! Search page (search icon or typing; centre of the screen): field · scope chips (All, Apps, Files, Settings,
//!   Windows; Tab moves) · before typing: recent searches and recent files · while typing: the best match as a
//!   card with its actions, then groups; the selected row shows its quick actions as small buttons · nothing
//!   found: one row to search the web.
//! Every page rect is snapped to whole pixels, so text and icons land on the pixel grid (sharp at 100%).
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::*;
use rtbcore::apps::App;
use rtbcore::search::Hit as SHit;
use windows::Win32::Graphics::Direct2D::ID2D1Image;

pub const RECENT_N: usize = 6;
/// footer buttons: the taskbar's own Settings, Power (Sajjad 2026-12-01: no Downloads button; the gear opens the
/// taskbar settings)
pub const FOOT: [(u32, &str); 2] = [(g::SETTINGS, "Taskbar settings"), (g::POWER, "Power")];
/// the footer's power button
pub const FOOT_POWER: usize = 1;
pub const SCOPES: [&str; 5] = ["All", "Apps", "Files", "Settings", "Windows"];
const GLYPH_COPY: u32 = 0xE8C8;
/// a search result row
pub const ROW_H: f32 = 40.0;
/// the Start page's size at 100 % (a smaller screen gets less: the tiles shrink, nothing is cut off)
pub const START_W: f32 = 860.0;
pub const START_H: f32 = 720.0;
const GLYPH_EDIT: u32 = 0xE70F;

/// Every app on the Start page, group by group (a folder's apps where the folder is), installed ones only:
/// (id, name).
pub fn start_pins(m: &Model) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (_, items) in m.cfg.groups() {
        for p in items {
            let ids = match p.strip_prefix(FOLDER) {
                Some(name) => m.cfg.folder_apps(name),
                None => vec![p.clone()],
            };
            for id in ids {
                if let Some(a) = m.apps.iter().find(|a| a.id == id) {
                    out.push((a.id.clone(), a.name.clone()));
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// All apps: letter groups

const FA_ORDER: &str = "آابپتثجچحخدذرزژسشصضطظعغفقکگلمنوهی";

/// The heading an app name files under: "#" for digits and symbols, A-Z, or a Persian letter.
pub fn letter_of(name: &str) -> String {
    let Some(c) = name.chars().find(|c| c.is_alphanumeric()) else { return "#".into() };
    if c.is_ascii_alphabetic() {
        return c.to_ascii_uppercase().to_string();
    }
    if c.is_numeric() || c.is_ascii() {
        return "#".into();
    }
    let c = match c {
        'ك' => 'ک',
        'ي' | 'ى' => 'ی',
        'أ' | 'إ' => 'ا',
        x => x,
    };
    c.to_string()
}

fn letter_rank(l: &str) -> (u8, usize, String) {
    if l == "#" {
        return (0, 0, String::new());
    }
    let c = l.chars().next().unwrap_or(' ');
    if c.is_ascii_alphabetic() {
        return (1, c as usize, String::new());
    }
    match FA_ORDER.chars().position(|x| x == c) {
        Some(i) => (2, i, String::new()),
        None => (3, 0, l.to_string()),
    }
}

/// Apps in letter groups, each sorted by name: (heading, app indices).
pub fn app_groups(apps: &[App]) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    for (i, a) in apps.iter().enumerate() {
        let l = letter_of(&a.name);
        match groups.iter_mut().find(|g| g.0 == l) {
            Some(g) => g.1.push(i),
            None => groups.push((l, vec![i])),
        }
    }
    groups.sort_by_key(|g| letter_rank(&g.0));
    for g in &mut groups {
        g.1.sort_by_key(|&i| apps[i].name.to_lowercase());
    }
    groups
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nav {
    Left,
    Right,
    Up,
    Down,
}

// ---------------------------------------------------------------------------------------------------------------
// shared pieces

pub(crate) fn heading(cv: &Canvas, t: &Theme, r: R, text: &str, s: f32) {
    cv.text(text, R::new(r.x, r.y, r.w, r.h), 12.5 * s, 600, Align::Left, t.title);
}

/// The selection plate (it glides while `m.plate` is set) and the press effect.
pub(crate) fn plate(cv: &Canvas, t: &Theme, m: &Model, r: R, hit: Hit, selected: bool, rad: f32) {
    if selected {
        cv.fill_round(m.plate.unwrap_or(r), rad, t.hover);
    } else if m.hover == Some(hit) {
        cv.fill_round(r, rad, t.hover);
    }
    if m.pressed == Some(hit) {
        cv.fill_round(r, rad, t.hover);
    }
}

/// A small round icon button.
pub(crate) fn icon_button(cv: &Canvas, t: &Theme, m: &Model, r: R, glyph: u32, hit: Hit, c: C, s: f32) {
    if m.hover == Some(hit) || m.pressed == Some(hit) {
        cv.fill_round(r, r.h / 2.0, t.hover);
    }
    if m.pressed == Some(hit) {
        cv.fill_round(r, r.h / 2.0, t.hover);
    }
    cv.glyph(glyph, r, 13.0 * s, c);
}

/// A pill button with a label.
pub(crate) fn pill(cv: &Canvas, t: &Theme, m: &Model, r: R, label: &str, glyph: Option<(u32, bool)>, hit: Hit, s: f32) {
    cv.fill_round(r, r.h / 2.0, t.tile);
    cv.stroke_round(r, r.h / 2.0, t.tile_border, 1.0);
    if m.hover == Some(hit) || m.pressed == Some(hit) {
        cv.fill_round(r, r.h / 2.0, t.hover);
    }
    match glyph {
        // (glyph, at the end)
        Some((gl, true)) => {
            cv.text(label, R::new(r.x + 12.0 * s, r.y, r.w - 34.0 * s, r.h), 12.5 * s, 500, Align::Left, t.text);
            cv.glyph(gl, R::new(r.r() - 24.0 * s, r.y, 14.0 * s, r.h), 9.0 * s, t.text2);
        }
        Some((gl, false)) => {
            cv.glyph(gl, R::new(r.x + 8.0 * s, r.y, 14.0 * s, r.h), 9.0 * s, t.text2);
            cv.text(label, R::new(r.x + 26.0 * s, r.y, r.w - 34.0 * s, r.h), 12.5 * s, 500, Align::Left, t.text);
        }
        None => cv.text(label, r, 12.5 * s, 500, Align::Center, t.text),
    }
}

pub(crate) fn icon_or_letter(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, key: &str, name: &str, r: R, s: f32) {
    match icons.get(cv, m, key, r.w.round() as u32) {
        Some(b) => cv.bitmap(&b, r, 1.0),
        None => {
            cv.fill_round(r, r.w * 0.28, t.accent_soft);
            let l = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            cv.text(&l, r, r.w * 0.45, 600, Align::Center, t.accent);
            let _ = s;
        }
    }
}

/// The in-page menu (right-click, power), drawn over the page; returns its row hits.
pub fn draw_ctx(cv: &Canvas, t: &Theme, m: &Model, page: R, s: f32) -> (Option<R>, Vec<(R, Hit)>) {
    // the one closing fades and sinks toward where it came from (120 ms), never clickable
    if let Some((c, t0)) = &m.ctx_out {
        let k = 1.0 - (t0.elapsed().as_secs_f32() / (0.12 * crate::model::ANIM)).min(1.0);
        if k > 0.0 {
            let _ = ctx_card(cv, t, m, c, page, s, k * k);
        }
    }
    let Some(c) = &m.ctx else { return (None, vec![]) };
    // opening: it fades in and rises 8 px from its anchor (160 ms)
    let k = m.ctx_t0.map(|t0| 1.0 - (1.0 - (t0.elapsed().as_secs_f32() / (0.16 * crate::model::ANIM)).min(1.0)).powi(3)).unwrap_or(1.0);
    let (card, hits) = ctx_card(cv, t, m, c, page, s, k);
    (Some(card), hits)
}

/// One in-page menu card, `k` of the way in (0 hidden .. 1 in place).
fn ctx_card(cv: &Canvas, t: &Theme, m: &Model, c: &Ctx, page: R, s: f32, k: f32) -> (R, Vec<(R, Hit)>) {
    let rh = 34.0 * s;
    let sep = 9.0 * s;
    let pad = 6.0 * s;
    let lw = c.rows.iter().map(|(l, _, _)| cv.measure(l, 13.0 * s, 500)).fold(0.0, f32::max);
    let w = (lw + 64.0 * s).clamp(190.0 * s, 300.0 * s).round();
    let h = (pad * 2.0 + c.rows.iter().map(|r| if r.2 == CtxAct::Separator { sep } else { rh }).sum::<f32>()).round();
    let a = c.anchor;
    let x = if a.cx() > page.cx() { a.r() - w } else { a.x };
    let x = x.clamp(page.x + 8.0 * s, page.r() - 8.0 * s - w);
    let y = if a.y - h - 6.0 * s >= page.y + 8.0 * s { a.y - h - 6.0 * s } else { (a.b() + 6.0 * s).min(page.b() - 8.0 * s - h) };
    // it comes from its anchor's side: above the anchor it rises, below it drops in
    let dir = if y + h <= a.y + 1.0 { 1.0 } else { -1.0 };
    let off = ((1.0 - k) * 8.0 * s * dir).round();
    let card = R::new(x, y + off, w, h).snap();
    let layer = k < 0.999 && cv.push_opacity(card.inset(-24.0 * s, -24.0 * s), k);
    cv.shadow(card, 12.0 * s, 4.0 * s, 12.0 * s, t.shadow);
    cv.fill_round(card, 12.0 * s, t.solid);
    cv.fill_round(card, 12.0 * s, t.tile);
    cv.stroke_round(card, 12.0 * s, t.tile_border, 1.0);
    let mut hits = vec![];
    let mut ry = card.y + pad;
    for (i, (label, gl, act)) in c.rows.iter().enumerate() {
        if *act == CtxAct::Separator {
            cv.line(card.x + 10.0 * s, (ry + sep / 2.0).round() + 0.5, card.r() - 10.0 * s, (ry + sep / 2.0).round() + 0.5, t.line, 1.0);
            ry += sep;
            continue;
        }
        let r = R::new(card.x + pad, ry, card.w - 2.0 * pad, rh);
        let danger = matches!(act, CtxAct::Power("restart" | "shutdown" | "signout"));
        let armed = c.armed == Some(i);
        if armed {
            cv.fill_round(r, 8.0 * s, t.danger);
        } else if m.hover == Some(Hit::Ctx(i)) || m.pressed == Some(Hit::Ctx(i)) {
            cv.fill_round(r, 8.0 * s, t.hover);
        }
        let fg = if armed { C::hex(0xFFF5F5) } else { t.text };
        cv.glyph(*gl, R::new(r.x + 8.0 * s, r.y, 20.0 * s, r.h), 13.0 * s, if armed { fg } else if danger { t.danger } else { t.text2 });
        let text = if armed { format!("{label}?") } else { label.clone() };
        cv.text(&text, R::new(r.x + 38.0 * s, r.y, r.w - 44.0 * s, r.h), 13.0 * s, if armed { 600 } else { 500 }, Align::Left, fg);
        hits.push((r, Hit::Ctx(i)));
        ry += rh;
    }
    if layer {
        cv.pop_layer();
    }
    (card, hits)
}

// ---------------------------------------------------------------------------------------------------------------
// Start page

/// The Start page's size: START_W x START_H, or what the screen has beside its island (a smaller screen gets a
/// smaller page; its tiles shrink, nothing is cut off).
pub fn start_size(m: &Model, s: f32, w: f32, island: R) -> (f32, f32) {
    use crate::model::Edge;
    let h = if m.scr_h > 0.0 { m.scr_h } else { 1080.0 * s };
    let (aw, ah) = match m.pop_edge {
        _ if m.page_centre => (w - 16.0 * s, h - 16.0 * s),
        Edge::Bottom => (w - 16.0 * s, island.y - 18.0 * s),
        Edge::Top => (w - 16.0 * s, h - island.b() - 18.0 * s),
        Edge::Left => (w - island.r() - 18.0 * s, h - 16.0 * s),
        Edge::Right => (island.x - 18.0 * s, h - 16.0 * s),
    };
    ((START_W * s).min(aw).max(420.0 * s).round(), (START_H * s).min(ah).max(380.0 * s).round())
}

pub fn draw_start(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, w: f32, s: f32, island: R, backdrop: Option<&ID2D1Image>) -> LauncherLayout {
    let (pw, ph) = start_size(m, s, w, island);
    let pw = pw.min(w - 16.0 * s);
    let edge = m.pop_edge;
    let above = if edge == crate::model::Edge::Bottom { island.y - 10.0 * s - ph } else { f32::MAX };
    let (px, py) = if m.page_centre && m.scr_h > 0.0 {
        // "Search page: Centre": the middle of the screen (never over the bar)
        (((w - pw) / 2.0).round(), ((m.scr_h - ph) / 2.0).min(above).round().max((8.0 * s).round()))
    } else if edge == crate::model::Edge::Bottom && m.cfg.isl_pos[crate::model::APPS].is_none() {
        // apps at the left: the page opens at the left too, over Start (like Windows)
        let x = if m.cfg.apps_left { island.x } else { island.cx() - pw / 2.0 };
        (x.clamp(8.0 * s, w - pw - 8.0 * s).round(), above.max(8.0 * s).round())
    } else {
        // an apps island dragged to an edge: the page opens beside it, toward the middle of the screen, over
        // Start's end of the island
        let h = if m.scr_h > 0.0 { m.scr_h } else { 1e5 };
        let (x, y) = crate::ui::pop_place(island, pw, ph, w, h, 10.0 * s, edge, false, s);
        let start_end = |a: f32, len: f32, lim: f32| a.clamp(8.0 * s, (lim - len - 8.0 * s).max(8.0 * s)).round();
        match edge {
            crate::model::Edge::Left | crate::model::Edge::Right => (x, start_end(island.y, ph, h)),
            _ => (start_end(island.cx() - pw / 2.0, pw, w), y),
        }
    };
    let panel = R::new(px, py, pw, ph);
    let mut hits: Vec<(R, Hit)> = vec![];
    let mut sel_rect = None;
    glass(cv, t, panel, 24.0 * s, s, backdrop, true, m.cfg.blur);
    let pad = (18.0 * s).round();
    let ix = px + pad;
    let iw = pw - 2.0 * pad;
    // 1. the search field: it has the keyboard from the start (caret); typing searches right here
    let field = R::new(ix, py + pad, iw, (40.0 * s).round());
    let searching = m.start_view == StartView::Search;
    draw_field(cv, t, m, field, 12.0 * s, 13.5 * s, 14.0 * s, "Search apps, files and settings", searching, &mut hits, s);
    // 2. the middle part: the two columns, or the search results in their place (at once: typing feels instant)
    let top = field.b() + (16.0 * s).round();
    let foot_h = (62.0 * s).round();
    let content_h = (panel.b() - foot_h - (12.0 * s).round() - top).max(0.0);
    let area = R::new(px, top, pw, content_h);
    // what the middle part can be clicked on: only where it shows. Its hits come after the footer's and the field's
    // (Sajjad 2026-12-01: a folder scrolled under the gear took the gear's click): a tile that reaches under the
    // footer or the field is cut to the part that is seen
    let mut content: Vec<(R, Hit)> = vec![];
    cv.clip(area);
    {
        let (h, sr) = match m.start_view {
            StartView::Home => crate::startlay::draw_home(cv, t, m, icons, R::new(ix, top, iw, content_h), s),
            StartView::Search if m.query.text.trim().is_empty() => (vec![], None),
            StartView::Search => {
                let mut hits = vec![];
                let y = draw_chips(cv, t, m, ix, top, &mut hits, s) + (12.0 * s).round();
                let sr = draw_results(cv, t, m, icons, ix, iw, y, top + content_h, &mut hits, s);
                (hits, sr)
            }
        };
        content.extend(h.into_iter().filter_map(|(r, hit)| seen_part(r, area).map(|r| (r, hit))));
        sel_rect = sr.or(sel_rect);
    }
    cv.unclip();
    // 3. the footer: the user, then (in edit mode Reset layout and Done) the pencil, the taskbar's Settings, Power
    let fy = panel.b() - foot_h;
    cv.line(px + 1.0, fy + 0.5, panel.r() - 1.0, fy + 0.5, t.line, 1.0);
    let fr = R::new(px + 1.0, fy + 1.0, pw - 2.0, panel.b() - fy - 1.0);
    if cv.clip_round(R::new(px, py, pw, ph), 24.0 * s) {
        // the footer's band: a shade deeper than the page (dark), a light wash (light)
        cv.fill(fr, if t.dark { t.sink.a(0.20) } else { t.tile.a(t.tile.3 * 0.6) });
        cv.pop_layer();
    }
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "User".into());
    let user = user.chars().next().map(|c| c.to_uppercase().collect::<String>() + &user[c.len_utf8()..]).unwrap_or(user);
    let nw = cv.measure(&user, 13.0 * s, 500);
    let ur = R::new(ix - 6.0 * s, fy + 11.0 * s, (42.0 * s + nw + 14.0 * s).round(), (40.0 * s).round());
    plate(cv, t, m, ur, Hit::User, false, 12.0 * s);
    let av = R::new(ur.x + 6.0 * s, ur.cy() - 15.0 * s, 30.0 * s, 30.0 * s).snap();
    cv.circle(av.cx(), av.cy(), av.w / 2.0, t.accent_soft, true, 0.0);
    cv.text(&user.chars().next().map(|c| c.to_string()).unwrap_or_default(), av, 13.0 * s, 600, Align::Center, t.accent);
    cv.text(&user, R::new(av.r() + 10.0 * s, ur.y, nw + 8.0 * s, ur.h), 13.0 * s, 500, Align::Left, t.text);
    hits.push((ur, Hit::User));
    let bw = (36.0 * s).round();
    let by = fy + 13.0 * s;
    let mut left = ix + iw;
    for (i, (gl, _)) in FOOT.iter().enumerate() {
        let r = R::new(ix + iw - (FOOT.len() - i) as f32 * (bw + 6.0 * s) + 6.0 * s, by, bw, bw).snap();
        let open = i == FOOT_POWER && m.ctx.as_ref().is_some_and(|c| matches!(c.rows.first().map(|r| &r.2), Some(CtxAct::Power(_))));
        if open {
            cv.fill_round(r, r.h / 2.0, t.hover);
        }
        icon_button(cv, t, m, r, *gl, Hit::Foot(i), t.text, s);
        hits.push((r, Hit::Foot(i)));
        left = left.min(r.x);
    }
    // the pencil: edit mode on and off (it turns into an accent "done" mark); Reset layout comes beside it
    let ek = m.fx.get("st:edit", if m.start_edit { 1.0 } else { 0.0 }, 0.2);
    let er = R::new(left - 6.0 * s - bw, by, bw, bw).snap();
    let hk = m.fx.get("ft:edit", if m.hover == Some(Hit::EditBtn) || m.pressed == Some(Hit::EditBtn) { 1.0 } else { 0.0 }, 0.12);
    if ek > 0.001 {
        cv.fill_round(er, er.h / 2.0, t.accent.a(ek));
    }
    if hk > 0.001 {
        cv.fill_round(er, er.h / 2.0, if ek > 0.5 { t.on_accent.a(0.16 * hk) } else { t.hover.a(t.hover.3 * hk) });
    }
    cv.glyph(if ek > 0.5 { g::CHECK } else { GLYPH_EDIT }, er, 13.0 * s, t.text.mix(t.on_accent, ek));
    hits.push((er, Hit::EditBtn));
    if ek > 0.001 {
        let label = "Reset layout";
        let rw = (cv.measure(label, 12.5 * s, 500) + 42.0 * s).round();
        let rr = R::new(er.x - 10.0 * s - rw + (1.0 - ek) * 12.0 * s, by + 2.0 * s, rw, bw - 4.0 * s).snap();
        let layer = ek < 0.999 && cv.push_opacity(rr.inset(-4.0 * s, -4.0 * s), ek);
        pill(cv, t, m, rr, label, Some((g::RESTART, false)), Hit::EditReset, s);
        if layer {
            cv.pop_layer();
        }
        if ek > 0.5 {
            hits.push((rr, Hit::EditReset));
        }
    }
    // a carried tile floats over the whole page
    if let Some(d) = m.sdrag.clone().filter(|d| d.moved) {
        crate::startlay::carried_tile(cv, t, m, icons, &d, s);
    }
    // 4. an in-page menu on top of everything: its rows are hit first
    let (_, ch) = draw_ctx(cv, t, m, panel, s);
    if !ch.is_empty() {
        let mut v = ch;
        v.extend(hits);
        hits = v;
    }
    hits.extend(content);
    hits.push((field, Hit::StartField));
    LauncherLayout { panel, field, hits, sel: sel_rect }
}

/// The part of `r` inside `view` (None: nothing of it shows).
pub(crate) fn seen_part(r: R, view: R) -> Option<R> {
    let (x0, y0) = (r.x.max(view.x), r.y.max(view.y));
    let (x1, y1) = (r.r().min(view.r()), r.b().min(view.b()));
    (x1 - x0 >= 1.0 && y1 - y0 >= 1.0).then(|| R::new(x0, y0, x1 - x0, y1 - y0))
}

/// A search field: glyph, the typed text or a dim placeholder, the blinking caret, a clear button; the
/// wrong-layout chip when the text was switched.
#[allow(clippy::too_many_arguments)]
fn draw_field(cv: &Canvas, t: &Theme, m: &mut Model, field: R, rad: f32, size: f32, gsize: f32, placeholder: &str, typed: bool, hits: &mut Vec<(R, Hit)>, s: f32) {
    let calc = typed && m.results.calc.is_some();
    cv.fill_round(field, rad, t.field);
    let focus_w = if field.h > 48.0 * s { (1.5 * s).round().max(1.0) } else { 1.0 };
    cv.stroke_round(field, rad, t.accent.a(0.6), focus_w);
    let gw = (field.h * 0.62).round();
    cv.glyph(if calc { g::CALC } else { g::SEARCH }, R::new(field.x + (field.h - gw) / 2.0 + 2.0 * s, field.y, gw, field.h), gsize, t.text2);
    let tx = R::new(field.x + field.h * 0.95, field.y, field.w - field.h * 0.95 - 96.0 * s, field.h);
    // the search text is a real text box; it has the keys unless a folder name or another box is being typed in
    let focused = m.renaming.is_none() && m.edit.is_none();
    if !typed || m.query.text.is_empty() {
        cv.text(placeholder, tx, size, 400, Align::Left, t.text3);
    }
    let ptr = if focused && typed { m.fptr.take() } else { None };
    let caret = m.caret && focused;
    crate::ui::field_body(cv, t, &mut m.query, ptr, tx, size, 400, t.text, false, focused, caret, s);
    // a filter being typed (":se"): its rest in grey after the caret, Tab writes it out
    if typed && focused && m.query.caret == m.query.len16() {
        if let Some(rest) = rtbcore::search::filter_ghost(&m.query.text) {
            let (tw, _) = cv.field_caret(&m.query.text, size, 400, 0, false);
            let gw = cv.measure(&rest, size, 400);
            let kw = cv.measure("Tab", 11.0 * s, 600) + 14.0 * s;
            if tw + gw + kw + 12.0 * s < tx.w {
                cv.text(&rest, R::new(tx.x + tw, tx.y, gw + 4.0 * s, tx.h), size, 400, Align::Left, t.text3);
                let kh = (size * 1.25).round();
                let k = R::new(tx.x + tw + gw + 8.0 * s, (tx.cy() - kh / 2.0).round(), kw, kh).snap();
                cv.stroke_round(k, 5.0 * s, t.tile_border, 1.0);
                cv.text("Tab", k, 11.0 * s, 600, Align::Center, t.text3);
            }
        }
    }
    let mut right = field.r() - 8.0 * s;
    if typed && !m.query.text.is_empty() {
        let b = (field.h * 0.66).round();
        let cr = R::new(right - b, field.cy() - b / 2.0, b, b).snap();
        icon_button(cv, t, m, cr, g::CLOSE, Hit::ClearQuery, t.text2, s * 0.85);
        hits.push((cr, Hit::ClearQuery));
        right = cr.x - 6.0 * s;
    }
    if let Some(orig) = m.undo.clone().filter(|_| typed && !m.query.text.is_empty()) {
        // the text as it was typed, with ↺ to put it back
        let label = format!("{orig}  ↺");
        let cw = cv.measure(&label, 12.0 * s, 500) + 20.0 * s;
        let ch = (field.h * 0.52).round();
        let chip = R::new(right - cw, field.cy() - ch / 2.0, cw, ch).snap();
        cv.fill_round(chip, chip.h / 2.0, t.tile);
        cv.stroke_round(chip, chip.h / 2.0, t.tile_border, 1.0);
        cv.text_mixed(&label, chip, 12.0 * s, 500, Align::Center, t.text2);
        hits.push((chip, Hit::LayoutUndo));
    }
    if typed {
        hits.push((tx, Hit::QueryText));
    }
}

/// The scope chips (All, Apps, Files, Settings, Windows) with counts while typing. Returns their bottom.
fn draw_chips(cv: &Canvas, t: &Theme, m: &Model, ix: f32, cy: f32, hits: &mut Vec<(R, Hit)>, s: f32) -> f32 {
    let chip_h = (28.0 * s).round();
    let typed = !m.query.text.trim().is_empty();
    let mut cx = ix;
    for (i, name) in SCOPES.iter().enumerate() {
        let n = scope_count(m, i);
        let label = if typed && i > 0 && n > 0 { format!("{name}  {n}") } else { name.to_string() };
        let cw = (cv.measure(&label, 12.5 * s, 500) + 26.0 * s).round();
        let r = R::new(cx, cy, cw, chip_h);
        let on = m.scope == i;
        if on {
            cv.fill_round(r, r.h / 2.0, t.accent);
        } else {
            cv.fill_round(r, r.h / 2.0, t.tile);
            cv.stroke_round(r, r.h / 2.0, t.tile_border, 1.0);
            if m.hover == Some(Hit::Scope(i)) || m.pressed == Some(Hit::Scope(i)) {
                cv.fill_round(r, r.h / 2.0, t.hover);
            }
        }
        cv.text(&label, r, 12.5 * s, if on { 600 } else { 500 }, Align::Center, if on { t.on_accent } else { t.text });
        hits.push((r, Hit::Scope(i)));
        cx += cw + (6.0 * s).round();
    }
    cy + chip_h
}

/// How tall the results for the current query are (the search page sizes itself to them).
fn results_h(cv: &Canvas, m: &Model, iw: f32, s: f32) -> f32 {
    let row_h = (ROW_H * s).round();
    let (top, groups) = scoped(m);
    let calc = m.results.calc.is_some() && m.scope == 0;
    let none_found = top.is_none() && !calc && groups.iter().all(|(_, v)| v.is_empty());
    let mut h = 0.0;
    if calc || top.is_some() {
        h += (84.0 * s).round();
    }
    if let (Some(a), false) = (m.results.answer.as_ref().filter(|_| top.as_ref().is_some_and(|t| t.kind == "answer")), calc) {
        h += answer_h(a, s) - (76.0 * s).round();
    }
    if let Some(t) = top.as_ref().filter(|t| t.kind == "app" && !calc) {
        h += best_acts_h(cv, m, &t.target, iw, s);
    }
    for (_, v) in &groups {
        if !v.is_empty() {
            h += (28.0 * s).round() + v.len() as f32 * row_h + (6.0 * s).round();
        }
    }
    if none_found {
        h += (44.0 * s).round() + row_h;
    }
    if !m.results.files_note.is_empty() && (m.scope == 0 || m.scope == 2) {
        h += row_h;
    }
    h
}

/// The results of the current query from `y` down to `bottom`: the best match card (or the calculator), the
/// groups with quick actions on the selected row, "Search the web" when nothing is found, the Everything note.
#[allow(clippy::too_many_arguments)]
fn draw_results(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, ix: f32, iw: f32, mut y: f32, bottom: f32, hits: &mut Vec<(R, Hit)>, s: f32) -> Option<R> {
    let row_h = (ROW_H * s).round();
    let mut sel_rect = None;
    let (top, groups) = scoped(m);
    // the calculator's card only in scope All (in a scope its Result(0) would take the first row's place)
    let calc = m.results.calc.clone().filter(|_| m.scope == 0);
    let none_found = top.is_none() && calc.is_none() && groups.iter().all(|(_, v)| v.is_empty());
    let head = |y: f32, text: &str| heading(cv, t, R::new(ix + 6.0 * s, y, iw, 24.0 * s), text, s);
    let card_h = (76.0 * s).round();
    if let Some(c) = &calc {
        let r = R::new(ix, y, iw, card_h);
        cv.fill_round(r, 14.0 * s, t.tile);
        cv.stroke_round(r, 14.0 * s, if m.sel == 0 { t.accent.a(0.6) } else { t.tile_border }, 1.0);
        if m.pressed == Some(Hit::Result(0)) {
            cv.fill_round(r, 14.0 * s, t.hover);
        }
        cv.text_mixed(&c.expr, R::new(r.x + 18.0 * s, r.y + 9.0 * s, r.w - 150.0 * s, 20.0 * s), 12.5 * s, 400, Align::Left, t.text2);
        cv.text_mixed(&format!("= {}", c.text), R::new(r.x + 18.0 * s, r.y + 30.0 * s, r.w - 150.0 * s, 36.0 * s), 26.0 * s, 600, Align::Left, t.text);
        let b = R::new(r.r() - 112.0 * s, r.cy() - 16.0 * s, 98.0 * s, 32.0 * s).snap();
        action_button(cv, t, b, "Copy", true, s);
        hits.push((r, Hit::Result(0)));
        if m.sel == 0 {
            sel_rect = Some(r);
        }
        y += card_h + (8.0 * s).round();
    } else if let Some(a) = m.results.answer.clone().filter(|_| top.as_ref().is_some_and(|t| t.kind == "answer")) {
        let r = R::new(ix, y, iw, answer_h(&a, s));
        draw_answer(cv, t, m, &a, r, s);
        hits.push((r, Hit::Result(0)));
        if m.sel == 0 {
            sel_rect = Some(r);
        }
        y += r.h + (8.0 * s).round();
    } else if let Some(top) = &top {
        let r = R::new(ix, y, iw, card_h);
        let armed = top.kind == "action" && m.armed.as_deref() == Some(top.target.as_str());
        cv.fill_round(r, 14.0 * s, if armed { t.danger.a(0.18) } else { t.tile });
        cv.stroke_round(r, 14.0 * s, if armed { t.danger } else if m.sel == 0 { t.accent.a(0.6) } else { t.tile_border }, 1.0);
        if m.pressed == Some(Hit::Result(0)) {
            cv.fill_round(r, 14.0 * s, t.hover);
        }
        let isz = (36.0 * s).round();
        let ir = R::new(r.x + (16.0 * s).round(), (r.cy() - isz / 2.0).round(), isz, isz);
        draw_hit_icon(cv, t, m, icons, top, ir, isz as u32, 22.0 * s);
        // actions from the right: icon buttons, the main button, a live switch for on/off settings
        let mut bx = r.r() - 14.0 * s;
        let acts = if top.kind == "app" { vec![] } else { row_acts(m, top) };
        for (k, (gl, _)) in acts.iter().enumerate().rev() {
            let br = R::new(bx - 32.0 * s, r.cy() - 16.0 * s, 32.0 * s, 32.0 * s).snap();
            icon_button(cv, t, m, br, *gl, Hit::RowAct(0, k), t.text2, s);
            hits.push((br, Hit::RowAct(0, k)));
            bx = br.x - 6.0 * s;
        }
        if let Some(on) = setting_state(m, &top.target).filter(|_| top.kind == "setting") {
            let sw = R::new(bx - 46.0 * s, r.cy() - 12.0 * s, 46.0 * s, 24.0 * s).snap();
            cv.fill_round(sw, 12.0 * s, if on { t.accent } else { t.track });
            let kx = if on { sw.r() - 12.0 * s } else { sw.x + 12.0 * s };
            cv.circle(kx, sw.cy(), 8.0 * s, if on { t.on_accent } else { t.text }, true, 0.0);
            bx = sw.x - 10.0 * s;
        } else {
            let label = if armed { POWER.iter().find(|p| p.2 == top.target).map(|p| p.0).unwrap_or("Do it").to_string() } else { main_label(top).to_string() };
            let bw = (cv.measure(&label, 12.5 * s, 600) + 28.0 * s).round();
            let b = R::new(bx - bw, r.cy() - 16.0 * s, bw, 32.0 * s).snap();
            if armed {
                cv.fill_round(b, 10.0 * s, t.danger);
                cv.text(&label, b, 12.5 * s, 600, Align::Center, C::hex(0xFFF5F5));
            } else {
                action_button(cv, t, b, &label, true, s);
            }
            bx = b.x - 8.0 * s;
            // an app: Run as administrator and Open file location, the same height as Open, left of it
            if top.kind == "app" && !armed {
                let acts = app_acts(m, &top.target);
                for (k, (_, gl, act)) in acts.iter().enumerate().rev().filter(|(_, a)| in_card(&a.2)) {
                    let lb = card_label(act);
                    let bw = (cv.measure(lb, 12.0 * s, 500) + 42.0 * s).round();
                    let br = R::new(bx - bw, r.cy() - 16.0 * s, bw, 32.0 * s).snap();
                    let hit = Hit::BestAct(k);
                    let hk = m.fx.get(&format!("bca:{k}"), if m.hover == Some(hit) || m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.12);
                    cv.fill_round(br, 10.0 * s, t.field);
                    if hk > 0.001 {
                        cv.fill_round(br, 10.0 * s, t.hover.a(t.hover.3 * hk));
                    }
                    cv.stroke_round(br, 10.0 * s, t.tile_border, 1.0);
                    cv.glyph(*gl, R::new(br.x + 10.0 * s, br.y, 16.0 * s, br.h), 12.0 * s, t.text2);
                    cv.text(lb, R::new(br.x + 30.0 * s, br.y, br.w - 36.0 * s, br.h), 12.0 * s, 500, Align::Left, t.text);
                    hits.push((br, hit));
                    bx = br.x - 6.0 * s;
                }
            }
            bx -= 2.0 * s;
        }
        let title = if armed { format!("{}?", top.title) } else { top.title.clone() };
        cv.text_marked(&title, R::new(r.x + 68.0 * s, r.y + 14.0 * s, bx - r.x - 76.0 * s, 26.0 * s), 15.5 * s, 600, if armed { t.danger } else { t.text }, t.accent, &top.matched);
        cv.text(&hit_detail(m, top), R::new(r.x + 68.0 * s, r.y + 41.0 * s, bx - r.x - 76.0 * s, 22.0 * s), 12.5 * s, 400, Align::Left, t.text2);
        hits.push((r, Hit::Result(0)));
        if m.sel == 0 {
            sel_rect = Some(r);
        }
        y += card_h + (8.0 * s).round();
        // an app: every action Windows has, labelled, under the card
        if top.kind == "app" {
            let acts = app_acts(m, &top.target);
            let ph = (28.0 * s).round();
            let mut x = ix;
            let armed_id = m.armed.clone();
            for (k, (label, gl, act)) in acts.iter().enumerate().filter(|(_, a)| !in_card(&a.2)) {
                let w = pill_w(cv, label, s);
                if x > ix && x + w > ix + iw {
                    x = ix;
                    y += (34.0 * s).round();
                }
                let pr = R::new(x, y, w, ph).snap();
                let armed = matches!(act, CtxAct::Uninstall(id) if armed_id.as_deref() == Some(&format!("uninstall:{id}")));
                if armed {
                    cv.fill_round(pr, pr.h / 2.0, t.danger);
                    cv.text(&format!("{label}?"), pr, 12.5 * s, 600, Align::Center, C::hex(0xFFF5F5));
                } else {
                    pill(cv, t, m, pr, label, Some((*gl, false)), Hit::BestAct(k), s);
                }
                hits.push((pr, Hit::BestAct(k)));
                x += w + (6.0 * s).round();
            }
            if acts.iter().any(|a| !in_card(&a.2)) {
                y += (34.0 * s).round() + (6.0 * s).round();
            }
        }
    }
    // the groups: indices follow `flat_hits` (the best match is 0 when there is one)
    let mut idx = if top.is_some() { 1 } else { 0 };
    let note_h = if !m.results.files_note.is_empty() && (m.scope == 0 || m.scope == 2) { row_h } else { 0.0 };
    for (name, v) in &groups {
        if v.is_empty() {
            continue;
        }
        if y + (28.0 * s) + row_h > bottom - note_h {
            break;
        }
        head(y, name);
        y += (28.0 * s).round();
        for hit in v.iter() {
            if y + row_h > bottom - note_h {
                break;
            }
            let r = R::new(ix, y, iw, row_h);
            let sel = m.sel == idx;
            plate(cv, t, m, r, Hit::Result(idx), sel, 10.0 * s);
            let row_armed = hit.kind == "action" && m.armed.as_deref() == Some(hit.target.as_str());
            if row_armed {
                cv.fill_round(r, 10.0 * s, t.danger.a(0.18));
                cv.stroke_round(r, 10.0 * s, t.danger, 1.0);
            }
            let mut right = r.r() - 8.0 * s;
            if sel {
                sel_rect = Some(r);
                cv.fill_round(R::new(r.x + 2.0 * s, r.y + 11.0 * s, 3.0 * s, row_h - 22.0 * s).snap(), 1.5 * s, t.accent);
                for (k, (gl, _)) in row_acts(m, hit).iter().enumerate().rev() {
                    let br = R::new(right - 30.0 * s, r.cy() - 15.0 * s, 30.0 * s, 30.0 * s).snap();
                    icon_button(cv, t, m, br, *gl, Hit::RowAct(idx, k), t.text2, s);
                    hits.push((br, Hit::RowAct(idx, k)));
                    right = br.x - 4.0 * s;
                }
            }
            let isz = (20.0 * s).round();
            let ir = R::new(r.x + (12.0 * s).round(), (r.cy() - isz / 2.0).round(), isz, isz);
            draw_hit_icon(cv, t, m, icons, hit, ir, isz as u32, 15.0 * s);
            let tw = (cv.measure(&hit.title, 13.5 * s, 400) + 4.0 * s).min(r.w * 0.55);
            if row_armed {
                cv.text(&format!("{}?", hit.title), R::new(r.x + 44.0 * s, r.y, r.w - 60.0 * s, r.h), 13.5 * s, 600, Align::Left, t.danger);
            } else {
                cv.text_marked(&hit.title, R::new(r.x + 44.0 * s, r.y + 9.0 * s, tw, 22.0 * s), 13.5 * s, 400, t.text, t.accent, &hit.matched);
                cv.text(&hit_detail(m, hit), R::new(r.x + 54.0 * s + tw, r.y, right - r.x - tw - 60.0 * s, r.h), 12.0 * s, 400, Align::Left, t.text3);
            }
            hits.push((r, Hit::Result(idx)));
            idx += 1;
            y += row_h;
        }
        y += (6.0 * s).round();
    }
    if none_found {
        cv.text(&format!("No results for “{}”", m.query.text.trim()), R::new(ix + 12.0 * s, y + 4.0 * s, iw - 24.0 * s, 36.0 * s), 14.0 * s, 500, Align::Left, t.text2);
        y += (44.0 * s).round();
        let r = R::new(ix, y, iw, row_h);
        plate(cv, t, m, r, Hit::WebSearch, m.sel == 0, 10.0 * s);
        if m.sel == 0 {
            sel_rect = Some(r);
        }
        cv.glyph(g::GLOBE, R::new(r.x + 12.0 * s, r.y, 20.0 * s, r.h), 15.0 * s, t.accent);
        cv.text(&format!("Search the web for “{}”", m.query.text.trim()), R::new(r.x + 44.0 * s, r.y, r.w - 60.0 * s, r.h), 13.5 * s, 400, Align::Left, t.text);
        hits.push((r, Hit::WebSearch));
    }
    m.shown = if none_found { 0 } else { idx };
    if note_h > 0.0 {
        let note = if m.results.files_note.contains("not running") { "Files: Everything is not running".to_string() } else { format!("Files: {}", m.results.files_note) };
        cv.text(&note, R::new(ix + 12.0 * s, bottom - row_h, iw, row_h), 12.5 * s, 400, Align::Left, t.text3);
    }
    sel_rect
}

/// The marks of a carried tile on a grid: a soft plate at its own place (it goes back there; an accent rim when it
/// would stay) and a line between the two tiles it would land between. Each grows in and fades out.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drop_marks(cv: &Canvas, t: &Theme, m: &mut Model, g: &SGrid, pre: &str, hole: Option<usize>, gap: Option<(usize, bool)>, stay: bool, s: f32) {
    // only while a tile is carried, and a moment after it is let go (the marks fade out)
    if !(m.sdrag.as_ref().is_some_and(|d| d.moved) || m.sdrag_end.as_ref().is_some_and(|e| e.0.elapsed().as_secs_f32() < 0.3)) {
        return;
    }
    let on = m.fx.get(&format!("{pre}:hs"), if stay { 1.0 } else { 0.0 }, 0.16);
    for i in 0..g.n {
        let k = m.fx.get(&format!("{pre}:h{i}"), if hole == Some(i) { 1.0 } else { 0.0 }, 0.16);
        if k > 0.001 {
            let r = g.cell(i).inset(8.0 * s, 6.0 * s).snap();
            cv.fill_round(r, 12.0 * s, t.tile.a(t.tile.3 * 0.6 * k));
            cv.stroke_round(r, 12.0 * s, t.tile_border.mix(t.accent, on).a((t.tile_border.3 + (0.8 - t.tile_border.3) * on) * k), 1.0 + 0.5 * s * on);
        }
    }
    let w = (3.0 * s).round().max(2.0);
    for at in 0..=g.n {
        for tail in [false, true] {
            // a row's end and the next row's start are one place with two marks; elsewhere one
            let pos = g.mark(at, tail);
            if tail && pos == g.mark(at, false) {
                continue;
            }
            let lit = gap.is_some_and(|(a, tl)| a == at && g.mark(a, tl) == pos);
            let k = m.fx.get(&format!("{pre}:g{at}{}", if tail { "t" } else { "" }), if lit { 1.0 } else { 0.0 }, 0.16);
            if k > 0.001 {
                let h = 60.0 * s * (0.3 + 0.7 * k);
                let r = R::new((pos.0 - w / 2.0).round(), pos.1 + g.ch / 2.0 - h / 2.0, w, h);
                cv.fill_round(r.inset(-3.0 * s, -3.0 * s), w / 2.0 + 3.0 * s, t.accent.a(0.2 * k));
                cv.fill_round(r, w / 2.0, t.accent.a(k));
            }
        }
    }
}

/// A tile that was just let go: its lifted plate fades while the tile glides from the pointer to its place.
pub(crate) fn landing_plate(cv: &Canvas, t: &Theme, m: &Model, id: &str, r: R, s: f32) {
    let Some((t0, _)) = m.sdrag_end.as_ref().filter(|e| e.1 == id) else { return };
    let k = 1.0 - (t0.elapsed().as_secs_f32() / (0.18 * crate::model::ANIM)).min(1.0);
    if k > 0.001 {
        let rr = r.inset(-3.0 * s * k, -3.0 * s * k);
        cv.shadow(rr, 10.0 * s, 6.0 * s * k, 16.0 * s, 0.28 * k);
        cv.fill_round(rr, 10.0 * s, t.solid.mix(t.accent, 0.22).a(0.96 * k));
        cv.stroke_round(rr, 10.0 * s, t.tile_border.a(t.tile_border.3 * k), 1.0);
    }
}

/// "Installed today", "Installed yesterday", "Installed 5 days ago" (Start's Recently added rows).
pub fn installed_ago(secs: u64) -> String {
    match secs / 86400 {
        0 => "Installed today".into(),
        1 => "Installed yesterday".into(),
        d if d < 14 => format!("Installed {d} days ago"),
        d => format!("Installed {} weeks ago", d / 7),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// search page

/// The results for the current scope: the best match (scope All only) and the groups under it.
pub fn scoped(m: &Model) -> (Option<SHit>, Vec<(&'static str, Vec<SHit>)>) {
    let r = &m.results;
    match m.scope {
        1 => (None, vec![("Apps", r.apps.clone())]),
        2 => (None, vec![("Files", r.files.clone())]),
        3 => (None, vec![("Settings", r.settings.clone())]),
        4 => (None, vec![("Windows", r.windows.clone())]),
        _ => {
            // an answer (calendar) takes the best match's place; everything found stays in the groups
            let (top, mut groups): (Option<SHit>, Vec<(&'static str, Vec<SHit>)>) = match &r.answer {
                Some(a) => {
                    let all = [("Apps", &r.apps), ("Windows", &r.windows), ("Settings", &r.settings), ("Files", &r.files)];
                    (Some(answer_hit(a)), all.into_iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n, v.iter().take(5).cloned().collect())).collect())
                }
                None => (r.top().cloned(), result_groups(m).into_iter().map(|(n, v)| (n, v.into_iter().take(5).collect())).collect()),
            };
            if let Some(row) = ai_row(m) {
                let mut ai: Vec<SHit> = r.ai.clone();
                ai.push(row);
                // a sentence ("a game I had installed") or nothing else found: AI first
                let sentence = m.results.query.split_whitespace().count() >= 3;
                if sentence || !r.ai.is_empty() || (top.is_none() && groups.is_empty()) {
                    groups.insert(0, ("AI", ai));
                } else {
                    groups.push(("AI", ai));
                }
            }
            (top, groups)
        }
    }
}

/// The best-match stand-in for an answer card (Enter opens the calendar).
fn answer_hit(a: &rtbcore::answers::Answer) -> SHit {
    SHit { kind: "answer", title: a.title.clone(), detail: a.sub.clone(), target: a.kind.to_string(), score: 5000, matched: vec![] }
}

/// The "Ask AI" row (Shift+Enter): while it works, and what it said last.
fn ai_row(m: &Model) -> Option<SHit> {
    let (_, rest) = rtbcore::search::split_filter(m.results.query.trim());
    let q = rest.trim();
    // no row for a filter word alone or half typed (":se", ":set")
    if q.chars().count() < 2 || m.results.calc.is_some() || (q.starts_with(':') && !q.contains(char::is_whitespace)) {
        return None;
    }
    let r = &m.results;
    let (title, detail) = if r.ai_busy {
        ("Asking AI\u{2026}".to_string(), r.ai_note.clone())
    } else if !r.ai.is_empty() {
        ("Ask AI again".to_string(), r.ai_note.clone())
    } else if !r.ai_note.is_empty() {
        ("Ask AI".to_string(), r.ai_note.clone())
    } else {
        (format!("Ask AI: \u{201c}{q}\u{201d}"), "Shift+Enter".to_string())
    };
    Some(SHit { kind: "ai", title, detail, target: "ask".into(), score: 0, matched: vec![] })
}

/// How tall the answer card is: two lines of date, then up to four occasions.
fn answer_h(a: &rtbcore::answers::Answer, s: f32) -> f32 {
    let n = a.lines.len().min(4) as f32;
    ((76.0 + if n > 0.0 { 8.0 + n * 24.0 } else { 0.0 }) * s).round()
}

/// Today (Jalali, Gregorian, Hijri) and today's occasions, holidays in red; Enter or Calendar opens the calendar.
fn draw_answer(cv: &Canvas, t: &Theme, m: &Model, a: &rtbcore::answers::Answer, r: R, s: f32) {
    cv.fill_round(r, 14.0 * s, t.tile);
    cv.stroke_round(r, 14.0 * s, if m.sel == 0 { t.accent.a(0.6) } else { t.tile_border }, 1.0);
    if m.pressed == Some(Hit::Result(0)) {
        cv.fill_round(r, 14.0 * s, t.hover);
    }
    let isz = (36.0 * s).round();
    let ir = R::new(r.x + (16.0 * s).round(), r.y + (20.0 * s).round(), isz, isz);
    cv.fill_round(ir, isz * 0.28, t.accent_soft);
    cv.glyph(0xE787, ir, 17.0 * s, t.accent);
    let b = R::new(r.r() - 112.0 * s, r.y + 22.0 * s, 98.0 * s, 32.0 * s).snap();
    action_button(cv, t, b, "Calendar", true, s);
    let tx = r.x + 68.0 * s;
    let tw = b.x - tx - 10.0 * s;
    // Persian lines read right to left, each kept at the card's left (the card is not mirrored)
    let fa = |text: &str, x: f32, y: f32, w: f32, h: f32, size: f32, weight: u32, c: C| {
        cv.text_font(text, R::new(x, y, w, h), Font::Fa, size, weight, Align::Left, c, true);
    };
    fa(&a.title, tx, r.y + 12.0 * s, tw, 28.0 * s, 17.0 * s, 600, t.text);
    cv.text(&a.sub, R::new(tx, r.y + 43.0 * s, tw * 0.5, 22.0 * s), 12.5 * s, 400, Align::Left, t.text2);
    let sw = cv.measure(&a.sub, 12.5 * s, 400);
    fa(&a.hijri, tx + sw + 14.0 * s, r.y + 43.0 * s, tw - sw - 14.0 * s, 22.0 * s, 12.5 * s, 400, t.text2);
    let mut y = r.y + 76.0 * s;
    if !a.lines.is_empty() {
        cv.fill(R::new(tx, y, r.r() - tx - 16.0 * s, 1.0), t.tile_border);
        y += 8.0 * s;
    }
    for (text, holiday) in a.lines.iter().take(4) {
        let c = if *holiday { t.danger } else { t.text };
        cv.circle(tx + 4.0 * s, y + 12.0 * s, 2.5 * s, c, true, 0.0);
        fa(text, tx + 14.0 * s, y, r.r() - tx - 30.0 * s, 24.0 * s, 13.0 * s, if *holiday { 600 } else { 400 }, c);
        y += 24.0 * s;
    }
}

/// Everything the arrows walk through, in order (the best match first).
pub fn flat_hits(m: &Model) -> Vec<SHit> {
    let (top, groups) = scoped(m);
    let mut v: Vec<SHit> = top.into_iter().collect();
    for (_, g) in groups {
        v.extend(g);
    }
    // only what the page could draw (the rest is cut off at the bottom)
    v.truncate(m.shown);
    v
}

/// Quick actions of a result (small buttons on the selected row and the best-match card).
pub fn row_acts(m: &Model, h: &SHit) -> Vec<(u32, CtxAct)> {
    match h.kind {
        // a Store app has no program file to show or to run as administrator
        "app" if m.apps.iter().any(|a| a.id == h.target && !a.path.is_empty()) => vec![(g::ADMIN, CtxAct::RunAdmin(h.target.clone())), (g::FOLDER, CtxAct::Locate(h.target.clone()))],
        "app" => vec![],
        "file" => vec![(g::FOLDER, CtxAct::Locate(h.target.clone())), (GLYPH_COPY, CtxAct::CopyPath(h.target.clone()))],
        "window" => vec![(g::CLOSE, CtxAct::CloseWindow(h.target.parse().unwrap_or(0)))],
        "setting" if rtbcore::settings::find(&h.target).is_some_and(|x| x.kind != rtbcore::settings::Kind::Link) => vec![(g::OPEN_EXT, CtxAct::OpenSettings(h.target.clone()))],
        _ => vec![],
    }
}

/// Everything Windows offers for an app under its best match: (label, glyph, act).
pub fn app_acts(m: &Model, id: &str) -> Vec<(String, u32, CtxAct)> {
    let a = m.apps.iter().find(|a| a.id == id);
    let mut v = vec![];
    if a.is_some_and(|a| !a.path.is_empty() || a.desktop) {
        v.push(("Run as administrator".to_string(), g::ADMIN, CtxAct::RunAdmin(id.to_string())));
    }
    if a.is_some_and(|a| !a.path.is_empty()) {
        v.push(("Open file location".to_string(), g::FOLDER, CtxAct::Locate(id.to_string())));
    }
    if m.cfg.on_start(id) {
        v.push(("Unpin from Start".to_string(), g::UNPIN, CtxAct::UnpinStart(id.to_string())));
    } else {
        v.push(("Pin to Start".to_string(), g::PIN, CtxAct::PinStart(id.to_string())));
    }
    if m.cfg.pins.iter().any(|p| p == id) {
        v.push(("Unpin from taskbar".to_string(), g::UNPIN, CtxAct::UnpinBar(id.to_string())));
    } else {
        v.push(("Pin to taskbar".to_string(), g::PIN, CtxAct::PinBar(id.to_string())));
    }
    if a.is_some_and(|a| a.packaged) {
        v.push(("App settings".to_string(), g::SETTINGS, CtxAct::AppSettings(id.to_string())));
    }
    v.push(("Uninstall".to_string(), g::DELETE, CtxAct::Uninstall(id.to_string())));
    v
}

/// Height of the labelled actions under an app's best match (wrapped pills).
pub fn best_acts_h(cv: &Canvas, m: &Model, id: &str, iw: f32, s: f32) -> f32 {
    let acts: Vec<_> = app_acts(m, id).into_iter().filter(|a| !in_card(&a.2)).collect();
    let rows = pill_rows(cv, &acts, iw, s);
    if rows == 0 { 0.0 } else { rows as f32 * (34.0 * s).round() + (6.0 * s).round() }
}

/// Run as administrator and Open file location sit inside the best match's card, left of Open (Sajjad 2026-11-28).
fn in_card(act: &CtxAct) -> bool {
    matches!(act, CtxAct::RunAdmin(_) | CtxAct::Locate(_))
}

/// The short label of an action button inside the best match's card.
fn card_label(act: &CtxAct) -> &'static str {
    if matches!(act, CtxAct::RunAdmin(_)) { "Run as admin" } else { "File location" }
}

fn pill_w(cv: &Canvas, label: &str, s: f32) -> f32 {
    (cv.measure(label, 12.5 * s, 500) + 40.0 * s).round()
}

fn pill_rows(cv: &Canvas, acts: &[(String, u32, CtxAct)], iw: f32, s: f32) -> usize {
    let mut rows = if acts.is_empty() { 0 } else { 1 };
    let mut x = 0.0;
    for (l, _, _) in acts {
        let w = pill_w(cv, l, s);
        if x > 0.0 && x + w > iw {
            rows += 1;
            x = 0.0;
        }
        x += w + 6.0 * s;
    }
    rows
}

fn scope_count(m: &Model, i: usize) -> usize {
    let r = &m.results;
    match i {
        1 => r.apps.len(),
        2 => r.files_total.max(r.files.len() as u32) as usize,
        3 => r.settings.len(),
        4 => r.windows.len(),
        _ => 0,
    }
}

/// The centred search box's corner radius (its window is rounded the same).
pub const LAUNCH_RAD: f32 = 38.0;

pub fn draw_launcher(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, w: f32, h: f32, s: f32, bar_top: f32, backdrop: Option<&ID2D1Image>) -> LauncherLayout {
    let pw = (720.0 * s).min(w - 48.0 * s).round();
    let px = ((w - pw) / 2.0).round();
    let pad = (16.0 * s).round();
    let field_h = (54.0 * s).round();
    let chip_h = (28.0 * s).round();
    let empty = m.query.text.trim().is_empty();
    // only the search box until something is typed; then the scope chips and the results under it, and the box
    // grows (smoothly) to fit them (Sajjad 2026-11-28: no recents, no buttons)
    let mut ch = pad + field_h + pad;
    if !empty {
        ch += (12.0 * s).round() + chip_h + (12.0 * s).round() + results_h(cv, m, pw - 2.0 * pad, s);
    }
    let top = if m.cfg.launcher_center { (h * 0.16).round() } else { 0.0 };
    let room = if m.cfg.launcher_center { bar_top - 12.0 * s - top } else { h * 0.78 };
    let want = ch.min(h * 0.78).min(room).round();
    let ch = m.fx.get("launch_h", want, 0.16).round();
    let py = if m.cfg.launcher_center { top } else { bar_top - 10.0 * s - ch }.round().max(8.0 * s);
    let panel = R::new(px, py, pw, ch);
    let mut hits: Vec<(R, Hit)> = vec![];
    let mut sel_rect = None;
    // very round (Sajjad 2026-11-28): the box alone is almost a pill, its field a full pill
    glass(cv, t, panel, LAUNCH_RAD * s, s, backdrop, true, m.cfg.blur);
    let ix = px + pad;
    let iw = pw - pad * 2.0;
    // 1. the field, 2. scope chips
    let field = R::new(ix, py + pad, iw, field_h);
    draw_field(cv, t, m, field, field_h / 2.0, 17.0 * s, 17.0 * s, "Search apps, files, settings and windows", true, &mut hits, s);
    if empty {
        return with_ctx(cv, t, m, panel, field, hits, sel_rect, s);
    }
    // the results grow out under the box: clipped to the glass while it grows
    cv.clip(R::new(px, field.b(), pw, (panel.b() - field.b()).max(0.0)));
    let y = draw_chips(cv, t, m, ix, field.b() + (12.0 * s).round(), &mut hits, s) + (12.0 * s).round();
    sel_rect = draw_results(cv, t, m, icons, ix, iw, y, panel.b() - pad, &mut hits, s);
    cv.unclip();
    hits.retain(|(r, _)| r.y < panel.b());
    with_ctx(cv, t, m, panel, field, hits, sel_rect, s)
}

/// The in-page menu on top of a page; its rows are hit first.
#[allow(clippy::too_many_arguments)]
fn with_ctx(cv: &Canvas, t: &Theme, m: &Model, panel: R, field: R, hits: Vec<(R, Hit)>, sel: Option<R>, s: f32) -> LauncherLayout {
    let (_, mut v) = draw_ctx(cv, t, m, panel, s);
    v.extend(hits);
    LauncherLayout { panel, field, hits: v, sel }
}

fn main_label(h: &SHit) -> &'static str {
    match h.kind {
        "window" => "Switch to",
        "setting" => match rtbcore::settings::find(&h.target).map(|s| s.kind) {
            Some(rtbcore::settings::Kind::Link) => "Open",
            _ => "Change",
        },
        "action" => "Do it",
        "ai" => "Ask",
        _ => "Open",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn letters() {
        assert_eq!(letter_of("chrome"), "C");
        assert_eq!(letter_of("7-Zip"), "#");
        assert_eq!(letter_of("== ElAmigos"), "E");
        assert_eq!(letter_of("تلگرام"), "ت");
        assert_eq!(letter_of("كتاب"), "ک");
        let apps: Vec<App> = ["Zed", "آینه", "8x8", "abc", "Bale", "پیوند"].iter().map(|n| App { name: n.to_string(), id: n.to_string(), ..Default::default() }).collect();
        let g = app_groups(&apps);
        let heads: Vec<&str> = g.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(heads, ["#", "A", "B", "Z", "آ", "پ"]);
    }
}
