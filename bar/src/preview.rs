//! Window previews (G3): all windows of an app are reachable (>4: compact cards in rows with
//! wheel scrolling), right-click menu on any preview card, accurate hit testing, and hung-window safety.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::{Hit, IconCache, MenuAct, THUMB_H, THUMB_W, g, glass, pop_place, to_wall};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Compact preview card dimensions when an app has more than 4 windows.
pub const COMPACT_W: f32 = 168.0;
pub const COMPACT_H: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewGrid {
    pub cols: usize,
    pub total_rows: usize,
    pub vis_rows: usize,
    pub card_w: f32,
    pub card_h: f32,
    pub title_h: f32,
    pub pad: f32,
    pub row_step: f32,
    pub body_h: f32,
    pub panel_w: f32,
    pub panel_h: f32,
    pub max_scroll: f32,
}

/// Compute preview card sizing and multi-row scroll geometry for `n` windows on a `screen_w x screen_h` display.
pub fn preview_grid(n: usize, screen_w: f32, screen_h: f32, s: f32) -> PreviewGrid {
    let n = n.max(1);
    let pad = (10.0 * s).round();
    let title_h = (26.0 * s).round();
    let max_w = (screen_w - 32.0 * s).max(200.0 * s);
    let max_h = (screen_h * 0.62).max(180.0 * s);

    let (cols, card_w, card_h, total_rows, vis_rows) = if n <= 4 {
        let base_w = THUMB_W * s;
        let fit_w = ((max_w - pad) / n as f32 - pad).max(116.0 * s);
        let cw = base_w.min(fit_w).round();
        let ch = (THUMB_H * s * (cw / base_w)).round();
        (n, cw, ch, 1usize, 1usize)
    } else {
        let base_w = COMPACT_W * s;
        let max_cols = ((max_w - pad) / (base_w + pad)).floor().clamp(2.0, 6.0) as usize;
        let cols = n.min(max_cols);
        let fit_w = ((max_w - pad) / cols as f32 - pad).max(116.0 * s);
        let cw = base_w.min(fit_w).round();
        let ch = (COMPACT_H * s * (cw / base_w)).round();
        let total_rows = n.div_ceil(cols);
        let row_step = title_h + ch + pad;
        let max_vis = (((max_h - pad) / row_step).floor() as usize).clamp(1, 3);
        let vis_rows = total_rows.min(max_vis);
        (cols, cw, ch, total_rows, vis_rows)
    };

    let row_step = title_h + card_h + pad;
    let scroll_w = if total_rows > vis_rows { (8.0 * s).round() } else { 0.0 };
    let body_h = (vis_rows as f32 * row_step - pad).round();
    let panel_w = (pad + cols as f32 * (card_w + pad) + scroll_w).round();
    let panel_h = (body_h + pad * 2.0).round();
    let max_scroll = (total_rows.saturating_sub(vis_rows) as f32 * row_step).max(0.0);

    PreviewGrid { cols, total_rows, vis_rows, card_w, card_h, title_h, pad, row_step, body_h, panel_w, panel_h, max_scroll }
}

/// Non-blocking kernel check: is `hwnd` currently hung?
pub fn is_window_hung(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    let h = HWND(hwnd as *mut _);
    unsafe { IsWindow(Some(h)).as_bool() && IsHungAppWindow(h).as_bool() }
}

/// Draw the preview panel for all windows in `d`. Returns `(panel_rect, hits, live_dwm_frames)`.
#[allow(clippy::too_many_arguments)]
pub fn draw_preview_grid(
    cv: &Canvas,
    t: &Theme,
    m: &mut Model,
    icons: &mut IconCache,
    d: &DockItem,
    anchor: R,
    w: f32,
    h: f32,
    s: f32,
    hover: Option<Hit>,
) -> (R, Vec<(R, Hit)>, Vec<(R, isize)>) {
    let sh = if h > 0.0 { h } else { 1080.0 };
    let gr = preview_grid(d.windows.len(), w, sh, s);
    let (px, py) = pop_place(anchor, gr.panel_w, gr.panel_h, w, if m.scr_h > 0.0 { m.scr_h } else { 1e5 }, 12.0 * s, m.pop_edge, false, s);
    let (px, py) = to_wall(px, py, gr.panel_w, gr.panel_h, m.pop_isl, w, if m.scr_h > 0.0 { m.scr_h } else { 1e5 }, m.pop_edge, s);
    let panel = R::new(px, py, gr.panel_w, gr.panel_h).snap();
    glass(cv, t, panel, 16.0 * s, s, None, true, m.cfg.blur);

    m.prev_scroll = m.prev_scroll.clamp(0.0, gr.max_scroll);
    let scroll = m.prev_scroll;
    let body = R::new(panel.x + gr.pad, panel.y + gr.pad, gr.cols as f32 * (gr.card_w + gr.pad) - gr.pad, gr.body_h);

    let mut hits = vec![];
    let mut frames = vec![];
    let n = d.windows.len().max(1);
    let compact = d.windows.len() > 4;
    let icon_sz = if compact { (30.0 * s).round() } else { (40.0 * s).round() };

    cv.clip(body);
    for k in 0..n {
        let col = k % gr.cols;
        let row = k / gr.cols;
        let x = body.x + col as f32 * (gr.card_w + gr.pad);
        let y = (body.y + row as f32 * gr.row_step - scroll).round();
        let card_h = gr.title_h + gr.card_h;
        if y + card_h <= body.y || y >= body.b() {
            continue;
        }

        let hwnd = d.windows.get(k).copied().unwrap_or(0);
        let hung = is_window_hung(hwnd);
        let title = m.windows.iter().find(|x| x.hwnd == hwnd).map(|x| x.title.clone()).unwrap_or_else(|| d.name.clone());
        let ir = R::new(x, y + 3.0 * s, 18.0 * s, 18.0 * s);
        if let Some(b) = icons.get(cv, m, &d.icon, (18.0 * s) as u32) {
            cv.bitmap(&b, ir, 1.0);
        }
        cv.text_mixed(&title, R::new(x + 24.0 * s, y, (gr.card_w - 50.0 * s).max(20.0), gr.title_h - 2.0 * s), 12.0 * s, 500, Align::Left, t.text);
        let close = R::new(x + gr.card_w - 24.0 * s, y + 1.0 * s, 22.0 * s, 22.0 * s);
        if hover == Some(Hit::ThumbClose(k)) {
            cv.fill_round(close, 6.0 * s, t.danger.a(0.85));
        }
        cv.glyph(g::CLOSE, close, 9.0 * s, t.text2);

        let fr = R::new(x, y + gr.title_h, gr.card_w, gr.card_h);
        cv.fill_round(fr, 8.0 * s, t.tile);
        let hot = hover == Some(Hit::Thumb(k));
        cv.stroke_round(fr, 8.0 * s, if hot { t.accent } else { t.tile_border }, 1.0_f32.max(s));
        if let Some(b) = icons.get(cv, m, &d.icon, icon_sz as u32) {
            cv.bitmap(&b, R::new(fr.cx() - icon_sz / 2.0, fr.cy() - icon_sz / 2.0, icon_sz, icon_sz), if hung { 0.40 } else { 0.55 });
        }
        if hung {
            cv.text("Not responding", R::new(fr.x + 6.0 * s, fr.b() - 20.0 * s, fr.w - 12.0 * s, 16.0 * s), 10.5 * s, 500, Align::Center, t.warn);
        }

        // Clip hit boxes to viewport so off-screen rows can never intercept clicks
        let clip_rect = |r: R| {
            let y0 = r.y.max(body.y);
            let y1 = r.b().min(body.b());
            (y1 > y0 + 1.0).then(|| R::new(r.x, y0, r.w, y1 - y0))
        };
        if let Some(cr) = clip_rect(close) {
            hits.push((cr, Hit::ThumbClose(k)));
        }
        if let Some(cr) = clip_rect(R::new(x, y, gr.card_w, card_h)) {
            hits.push((cr, Hit::Thumb(k)));
        }
        // Only register DWM live thumbnails for non-hung cards completely inside the viewport
        if hwnd != 0 && !hung && fr.y >= body.y - 0.5 && fr.b() <= body.b() + 0.5 {
            frames.push((fr.inset(1.0 * s, 1.0 * s), hwnd));
        }
    }
    cv.unclip();

    // Slim scroll indicator when more rows exist
    if gr.max_scroll > 0.5 {
        let track = R::new(panel.r() - (7.0 * s).round(), body.y, (3.0 * s).round().max(2.0), body.h);
        cv.fill_round(track, track.w / 2.0, t.track.a(0.35));
        let total_h = gr.total_rows as f32 * gr.row_step - gr.pad;
        let thumb_h = (body.h * (body.h / total_h.max(1.0))).max(20.0 * s).min(body.h);
        let frac = (scroll / gr.max_scroll).clamp(0.0, 1.0);
        let ty = track.y + (body.h - thumb_h) * frac;
        cv.fill_round(R::new(track.x, ty, track.w, thumb_h), track.w / 2.0, t.text3.a(0.65));
    }

    (panel, hits, frames)
}

/// Step preview wheel scroll cleanly by one row per wheel notch so visible cards align with live DWM frames.
pub fn scroll_step(m: &mut Model, delta: f32, n: usize, w: f32, h: f32, s: f32) {
    let gr = preview_grid(n, w, h, s);
    if gr.max_scroll <= 0.5 {
        m.prev_scroll = 0.0;
        return;
    }
    let dir = if delta < 0.0 { 1.0 } else { -1.0 };
    let cur_row = (m.prev_scroll / gr.row_step).round();
    let max_row = gr.total_rows.saturating_sub(gr.vis_rows) as f32;
    let next_row = (cur_row + dir).clamp(0.0, max_row);
    m.prev_scroll = (next_row * gr.row_step).clamp(0.0, gr.max_scroll);
}

/// Context menu rows for a single window preview card (uses kernel-only state queries; never blocks on hung windows).
pub fn thumb_menu(hwnd: isize) -> Vec<(String, u32, MenuAct)> {
    let h = HWND(hwnd as *mut _);
    let (iconic, zoomed, on_top) = unsafe {
        if hwnd != 0 && IsWindow(Some(h)).as_bool() {
            (
                IsIconic(h).as_bool(),
                IsZoomed(h).as_bool(),
                (GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0,
            )
        } else {
            (false, false, false)
        }
    };
    let mut v = vec![];
    if iconic || zoomed {
        v.push(("Restore".into(), 0xE923, MenuAct::WinRestore));
    }
    if !iconic {
        v.push(("Minimize".into(), 0xE921, MenuAct::WinMin));
    }
    if !zoomed {
        v.push(("Maximize".into(), 0xE922, MenuAct::WinMax));
    }
    v.push(("Keep on top".into(), 0xE81E, MenuAct::WinOnTop(on_top)));
    v.push((String::new(), 0, MenuAct::Sep));
    v.push(("Close".into(), g::CLOSE, MenuAct::WinClose));
    v
}

/// Run a preview-card context menu action using strictly non-blocking Win32 APIs.
pub fn exec_thumb_act(hwnd: isize, act: MenuAct) {
    if hwnd == 0 {
        return;
    }
    let h = HWND(hwnd as *mut _);
    unsafe {
        if !IsWindow(Some(h)).as_bool() {
            return;
        }
        let hung = IsHungAppWindow(h).as_bool();
        match act {
            MenuAct::WinRestore => {
                let _ = ShowWindowAsync(h, SW_RESTORE);
                if !hung {
                    SwitchToThisWindow(h, true);
                }
            }
            MenuAct::WinMin => {
                let _ = ShowWindowAsync(h, SW_MINIMIZE);
            }
            MenuAct::WinMax => {
                let _ = ShowWindowAsync(h, SW_MAXIMIZE);
                if !hung {
                    SwitchToThisWindow(h, true);
                }
            }
            MenuAct::WinOnTop(on) => {
                let _ = SetWindowPos(h, Some(if on { HWND_NOTOPMOST } else { HWND_TOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
            MenuAct::WinClose => {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_or_fewer_use_single_row_standard_cards() {
        for n in 1..=4 {
            let g = preview_grid(n, 1920.0, 1080.0, 1.0);
            assert_eq!(g.cols, n);
            assert_eq!(g.total_rows, 1);
            assert_eq!(g.vis_rows, 1);
            assert_eq!(g.card_w, THUMB_W);
            assert_eq!(g.card_h, THUMB_H);
            assert_eq!(g.max_scroll, 0.0);
        }
    }

    #[test]
    fn more_than_four_uses_smaller_cards_multiple_rows_and_scroll() {
        let g8 = preview_grid(8, 1920.0, 1080.0, 1.0);
        assert!(g8.card_w < THUMB_W, "cards shrink when >4 windows");
        assert!(g8.total_rows >= 2);
        assert!(g8.panel_w <= 1920.0);

        let g60 = preview_grid(60, 1920.0, 1080.0, 1.0);
        assert!(g60.cols >= 4 && g60.cols <= 6);
        assert!(g60.total_rows >= 10);
        assert!(g60.vis_rows <= 3);
        assert!(g60.max_scroll > 0.0);
        assert!(g60.panel_w <= 1920.0 && g60.panel_h <= 1080.0 * 0.65);

        // Scrolling reaches the last window row
        let mut m = Model::new(Config::default());
        for _ in 0..20 {
            scroll_step(&mut m, -120.0, 60, 1920.0, 1080.0, 1.0);
        }
        assert!((m.prev_scroll - g60.max_scroll).abs() < 0.5);
        for _ in 0..20 {
            scroll_step(&mut m, 120.0, 60, 1920.0, 1080.0, 1.0);
        }
        assert_eq!(m.prev_scroll, 0.0);
    }

    #[test]
    fn thumb_menu_has_standard_window_actions() {
        let rows = thumb_menu(0);
        assert!(rows.iter().any(|(_, _, a)| *a == MenuAct::WinMin));
        assert!(rows.iter().any(|(_, _, a)| *a == MenuAct::WinMax));
        assert!(rows.iter().any(|(_, _, a)| matches!(a, MenuAct::WinOnTop(_))));
        assert!(rows.iter().any(|(_, _, a)| *a == MenuAct::WinClose));
    }
}
