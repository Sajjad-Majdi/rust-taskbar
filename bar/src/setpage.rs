//! The small window that stands there while Rust Taskbar is switched off: one card that switches it on. Everything that
//! can be set is a page of the Start menu (`startmenu::setview`, Sajjad 2026-12-26).
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::{Hit, float_glass, g, switch_fx};
use windows::Win32::Graphics::Direct2D::ID2D1Image;

/// The window at 100 %.
const WIN_W: f32 = 300.0;
const WIN_H: f32 = 88.0;
const PAD: f32 = 12.0;

/// `backdrop`: the screen behind, blurred (screenshots; the live window gets Windows' own blur behind it).
#[allow(clippy::too_many_arguments)]
pub fn draw_settings(cv: &Canvas, t: &Theme, m: &mut Model, w: f32, h: f32, s: f32, hover: Option<Hit>, backdrop: Option<&ID2D1Image>) -> (R, Vec<(R, Hit)>, Vec<R>) {
    let (pw, ph) = ((WIN_W * s).round(), (WIN_H * s).round());
    let panel = R::new(((w - pw) / 2.0).round(), ((h - ph) / 2.0).round(), pw, ph);
    float_glass(cv, t, panel, 24.0 * s, s, backdrop, m.cfg.blur);
    let mut hits = vec![];
    onoff(cv, t, m, panel, s, hover, &mut hits);
    (panel, hits, vec![])
}

/// The on/off card: Rust Taskbar on (it replaces the Windows taskbar and starts with
/// Windows) or off; the whole card takes the click.
fn onoff(cv: &Canvas, t: &Theme, m: &mut Model, panel: R, s: f32, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>) {
    let on = !m.standalone;
    let card = panel.inset(PAD * s, PAD * s);
    let hh = Hit::SetOpt(8, 0);
    let hot = hover == Some(hh);
    let hk = m.fx.get("set:onoffh", if hot { 1.0 } else { 0.0 }, 0.1);
    cv.fill_round(card, 14.0 * s, t.tile);
    if hk > 0.001 {
        cv.fill_round(card, 14.0 * s, t.hover.a(t.hover.3 * hk));
    }
    if m.pressed == Some(hh) {
        cv.fill_round(card, 14.0 * s, t.press);
    }
    cv.stroke_round(card, 14.0 * s, t.tile_border, 1.0);
    let badge = R::new(card.x + 12.0 * s, (card.cy() - 16.0 * s).round(), 32.0 * s, 32.0 * s);
    let bk = m.fx.get("set:onoffb", if on { 1.0 } else { 0.0 }, 0.18);
    cv.fill_round(badge, 10.0 * s, t.track.mix(t.accent, bk));
    cv.glyph(g::POWER, badge, 15.0 * s, t.text2.mix(t.on_accent, bk));
    let sw = R::new(card.r() - 12.0 * s - 40.0 * s, (card.cy() - 11.0 * s).round(), 40.0 * s, 22.0 * s);
    let tx = badge.r() + 10.0 * s;
    let tw = sw.x - 8.0 * s - tx;
    cv.text("Rust Taskbar", R::new(tx, card.y + 10.0 * s, tw, 21.0 * s), 13.5 * s, 600, Align::Left, t.text);
    cv.text(&format!("Version {}", env!("CARGO_PKG_VERSION")), R::new(tx, card.y + 31.0 * s, tw, 18.0 * s), 12.0 * s, 400, Align::Left, t.text2);
    switch_fx(cv, t, m, "set:onoff", sw, on, hot, s);
    hits.push((card, hh));
}
