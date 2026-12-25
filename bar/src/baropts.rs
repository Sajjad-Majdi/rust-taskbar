//! Bar customization helpers (G14): icon size metrics (small/normal/large),
//! uncombined ("never combine") dock items with window labels, and labeled tile rendering.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::{EDGE, FULL_H, ICON, ISL_H, IconCache, TILE, draw_dock_progress, draw_overlay_badge, wall_mark};
use rtbcore::apps::App;
use rtbcore::winlist::WinInfo;
use std::collections::HashMap;

pub const SIZE_SMALL: u8 = 0;
pub const SIZE_NORMAL: u8 = 1;
pub const SIZE_LARGE: u8 = 2;

/// Target and minimum widths for uncombined window-label pills at 100% DPI.
pub const LABEL_W: f32 = 156.0;
pub const MIN_LABEL_W: f32 = 96.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeMetrics {
    pub isl_h: f32,
    pub full_h: f32,
    pub tile: f32,
    pub icon: f32,
    pub min_tile: f32,
}

/// Bar height, tile size, and icon size for Small (0), Normal (1 = existing defaults), and Large (2).
pub fn size_metrics(icon_size: u8) -> SizeMetrics {
    match icon_size {
        SIZE_SMALL => SizeMetrics { isl_h: 44.0, full_h: 40.0, tile: 36.0, icon: 22.0, min_tile: 30.0 },
        SIZE_LARGE => SizeMetrics { isl_h: 64.0, full_h: 56.0, tile: 52.0, icon: 34.0, min_tile: 38.0 },
        SIZE_NORMAL.. => SizeMetrics { isl_h: ISL_H, full_h: FULL_H, tile: TILE, icon: ICON, min_tile: crate::overflow::MIN_TILE },
    }
}

/// Strip window height (for full-width bar) based on current icon size.
pub fn strip_height(cfg: &Config, s: f32) -> i32 {
    let sm = size_metrics(cfg.icon_size);
    ((sm.isl_h + EDGE * 2.0) * s).ceil() as i32
}

/// Build uncombined ("never combine") dock items: unrunning pinned apps remain compact icons;
/// every open window becomes its own dock item showing that window's title.
pub fn dock_uncombined(pins: &[String], apps: &[App], wins: &[WinInfo], fg: isize, monitor: Option<isize>) -> Vec<DockItem> {
    let mut wins: Vec<&WinInfo> = wins.iter().collect();
    wins.sort_by_key(|w| w.seq);
    let mut used = vec![false; wins.len()];
    let mut out = vec![];

    let app_keys: Vec<String> = apps.iter().map(|a| a.group_key()).collect();
    let mut by_id: HashMap<&str, usize> = HashMap::with_capacity(apps.len());
    let mut by_group: HashMap<&str, usize> = HashMap::with_capacity(apps.len());
    let mut by_path: HashMap<String, usize> = HashMap::with_capacity(apps.len());
    for (idx, a) in apps.iter().enumerate() {
        by_id.entry(a.id.as_str()).or_insert(idx);
        by_group.entry(app_keys[idx].as_str()).or_insert(idx);
        if !a.path.is_empty() {
            by_path.entry(a.path.to_lowercase()).or_insert(idx);
        }
    }
    let shared = shared_exes(apps);

    let win_label = |w: &WinInfo, fallback: &str| {
        let t = w.title.trim();
        if !t.is_empty() { t.to_string() } else { fallback.to_string() }
    };

    for p in pins {
        if let Some(&idx) = by_id.get(p.as_str()) {
            let a = &apps[idx];
            let key = if shared.contains(&app_keys[idx]) { a.id.clone() } else { app_keys[idx].clone() };
            let (ws, here) = claim(&wins, &mut used, monitor, |w| app_owns(a, &app_keys[idx], w, &by_id, &shared));
            if here {
                for w in &ws {
                    out.push(DockItem {
                        key: format!("win:{}", w.hwnd),
                        name: win_label(w, &a.name),
                        icon: format!("app:{}", a.id),
                        app_id: Some(a.id.clone()),
                        windows: vec![w.hwnd],
                        active: w.hwnd == fg,
                        attention: w.attention,
                        pinned: true,
                        folder: false,
                    });
                }
            } else {
                // none on this screen: one button for the pin, standing for the windows on the others
                let mut it = DockItem {
                    key,
                    name: a.name.clone(),
                    icon: format!("app:{}", a.id),
                    app_id: Some(a.id.clone()),
                    pinned: true,
                    ..Default::default()
                };
                put_windows(&mut it, &ws, fg);
                out.push(it);
            }
        } else if let Some(path) = p.strip_prefix(PATH_PIN) {
            let fallback = path_pin_name(path);
            let target = pin_exe(path);
            let (ws, here) = claim(&wins, &mut used, monitor, |w| path_owns(path, &target, w, &by_id, &shared));
            if here {
                for w in &ws {
                    out.push(DockItem {
                        key: format!("win:{}", w.hwnd),
                        name: win_label(w, &fallback),
                        icon: format!("exe:{path}"),
                        app_id: Some(p.clone()),
                        windows: vec![w.hwnd],
                        active: w.hwnd == fg,
                        attention: w.attention,
                        pinned: true,
                        folder: false,
                    });
                }
            } else {
                let mut it = DockItem {
                    key: path.to_lowercase(),
                    name: fallback,
                    icon: format!("exe:{path}"),
                    app_id: Some(p.clone()),
                    pinned: true,
                    folder: is_folder(path),
                    ..Default::default()
                };
                put_windows(&mut it, &ws, fg);
                out.push(it);
            }
        } else if !p.starts_with("folder:") {
            let fallback = lost_pin_name(p);
            let (ws, here) = claim(&wins, &mut used, monitor, |w| w.group == *p || (!w.aumid.is_empty() && w.aumid == *p));
            if here {
                for w in &ws {
                    out.push(DockItem {
                        key: format!("win:{}", w.hwnd),
                        name: win_label(w, &fallback),
                        icon: format!("app:{p}"),
                        app_id: Some(p.clone()),
                        windows: vec![w.hwnd],
                        active: w.hwnd == fg,
                        attention: w.attention,
                        pinned: true,
                        folder: false,
                    });
                }
            } else {
                let mut it = DockItem {
                    key: p.clone(),
                    name: fallback,
                    icon: format!("app:{p}"),
                    app_id: Some(p.clone()),
                    pinned: true,
                    ..Default::default()
                };
                put_windows(&mut it, &ws, fg);
                out.push(it);
            }
        }
    }

    for (i, w) in wins.iter().enumerate() {
        if used[i] || monitor.is_some_and(|m| w.monitor != m) {
            continue;
        }
        let app_idx = by_group
            .get(w.group.as_str())
            .copied()
            .filter(|_| !shared.contains(&w.group))
            .or_else(|| (!w.aumid.is_empty()).then(|| by_id.get(w.aumid.as_str()).copied()).flatten())
            .or_else(|| (!w.exe.is_empty()).then(|| w.exe.to_lowercase()).filter(|e| !shared.contains(e)).and_then(|e| by_path.get(&e).copied()));
        let app = app_idx.map(|k| &apps[k]);
        let fallback = app
            .map(|a| a.name.clone())
            .unwrap_or_else(|| std::path::Path::new(&w.exe).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        let icon = match app {
            Some(a) => format!("app:{}", a.id),
            None if !w.exe.is_empty() => format!("exe:{}", w.exe),
            None => format!("hwnd:{}", w.hwnd),
        };
        let app_id = app.map(|a| a.id.clone()).or_else(|| exe_pin(&w.exe));
        out.push(DockItem {
            key: format!("win:{}", w.hwnd),
            name: win_label(w, &fallback),
            icon,
            app_id,
            windows: vec![w.hwnd],
            active: w.hwnd == fg,
            attention: w.attention,
            pinned: false,
            folder: false,
        });
    }
    out
}

/// Draw a wide labeled window tile (`[icon] [window title]`) when "never combine" is active.
#[allow(clippy::too_many_arguments)]
pub fn draw_labeled_tile(
    cv: &Canvas,
    t: &Theme,
    m: &mut Model,
    icons: &mut IconCache,
    d: &DockItem,
    r: R,
    edge: Edge,
    icon_px: u32,
    s: f32,
    hovered: bool,
) {
    let rad = 11.0 * s;
    if d.active {
        cv.fill_round(r, rad, t.accent_soft.a(t.accent_soft.3 * 0.9));
        cv.stroke_round(r, rad, t.accent.a(0.35), 1.0);
    } else if hovered {
        cv.fill_round(r, rad, t.hover);
        cv.stroke_round(r, rad, t.tile_border, 1.0);
    } else {
        cv.fill_round(r, rad, t.tile.a(t.tile.3 * 0.65));
        cv.stroke_round(r, rad, t.tile_border.a(t.tile_border.3 * 0.7), 1.0);
    }
    if d.attention {
        cv.fill_round(r, rad, t.warn.a(crate::ui::attention_alpha(m)));
    }
    let badge = m.dock_badge(d).cloned();
    if let Some(wb) = &badge {
        draw_dock_progress(cv, t, wb, r, s);
    }
    let isz = (icon_px as f32).min(r.h - 10.0 * s).max(14.0 * s).round();
    let ir = R::new((r.x + 8.0 * s).round(), (r.cy() - isz / 2.0).round(), isz, isz);
    let live_key = m.dock_icon_key(d);
    let bmp = icons
        .get(cv, m, &live_key, isz as u32)
        .or_else(|| if live_key != d.icon { icons.get(cv, m, &d.icon, isz as u32) } else { None });
    match bmp {
        Some(b) => {
            cv.bitmap_shadow(&b, ir, 1.2 * s, 1.1 * s, if t.dark { 0.45 } else { 0.25 });
            cv.bitmap(&b, ir, 1.0);
        }
        None => {
            cv.fill_round(ir, 5.0 * s, t.tile);
            let ch = d.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            cv.text(&ch, ir, 11.0 * s, 600, Align::Center, t.text);
        }
    }
    if let Some(wb) = &badge {
        draw_overlay_badge(cv, t, m, icons, wb, ir, s);
    }
    let tx = ir.r() + 7.0 * s;
    let tw = (r.r() - 8.0 * s - tx).max(0.0);
    if tw > 8.0 * s {
        cv.text_mixed(&d.name, R::new(tx, r.y, tw, r.h - 2.0 * s), 12.0 * s, if d.active { 600 } else { 500 }, Align::Left, if d.active { t.text } else { t.text2 });
    }
    let (mw, c) = if d.active { (20.0 * s, t.accent) } else if d.attention { (20.0 * s, t.warn) } else { (6.0 * s, t.text3) };
    cv.fill_round(wall_mark(r, edge, 0.0, mw, 2.5 * s, 3.0 * s), 1.25 * s, c);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_metrics_monotonic_and_normal_matches_defaults() {
        let sm = size_metrics(SIZE_SMALL);
        let nm = size_metrics(SIZE_NORMAL);
        let lg = size_metrics(SIZE_LARGE);
        assert_eq!(nm.isl_h, ISL_H);
        assert_eq!(nm.full_h, FULL_H);
        assert_eq!(nm.tile, TILE);
        assert_eq!(nm.icon, ICON);
        assert!(sm.isl_h < nm.isl_h && nm.isl_h < lg.isl_h);
        assert!(sm.tile < nm.tile && nm.tile < lg.tile);
        assert!(sm.icon < nm.icon && nm.icon < lg.icon);
    }

    #[test]
    fn never_combine_splits_windows_with_labels() {
        let app = App { id: "notepad".into(), name: "Notepad".into(), path: "C:\\notepad.exe".into(), ..Default::default() };
        let w1 = WinInfo { hwnd: 1, title: "a.txt - Notepad".into(), exe: "C:\\notepad.exe".into(), group: app.group_key(), seq: 1, ..Default::default() };
        let w2 = WinInfo { hwnd: 2, title: "b.txt - Notepad".into(), exe: "C:\\notepad.exe".into(), group: app.group_key(), seq: 2, ..Default::default() };
        let w3 = WinInfo { hwnd: 3, title: "Terminal".into(), exe: "C:\\wt.exe".into(), group: "wt".into(), seq: 3, ..Default::default() };
        let items = dock_uncombined(&["notepad".into(), "unused".into()], &[app], &[w1, w2, w3], 2, None);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].name, "a.txt - Notepad");
        assert_eq!(items[0].windows, vec![1]);
        assert!(!items[0].active);
        assert_eq!(items[1].name, "b.txt - Notepad");
        assert_eq!(items[1].windows, vec![2]);
        assert!(items[1].active);
        assert!(items[2].windows.is_empty()); // unrunning pin stays compact
        assert_eq!(items[3].name, "Terminal");
        assert!(!items[3].pinned);
    }
}
