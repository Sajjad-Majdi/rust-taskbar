//! Taskbar apps overflow (G2): keeps dock tiles at a readable size inside their island in both bar
//! modes and on small screens, placing remaining apps behind one overflow button with a compact panel.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::{Hit, IconCache, draw_dock_progress, draw_overlay_badge, glass, pop_place, to_wall, wall_mark};

/// Minimum readable tile size at 100% DPI (never shrinks below this while dock items are shown).
pub const MIN_TILE: f32 = 34.0;
/// Segoe Fluent Icons "More" (three dots), used for the overflow button.
pub const GLYPH_MORE: u32 = 0xE712;

/// Result of fitting the apps island (Start + Search + visible dock tiles + optional overflow button).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DockFit {
    pub tile: f32,
    pub visible: usize,
    pub overflow: bool,
    pub has_div: bool,
    pub isl_len: f32,
    pub isl_start: f32,
}

fn island_len(count: usize, overflow: bool, has_div: bool, tile: f32, pad: f32, s: f32) -> f32 {
    let lead_div = if count > 0 || overflow { 13.0 * s } else { 0.0 };
    let pin_div = if has_div { 13.0 * s } else { 0.0 };
    (pad * 2.0 + 2.0 * tile + lead_div + (count + usize::from(overflow)) as f32 * tile + pin_div).round()
}

fn place_along(aw: f32, min_p: f32, max_p: f32, screen_span: f32, apps_left: bool, moved: bool) -> f32 {
    if moved {
        return 0.0;
    }
    if apps_left {
        return min_p.round();
    }
    let hi = (max_p - aw).max(min_p);
    ((screen_span - aw) / 2.0).round().clamp(min_p, hi).round()
}

/// Fit `n` dock tiles (first `pinned` are pinned) inside `[min_p, max_p]` along an axis of length `screen_span`.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn fit_dock(
    n: usize,
    pinned: usize,
    tile_base: f32,
    pad: f32,
    s: f32,
    min_p: f32,
    max_p: f32,
    screen_span: f32,
    apps_left: bool,
    moved: bool,
) -> DockFit {
    fit_dock_min(n, pinned, tile_base, MIN_TILE * s, pad, s, min_p, max_p, screen_span, apps_left, moved)
}

/// Like `fit_dock`, with an explicit readable minimum tile floor (for Small / Normal / Large densities).
#[allow(clippy::too_many_arguments)]
pub fn fit_dock_min(
    n: usize,
    pinned: usize,
    tile_base: f32,
    min_tile_px: f32,
    pad: f32,
    s: f32,
    min_p: f32,
    max_p: f32,
    screen_span: f32,
    apps_left: bool,
    moved: bool,
) -> DockFit {
    let avail = (max_p - min_p).max(0.0);
    let min_tile = min_tile_px.min(tile_base).max(1.0);

    // Phase 1: try fitting all `n` items without overflow, shifting inside [min_p, max_p] before shrinking.
    let has_div_all = pinned > 0 && pinned < n;
    let mut tile = tile_base;
    loop {
        let aw = island_len(n, false, has_div_all, tile, pad, s);
        if aw <= avail + 0.5 {
            let isl_start = place_along(aw, min_p, max_p, screen_span, apps_left, moved);
            return DockFit { tile, visible: n, overflow: false, has_div: has_div_all, isl_len: aw, isl_start };
        }
        if tile <= min_tile + 0.01 {
            break;
        }
        tile = (tile - 1.0 * s).max(min_tile);
    }

    if n == 0 {
        // Only Start + Search; fit as cleanly as possible inside avail.
        let t = ((avail - pad * 2.0) / 2.0).clamp(24.0 * s, min_tile).floor();
        let aw = island_len(0, false, false, t, pad, s);
        let isl_start = place_along(aw, min_p, max_p, screen_span, apps_left, moved);
        return DockFit { tile: t, visible: 0, overflow: false, has_div: false, isl_len: aw, isl_start };
    }

    // Phase 2: overflow at readable `min_tile` (keep largest `vis < n` that fits alongside the overflow button).
    let tile = min_tile;
    for vis in (0..n).rev() {
        let has_div = pinned > 0 && pinned < vis;
        let aw = island_len(vis, true, has_div, tile, pad, s);
        if aw <= avail + 0.5 {
            let isl_start = place_along(aw, min_p, max_p, screen_span, apps_left, moved);
            return DockFit { tile, visible: vis, overflow: true, has_div, isl_len: aw, isl_start };
        }
    }

    // Extreme narrow screen: even Start + Search + Overflow at min_tile exceeds avail; show 0 dock items + Overflow.
    let t = ((avail - pad * 2.0 - 13.0 * s) / 3.0).clamp(24.0 * s, min_tile).floor();
    let aw = island_len(0, true, false, t, pad, s);
    let isl_start = place_along(aw, min_p, max_p, screen_span, apps_left, moved);
    DockFit { tile: t, visible: 0, overflow: true, has_div: false, isl_len: aw, isl_start }
}

/// Fit dock items in "never combine" mode where running windows are wide labeled pills (`label_w`)
/// and unrunning pinned apps stay compact (`tile`). Shrinks `label_w` down to `min_label_w` before overflowing.
#[allow(clippy::too_many_arguments)]
pub fn fit_dock_labeled(
    has_label: &[bool],
    pinned: usize,
    tile: f32,
    label_base: f32,
    min_label: f32,
    pad: f32,
    s: f32,
    min_p: f32,
    max_p: f32,
    screen_span: f32,
    apps_left: bool,
    moved: bool,
) -> (DockFit, f32) {
    let n = has_label.len();
    let avail = (max_p - min_p).max(0.0);
    let gap = 3.0 * s;
    let total_len = |count: usize, ovf: bool, has_div: bool, lw: f32| -> f32 {
        let lead_div = if count > 0 || ovf { 13.0 * s } else { 0.0 };
        let pin_div = if has_div { 13.0 * s } else { 0.0 };
        let items_w: f32 = has_label[..count]
            .iter()
            .map(|&l| if l { lw + gap } else { tile })
            .sum();
        let ovf_w = if ovf { tile } else { 0.0 };
        (pad * 2.0 + 2.0 * tile + lead_div + items_w + ovf_w + pin_div).round()
    };

    if n == 0 {
        let aw = total_len(0, false, false, label_base);
        let isl_start = place_along(aw, min_p, max_p, screen_span, apps_left, moved);
        return (DockFit { tile, visible: 0, overflow: false, has_div: false, isl_len: aw, isl_start }, label_base);
    }

    let has_div_all = pinned > 0 && pinned < n;
    let mut lw = label_base;
    loop {
        let aw = total_len(n, false, has_div_all, lw);
        if aw <= avail + 0.5 {
            let isl_start = place_along(aw, min_p, max_p, screen_span, apps_left, moved);
            return (DockFit { tile, visible: n, overflow: false, has_div: has_div_all, isl_len: aw, isl_start }, lw);
        }
        if lw <= min_label + 0.01 {
            break;
        }
        lw = (lw - 4.0 * s).max(min_label);
    }

    let lw = min_label;
    for vis in (0..n).rev() {
        let has_div = pinned > 0 && pinned < vis;
        let aw = total_len(vis, true, has_div, lw);
        if aw <= avail + 0.5 {
            let isl_start = place_along(aw, min_p, max_p, screen_span, apps_left, moved);
            return (DockFit { tile, visible: vis, overflow: true, has_div, isl_len: aw, isl_start }, lw);
        }
    }

    let aw = total_len(0, true, false, lw);
    let isl_start = place_along(aw, min_p, max_p, screen_span, apps_left, moved);
    (DockFit { tile, visible: 0, overflow: true, has_div: false, isl_len: aw, isl_start }, lw)
}

/// Draw the overflow button on the apps island (matches Start/Search open animation + dock status marks).
#[allow(clippy::too_many_arguments)]
pub fn draw_overflow_button(
    cv: &Canvas,
    t: &Theme,
    m: &mut Model,
    dock: &[DockItem],
    start: usize,
    r: R,
    edge: Edge,
    s: f32,
    hover: bool,
) {
    let rest = dock.get(start..).unwrap_or(&[]);
    let any_active = rest.iter().any(|d| d.active);
    let any_att = rest.iter().any(|d| d.attention);
    let any_open = rest.iter().any(|d| !d.windows.is_empty());

    let on = m.fxb.get(&format!("pg:ovf:{}", m.bar_i), if m.page_on == Some(Hit::DockOverflow) { 1.0 } else { 0.0 }, 0.16);
    if on > 0.001 {
        cv.fill_round(r, 13.0 * s, t.accent_soft.a(t.accent_soft.3 * 0.8 * on));
        let mw = 16.0 * s * on;
        cv.fill_round(wall_mark(r, edge, 0.0, mw, 3.0 * s, 4.0 * s), 1.5 * s, t.accent.a(on));
    } else if any_active {
        cv.fill_round(r, 13.0 * s, t.accent_soft.a(t.accent_soft.3 * 0.65));
    } else if hover {
        cv.fill_round(r, 13.0 * s, t.hover);
    }
    if any_att && on <= 0.001 {
        let a = crate::ui::attention_alpha(m);
        cv.fill_round(r, 13.0 * s, t.warn.a(a));
    }
    cv.glyph(GLYPH_MORE, r, 15.0 * s, if on > 0.5 || any_active { t.text } else { t.text2 });

    // Status mark at the wall side when closed so hidden running/active/flashing apps stay visible
    if on <= 0.01 && any_open {
        let (mw, c) = if any_active {
            (16.0 * s, t.accent)
        } else if any_att {
            (16.0 * s, t.warn)
        } else {
            (5.0 * s, t.text3)
        };
        cv.fill_round(wall_mark(r, edge, 0.0, mw, 3.0 * s, 4.0 * s), 1.5 * s, c);
    }
}

/// Compact floating glass panel for overflowed dock apps (`dock[start..]`).
/// Emits `Hit::Dock(i)` with each item's real dock index `i`.
#[allow(clippy::too_many_arguments)]
pub fn draw_dock_overflow(
    cv: &Canvas,
    t: &Theme,
    m: &mut Model,
    icons: &mut IconCache,
    dock: &[DockItem],
    start: usize,
    anchor: R,
    s: f32,
) -> (R, Vec<(R, Hit)>, Vec<R>) {
    let count = dock.len().saturating_sub(start);
    let cols = count.clamp(1, 6);
    let total_rows = count.max(1).div_ceil(cols);
    let vis_rows = total_rows.min(5);
    let cell = (46.0 * s).round();
    let pad = (8.0 * s).round();
    let pw = (cols as f32 * cell + pad * 2.0).round();
    let body_h = (vis_rows as f32 * cell).round();
    let ph = (body_h + pad * 2.0).round();

    let (sw, sh) = (if m.scr_w > 0.0 { m.scr_w } else { 1e5 }, if m.scr_h > 0.0 { m.scr_h } else { 1e5 });
    let (px, py) = pop_place(anchor, pw, ph, sw, sh, 10.0 * s, m.pop_edge, false, s);
    let (px, py) = to_wall(px, py, pw, ph, m.pop_isl, sw, sh, m.pop_edge, s);
    let panel = R::new(px, py, pw, ph).snap();
    glass(cv, t, panel, 14.0 * s, s, None, true, m.cfg.blur);

    let max_scroll = ((total_rows as f32 * cell) - body_h).max(0.0);
    m.ovf_scroll = m.ovf_scroll.clamp(0.0, max_scroll);
    let scroll = m.ovf_scroll;

    let body = R::new(panel.x + pad, panel.y + pad, pw - pad * 2.0, body_h);
    let icon_px = (26.0 * s).round() as u32;
    let mut hits = vec![];
    cv.clip(body);
    for (slot, i) in (start..dock.len()).enumerate() {
        let d = &dock[i];
        let col = slot % cols;
        let row = slot / cols;
        let r = R::new(
            body.x + col as f32 * cell + 2.0 * s,
            (body.y + row as f32 * cell - scroll).round() + 2.0 * s,
            cell - 4.0 * s,
            cell - 4.0 * s,
        );
        if r.b() <= body.y || r.y >= body.b() {
            continue;
        }
        let hit = Hit::Dock(i);
        let hk = m.fx.get(&format!("ovf:{i}"), if m.hover == Some(hit) { 1.0 } else { 0.0 }, 0.12);
        let pk = m.fx.get(&format!("ovfp:{i}"), if m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.08);
        if d.active {
            cv.fill_round(r, 11.0 * s, t.accent_soft.a(t.accent_soft.3 * 0.8));
        } else if hk > 0.001 {
            cv.fill_round(r, 11.0 * s, t.hover.a(t.hover.3 * hk));
        }
        if d.attention {
            cv.fill_round(r, 11.0 * s, t.warn.a(crate::ui::attention_alpha(m)));
        }
        let badge = m.dock_badge(d).cloned();
        if let Some(wb) = &badge {
            draw_dock_progress(cv, t, wb, r, s);
        }
        let isz = (icon_px as f32 * (1.0 - 0.1 * pk)).round();
        let ir = R::new((r.cx() - isz / 2.0).round(), (r.cy() - isz / 2.0 - 1.5 * s).round(), isz, isz);
        let live_key = m.dock_icon_key(d);
        let bmp = icons
            .get(cv, m, &live_key, icon_px)
            .or_else(|| if live_key != d.icon { icons.get(cv, m, &d.icon, icon_px) } else { None });
        match bmp {
            Some(b) => {
                cv.bitmap_shadow(&b, ir, 1.4 * s, 1.3 * s, if t.dark { 0.50 } else { 0.28 });
                cv.bitmap(&b, ir, 1.0);
            }
            None => {
                cv.fill_round(ir, 6.0 * s, t.tile);
                let ch = d.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                cv.text(&ch, ir, 12.0 * s, 600, Align::Center, t.text);
            }
        }
        if let Some(wb) = &badge {
            draw_overlay_badge(cv, t, m, icons, wb, ir, s);
        }
        if !d.windows.is_empty() {
            let (mw, c) = if d.active {
                (14.0 * s, t.accent)
            } else if d.attention {
                (14.0 * s, t.warn)
            } else {
                (5.0 * s, t.text3)
            };
            cv.fill_round(wall_mark(r, Edge::Bottom, 0.0, mw, 2.5 * s, 3.0 * s), 1.25 * s, c);
        }
        let vis_r = R::new(r.x, r.y.max(body.y), r.w, (r.b().min(body.b()) - r.y.max(body.y)).max(0.0));
        if vis_r.h > 2.0 {
            hits.push((vis_r, hit));
        }
    }
    cv.unclip();
    (panel, hits, vec![])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_without_overflow_when_room() {
        let f = fit_dock(8, 5, 44.0, 5.0, 1.0, 180.0, 1480.0, 1920.0, false, false);
        assert!(!f.overflow);
        assert_eq!(f.visible, 8);
        assert_eq!(f.tile, 44.0);
        assert!(f.isl_start >= 180.0 && f.isl_start + f.isl_len <= 1480.0);
        assert!((f.isl_start + f.isl_len / 2.0 - 960.0).abs() <= 1.0);
    }

    #[test]
    fn shifts_before_shrinking_with_asymmetric_limits() {
        // Right side (status island) leaves less room on the right than on the left.
        let f = fit_dock(14, 10, 44.0, 5.0, 1.0, 120.0, 1320.0, 1920.0, false, false);
        assert!(!f.overflow);
        assert_eq!(f.visible, 14);
        assert_eq!(f.tile, 44.0, "should shift left into free space before shrinking");
        assert!(f.isl_start >= 120.0);
        assert!(f.isl_start + f.isl_len <= 1320.0 + 0.5);
    }

    #[test]
    fn overflows_at_readable_min_tile_for_many_apps() {
        for (n, min_p, max_p, span, s) in [
            (60, 180.0, 1460.0, 1920.0, 1.0),
            (40, 140.0, 960.0, 1366.0, 1.0),
            (30, 160.0, 1020.0, 1920.0, 1.5),
            (60, 0.0, 880.0, 1280.0, 1.0),
        ] {
            let f = fit_dock(n, 8, 44.0 * s, 5.0 * s, s, min_p, max_p, span, false, false);
            assert!(f.overflow, "n={n} span={span} s={s} must overflow");
            assert!(f.visible < n);
            assert!(f.tile >= MIN_TILE * s - 0.01, "tile {} shrank under readable min {}", f.tile, MIN_TILE * s);
            assert!(f.isl_start >= min_p - 0.5, "left overflow: {} < {}", f.isl_start, min_p);
            assert!(f.isl_start + f.isl_len <= max_p + 0.5, "right overflow: {} > {}", f.isl_start + f.isl_len, max_p);
        }
    }

    #[test]
    fn small_screen_zero_visible_keeps_all_in_overflow() {
        let f = fit_dock(12, 4, 40.0, 5.0, 1.0, 100.0, 250.0, 640.0, true, false);
        assert!(f.overflow);
        assert_eq!(f.visible, 0);
        assert!(!f.has_div);
        assert!(f.isl_len > 0.0);
    }

    #[test]
    fn moved_vertical_dock_overflows_inside_height() {
        let f = fit_dock(35, 6, 44.0, 5.0, 1.0, 8.0, 760.0, 768.0, false, true);
        assert!(f.overflow);
        assert!(f.tile >= MIN_TILE - 0.01);
        assert!(f.isl_len <= 752.5);
        assert!(f.visible > 10 && f.visible < 35);
    }

    #[test]
    fn labeled_windows_shrink_to_min_label_then_overflow() {
        let labels = vec![true; 16];
        let (f, lw) = fit_dock_labeled(&labels, 4, 44.0, 156.0, 96.0, 5.0, 1.0, 160.0, 1360.0, 1920.0, false, false);
        assert!(f.overflow);
        assert!(lw >= 96.0 - 0.01);
        assert!(f.visible > 0 && f.visible < 16);
        assert!(f.isl_start >= 160.0 && f.isl_start + f.isl_len <= 1360.5);
    }
}
