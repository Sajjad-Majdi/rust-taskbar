//! Keyboard navigation & gliding focus ring (G6) across the bar, every panel, and every menu.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::{BarLayout, Hit, hit_island};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Interactive bar hits sorted by island (LEFT, APPS, STATUS) and position along each island.
pub fn ordered_bar_hits(lay: &BarLayout) -> Vec<(R, Hit)> {
    let mut out: Vec<(R, Hit)> = lay
        .hits
        .iter()
        .copied()
        .filter(|(_, h)| !matches!(h, Hit::Activity(_)))
        .collect();
    out.sort_by(|(ra, ha), (rb, hb)| {
        let ia = hit_island(ha).unwrap_or(9);
        let ib = hit_island(hb).unwrap_or(9);
        ia.cmp(&ib).then_with(|| {
            let vert = ia < 3 && lay.edge[ia].vertical();
            let (pa, pb) = if vert { (ra.y, rb.y) } else { (ra.x, rb.x) };
            pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    out
}

/// First focusable hit in island `isl` (or any island if empty).
pub fn first_bar_hit(lay: &BarLayout, isl: usize) -> Option<Hit> {
    let all = ordered_bar_hits(lay);
    if isl == APPS {
        // Win+T focuses the first dock app if present, else Start
        if let Some((_, h)) = all.iter().find(|(_, h)| matches!(h, Hit::Dock(_))) {
            return Some(*h);
        }
    } else if isl == STATUS {
        // Win+B focuses the tray chevron first (like Windows)
        if let Some((_, h)) = all.iter().find(|(_, h)| *h == Hit::Tray) {
            return Some(*h);
        }
    }
    all.iter().find(|(_, h)| hit_island(h) == Some(isl)).or_else(|| all.first()).map(|(_, h)| *h)
}

/// Step focus across bar hits by `delta` (+1 or -1), optionally restricted to one island, wrapping around.
pub fn step_bar(lay: &BarLayout, current: Option<Hit>, delta: i32, island_only: Option<usize>) -> Option<Hit> {
    let mut items = ordered_bar_hits(lay);
    if let Some(isl) = island_only {
        items.retain(|(_, h)| hit_island(h) == Some(isl));
    }
    if items.is_empty() {
        return None;
    }
    let idx = current.and_then(|c| items.iter().position(|(_, h)| *h == c));
    let next = match idx {
        Some(i) => (i as isize + delta as isize).rem_euclid(items.len() as isize) as usize,
        None => if delta >= 0 { 0 } else { items.len() - 1 },
    };
    Some(items[next].1)
}

/// Interactive panel hits deduplicated and ordered for Tab / Shift+Tab navigation.
pub fn ordered_panel_hits(hits: &[(R, Hit)]) -> Vec<(R, Hit)> {
    let mut out: Vec<(R, Hit)> = Vec::with_capacity(hits.len());
    for &(r, h) in hits {
        if r.w <= 1.0 || r.h <= 1.0 || matches!(h, Hit::FOut | Hit::FCard) {
            continue;
        }
        if !out.iter().any(|(_, prev)| *prev == h) {
            out.push((r, h));
        }
    }
    // Preserve exact row order for menus and context menus.
    let is_menu = out.iter().all(|(_, h)| matches!(h, Hit::Menu(_) | Hit::Ctx(_)));
    if !is_menu {
        out.sort_by(|(a, _), (b, _)| {
            let ra = (a.cy() / 16.0).round() as i32;
            let rb = (b.cy() / 16.0).round() as i32;
            ra.cmp(&rb).then_with(|| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
        });
    }
    out
}

/// Step linearly (Tab / Shift+Tab or menu Up / Down) through panel hits, wrapping cleanly.
pub fn step_linear(hits: &[(R, Hit)], current: Option<Hit>, delta: i32) -> Option<Hit> {
    let items = ordered_panel_hits(hits);
    if items.is_empty() {
        return None;
    }
    let idx = current.and_then(|c| items.iter().position(|(_, h)| *h == c));
    let next = match idx {
        Some(i) => (i as isize + delta as isize).rem_euclid(items.len() as isize) as usize,
        None => if delta >= 0 { 0 } else { items.len() - 1 },
    };
    Some(items[next].1)
}

/// 2D spatial arrow step across panel hits; falls back to linear step when no item lies in `dir`.
pub fn step_spatial(hits: &[(R, Hit)], current: Option<Hit>, dir: Dir) -> Option<Hit> {
    let items = ordered_panel_hits(hits);
    if items.is_empty() {
        return None;
    }
    let Some(cur_idx) = current.and_then(|c| items.iter().position(|(_, h)| *h == c)) else {
        return Some(items[0].1);
    };
    // Pure vertical menus always step linearly on Up/Down.
    if items.iter().all(|(_, h)| matches!(h, Hit::Menu(_) | Hit::Ctx(_))) {
        return match dir {
            Dir::Up => step_linear(hits, current, -1),
            Dir::Down => step_linear(hits, current, 1),
            _ => current,
        };
    }
    let cr = items[cur_idx].0;
    let (cx, cy) = (cr.cx(), cr.cy());
    let mut best: Option<(f32, usize)> = None;
    for (i, (r, _)) in items.iter().enumerate() {
        if i == cur_idx {
            continue;
        }
        let dx = r.cx() - cx;
        let dy = r.cy() - cy;
        let (primary, perp) = match dir {
            Dir::Right => (dx, dy.abs()),
            Dir::Left => (-dx, dy.abs()),
            Dir::Down => (dy, dx.abs()),
            Dir::Up => (-dy, dx.abs()),
        };
        if primary <= 4.0 {
            continue;
        }
        let score = primary + perp * 2.4;
        if best.is_none_or(|(bs, _)| score < bs) {
            best = Some((score, i));
        }
    }
    if let Some((_, idx)) = best {
        return Some(items[idx].1);
    }
    // Wrap cleanly along primary axis when at an edge
    match dir {
        Dir::Right | Dir::Down => step_linear(hits, current, 1),
        Dir::Left | Dir::Up => step_linear(hits, current, -1),
    }
}

/// Toggle `WS_EX_NOACTIVATE` on a bar island window so it can hold real keyboard focus during Win+T / Win+B.
pub fn set_noactivate(h: HWND, noactivate: bool) {
    if h.0.is_null() {
        return;
    }
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let next = if noactivate { ex | WS_EX_NOACTIVATE.0 } else { ex & !WS_EX_NOACTIVATE.0 };
        if next != ex {
            SetWindowLongPtrW(h, GWL_EXSTYLE, next as isize);
        }
    }
}

/// Draw a gliding accent focus ring around `target` using `fx` (140 ms cubic ease-out).
/// Returns true if the ring is still gliding.
#[allow(clippy::too_many_arguments)]
pub fn draw_focus_ring(cv: &Canvas, t: &Theme, fx: &mut Fx, key: &str, target: R, rad: f32, s: f32) -> bool {
    let x = fx.get(&format!("{key}:x"), target.x, 0.14);
    let y = fx.get(&format!("{key}:y"), target.y, 0.14);
    let w = fx.get(&format!("{key}:w"), target.w, 0.14);
    let h = fx.get(&format!("{key}:h"), target.h, 0.14);
    let r = R::new(x, y, w.max(4.0), h.max(4.0)).inset(1.0 * s, 1.0 * s);
    let rr = rad.min(r.w / 2.0).min(r.h / 2.0);
    let outer_w = (2.0 * s).max(1.5);
    let inner_c = if t.dark { C(1.0, 1.0, 1.0, 0.55) } else { C(0.0, 0.0, 0.0, 0.25) };
    cv.stroke_round(r.inset(outer_w * 0.75, outer_w * 0.75), (rr - outer_w * 0.5).max(0.0), inner_c, 1.0 * s);
    cv.stroke_round(r, rr, t.accent, outer_w);
    fx.running()
}

/// Snap the focus ring immediately to `target` (first focus appearance without flying from (0,0)).
pub fn snap_focus_ring(fx: &mut Fx, key: &str, target: R) {
    fx.snap(&format!("{key}:x"), target.x);
    fx.snap(&format!("{key}:y"), target.y);
    fx.snap(&format!("{key}:w"), target.w);
    fx.snap(&format!("{key}:h"), target.h);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_focus_orders_islands_and_wraps() {
        let mut lay = BarLayout::default();
        lay.hits.push((R::new(1600.0, 0.0, 40.0, 44.0), Hit::Clock));
        lay.hits.push((R::new(800.0, 0.0, 44.0, 44.0), Hit::Dock(0)));
        lay.hits.push((R::new(750.0, 0.0, 44.0, 44.0), Hit::Start));
        lay.hits.push((R::new(1500.0, 0.0, 34.0, 44.0), Hit::Tray));
        lay.hits.push((R::new(20.0, 0.0, 60.0, 44.0), Hit::Workspace(0)));

        let ord: Vec<Hit> = ordered_bar_hits(&lay).into_iter().map(|(_, h)| h).collect();
        assert_eq!(ord, vec![Hit::Workspace(0), Hit::Start, Hit::Dock(0), Hit::Tray, Hit::Clock]);

        assert_eq!(first_bar_hit(&lay, APPS), Some(Hit::Dock(0)));
        assert_eq!(first_bar_hit(&lay, STATUS), Some(Hit::Tray));
        assert_eq!(step_bar(&lay, Some(Hit::Clock), 1, None), Some(Hit::Workspace(0)));
        assert_eq!(step_bar(&lay, Some(Hit::Workspace(0)), -1, None), Some(Hit::Clock));
        assert_eq!(step_bar(&lay, Some(Hit::Start), 1, Some(APPS)), Some(Hit::Dock(0)));
        assert_eq!(step_bar(&lay, Some(Hit::Dock(0)), 1, Some(APPS)), Some(Hit::Start));
    }

    #[test]
    fn menu_linear_navigation_wraps() {
        let hits = vec![
            (R::new(10.0, 10.0, 200.0, 36.0), Hit::Menu(0)),
            (R::new(10.0, 46.0, 200.0, 36.0), Hit::Menu(1)),
            (R::new(10.0, 82.0, 200.0, 36.0), Hit::Menu(3)),
        ];
        assert_eq!(step_linear(&hits, None, 1), Some(Hit::Menu(0)));
        assert_eq!(step_linear(&hits, Some(Hit::Menu(0)), 1), Some(Hit::Menu(1)));
        assert_eq!(step_linear(&hits, Some(Hit::Menu(3)), 1), Some(Hit::Menu(0)));
        assert_eq!(step_linear(&hits, Some(Hit::Menu(0)), -1), Some(Hit::Menu(3)));
    }

    #[test]
    fn spatial_grid_navigation_moves_in_2d() {
        let hits = vec![
            (R::new(10.0, 10.0, 80.0, 40.0), Hit::QTile(0)),
            (R::new(100.0, 10.0, 80.0, 40.0), Hit::QTile(1)),
            (R::new(10.0, 60.0, 80.0, 40.0), Hit::QTile(2)),
            (R::new(100.0, 60.0, 80.0, 40.0), Hit::QTile(3)),
        ];
        assert_eq!(step_spatial(&hits, Some(Hit::QTile(0)), Dir::Right), Some(Hit::QTile(1)));
        assert_eq!(step_spatial(&hits, Some(Hit::QTile(0)), Dir::Down), Some(Hit::QTile(2)));
        assert_eq!(step_spatial(&hits, Some(Hit::QTile(3)), Dir::Up), Some(Hit::QTile(1)));
        assert_eq!(step_spatial(&hits, Some(Hit::QTile(3)), Dir::Left), Some(Hit::QTile(2)));
    }
}
