//! System tray UI helpers: the popup behind the arrow, carrying an icon between it and the bar, and its tooltips.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::{Hit, IconCache, draw_tray_icon_bitmap, float_glass, glass, pop_place};
use rtbcore::util::wide;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

/// Maximum pinned tray icons on the bar (lifted from 6 to 24 so daily setups with many tray apps fit freely).
pub const MAX_TRAY_PINS: usize = 24;

/// The popup is this many icons wide at most; more icons make more rows (Sajjad 2026-12-25).
pub const COLS: usize = 3;

/// A tray icon carried by the pointer: along the bar, off the bar into the popup, or out of the popup onto the bar.
#[derive(Clone, Debug)]
pub struct TrayDrag {
    pub bar: usize,
    pub key: String,
    /// where the button went down, in the coordinates of the window it went down in
    pub start: (f32, f32),
    pub moved: bool,
    pub in_popup: bool,
}

/// Put `key` on the bar before the `n`th of the `others` that are seen there (after the last one: at the end), or
/// move it there. Pins of programs that do not run now keep their places. True: something changed.
pub fn place_tray_pin(pins: &mut Vec<String>, key: &str, others: &[String], n: usize) -> bool {
    let had = pins.iter().position(|k| k == key);
    if had.is_none() && pins.len() >= MAX_TRAY_PINS {
        return false;
    }
    let mut v = pins.clone();
    v.retain(|k| k != key);
    let at = |k: Option<&String>| k.and_then(|k| v.iter().position(|x| x == k));
    let i = at(others.get(n)).or_else(|| at(others.last()).map(|i| i + 1)).unwrap_or(v.len());
    v.insert(i, key.to_string());
    let new = v != *pins;
    *pins = v;
    new
}

/// Draw the tray popup: the icons that are not on the bar.
pub fn draw_tray(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, anchor: R, s: f32) -> (R, Vec<(R, Hit)>, Vec<R>) {
    let tray = m.tray.clone();
    let pinned_keys = m.cfg.tray_pins.clone();
    let shown: Vec<usize> = (0..tray.len()).filter(|&i| !tray[i].hidden && !pinned_keys.contains(&tray[i].stable_key())).collect();
    let cols = shown.len().clamp(1, COLS);
    let rows = shown.len().div_ceil(COLS).max(1);
    let cell = (34.0 * s).round();
    let pad = (6.0 * s).round();
    let (pw, ph) = (if shown.is_empty() { 120.0 * s } else { cols as f32 * cell + pad * 2.0 }, rows as f32 * cell + pad * 2.0);
    let (sw, sh) = (if m.scr_w > 0.0 { m.scr_w } else { 1e5 }, if m.scr_h > 0.0 { m.scr_h } else { 1e5 });
    let (px, py) = pop_place(anchor, pw, ph, sw, sh, 10.0 * s, m.pop_edge, false, s);
    let (px, py) = crate::ui::to_wall(px, py, pw, ph, m.pop_isl, sw, sh, m.pop_edge, s);
    let panel = R::new(px, py, pw, ph).snap();
    float_glass(cv, t, panel, 14.0 * s, s, None, m.cfg.blur);
    let mut hits = vec![];
    if shown.is_empty() {
        cv.text("No hidden icons", panel.inset(pad, 0.0), 11.5 * s, 500, Align::Center, t.text2);
        return (panel, hits, vec![]);
    }
    let isz = (16.0 * s).round();
    for (slot, &i) in shown.iter().enumerate() {
        let ic = &tray[i];
        let r = R::new(panel.x + pad + (slot % COLS) as f32 * cell, panel.y + pad + (slot / COLS) as f32 * cell, cell, cell);
        let hit = Hit::Dock(i);
        let hk = m.fx.get(&format!("tray:{i}"), if m.hover == Some(hit) { 1.0 } else { 0.0 }, 0.12);
        let pk = m.fx.get(&format!("trayp:{i}"), if m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.08);
        if hk > 0.001 {
            cv.fill_round(r.inset(2.0 * s, 2.0 * s), 8.0 * s, t.hover.a(t.hover.3 * hk));
        }
        draw_tray_icon_bitmap(cv, m, icons, ic, r, isz, pk);
        hits.push((r, hit));
    }
    (panel, hits, vec![])
}

/// The icon under the pointer while it is carried: a small window that is only a picture.
#[derive(Default)]
pub struct Ghost {
    win: Option<(HWND, Swap, Canvas<'static>)>,
    key: String,
}

impl Ghost {
    pub fn hide(&mut self) {
        self.key.clear();
        if let Some((h, sw, cv)) = self.win.take() {
            drop((sw, cv));
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }

    /// Show icon `ic` in the middle of `at` (on the screen); `s`: the monitor's scale.
    pub fn show(&mut self, dev: &'static Dev, t: &Theme, m: &Model, ic: &rtbcore::tray::TrayIcon, at: POINT, s: f32) {
        let isz = (20.0 * s).round();
        let side = (isz + 20.0 * s).ceil();
        let (x, y) = (at.x - (side / 2.0) as i32, at.y - (side / 2.0) as i32);
        let key = ic.stable_key();
        if self.win.is_none() || self.key != key {
            self.hide();
            unsafe {
                let Ok(inst) = GetModuleHandleW(None) else { return };
                let cls = wide(TIP_CLASS);
                let wc = WNDCLASSW { lpfnWndProc: Some(tip_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), ..Default::default() };
                RegisterClassW(&wc);
                let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
                let Ok(h) = CreateWindowExW(ex, PCWSTR(cls.as_ptr()), PCWSTR::null(), WS_POPUP, x, y, side as i32, side as i32, None, None, Some(inst.into()), None) else { return };
                let made = Canvas::new(dev).and_then(|cv| Swap::new(dev, &cv, h, side as u32, side as u32).map(|sw| (h, sw, cv)));
                let Ok(w) = made else {
                    let _ = DestroyWindow(h);
                    return;
                };
                let mut icons = IconCache(Default::default());
                w.2.dc.BeginDraw();
                w.2.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                let r = R::new(0.0, 0.0, side, side);
                draw_tray_icon_bitmap(&w.2, m, &mut icons, ic, r, isz, 0.0);
                if let Some(b) = icons.0.values().flatten().next() {
                    w.2.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                    crate::ui::icon_on_glass(&w.2, t, b, R::new((r.cx() - isz / 2.0).round(), (r.cy() - isz / 2.0).round(), isz, isz), s, 1.4);
                }
                let _ = w.2.dc.EndDraw(None, None);
                let _ = w.1.present();
                self.win = Some(w);
            }
            self.key = key;
        }
        if let Some((h, ..)) = &self.win {
            unsafe {
                let _ = SetWindowPos(*h, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }
}

impl Drop for Ghost {
    fn drop(&mut self) {
        self.hide();
    }
}

const TIP_CLASS: &str = "RtbTrayOverflowTip";

unsafe extern "system" fn tip_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

/// Non-activating glass tooltip window used for hovering icons inside the tray overflow popup.
/// Zero idle cost: created lazily on hover and destroyed immediately on hide/close.
pub struct OverflowTip {
    hwnd: Option<HWND>,
    swap: Option<Swap>,
    cv: Option<Canvas<'static>>,
    shown_key: Option<(usize, String)>,
}

impl Default for OverflowTip {
    fn default() -> Self {
        Self { hwnd: None, swap: None, cv: None, shown_key: None }
    }
}

impl OverflowTip {
    pub fn hide(&mut self) {
        self.shown_key = None;
        self.swap = None;
        self.cv = None;
        if let Some(h) = self.hwnd.take() {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }

    /// Show or update the tooltip above `anchor` (in monitor-local coordinates) on `mon_rect`.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, dev: &'static Dev, t: &Theme, m: &Model, idx: usize, text: &str, anchor: R, mon_rect: RECT, s: f32) {
        let text = text.trim();
        if text.is_empty() {
            self.hide();
            return;
        }
        let key = (idx, text.to_string());
        if self.shown_key.as_ref() == Some(&key) && self.hwnd.is_some() {
            return;
        }
        let mon_w = (mon_rect.right - mon_rect.left) as f32;
        // Ensure window + surface exist
        if self.hwnd.is_none() {
            unsafe {
                let Ok(inst) = GetModuleHandleW(None) else { return };
                let cls = wide(TIP_CLASS);
                let wc = WNDCLASSW { lpfnWndProc: Some(tip_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), ..Default::default() };
                RegisterClassW(&wc);
                let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
                let Ok(h) = CreateWindowExW(ex, PCWSTR(cls.as_ptr()), PCWSTR::null(), WS_POPUP, mon_rect.left, mon_rect.top, 1, 1, None, None, Some(inst.into()), None) else {
                    return;
                };
                let Ok(cv) = Canvas::new(dev) else {
                    let _ = DestroyWindow(h);
                    return;
                };
                let Ok(sw) = Swap::new(dev, &cv, h, 1, 1) else {
                    let _ = DestroyWindow(h);
                    return;
                };
                self.hwnd = Some(h);
                self.cv = Some(cv);
                self.swap = Some(sw);
            }
        }
        let (Some(h), Some(cv), Some(sw)) = (self.hwnd, self.cv.as_ref(), self.swap.as_mut()) else {
            return;
        };
        // Measure via a dry draw_tip layout calculation matching ui::draw_tip
        let lines: Vec<&str> = text.lines().collect();
        let tw = lines.iter().map(|l| cv.measure(l, 12.0 * s, 400)).fold(0.0f32, f32::max);
        let (pw, ph) = ((tw + 24.0 * s).round().max(32.0), (lines.len() as f32 * 18.0 * s + 14.0 * s).round().max(24.0));
        let (px, py) = pop_place(anchor, pw, ph, mon_w, (mon_rect.bottom - mon_rect.top) as f32, 8.0 * s, m.pop_edge, false, s);
        let (wx, wy, ww, wh) = (mon_rect.left + px.floor() as i32, mon_rect.top + py.floor() as i32, pw.ceil() as i32, ph.ceil() as i32);
        unsafe {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), wx, wy, ww, wh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        if sw.resize(cv, ww.max(1) as u32, wh.max(1) as u32).is_err() {
            self.hide();
            return;
        }
        unsafe {
            cv.dc.BeginDraw();
            cv.dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        }
        cv.offset(-px.floor(), -py.floor());
        let tip_r = R::new(px, py, pw, ph);
        glass(cv, t, tip_r, 8.0 * s, s, None, true, false);
        for (li, l) in lines.iter().enumerate() {
            cv.text_mixed(l, R::new(px + 12.0 * s, py + 7.0 * s + li as f32 * 18.0 * s, pw - 20.0 * s, 18.0 * s), 12.0 * s, if li == 0 { 500 } else { 400 }, Align::Left, if li == 0 { t.text } else { t.text2 });
        }
        cv.offset(0.0, 0.0);
        let _ = unsafe { cv.dc.EndDraw(None, None) };
        let _ = sw.present();
        self.shown_key = Some(key);
    }
}

impl Drop for OverflowTip {
    fn drop(&mut self) {
        self.hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_carried_icon_takes_its_place_on_the_bar() {
        let v = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        // x: pinned, its program does not run now
        let mut p = v("a x b c");
        assert!(place_tray_pin(&mut p, "n", &v("a b c"), 1));
        assert_eq!(p, v("a x n b c"));
        assert!(!place_tray_pin(&mut p, "n", &v("a b c"), 1));
        assert!(place_tray_pin(&mut p, "n", &v("a b c"), 0) && p == v("n a x b c"));
        assert!(place_tray_pin(&mut p, "n", &v("a b c"), 3) && p == v("a x b c n"));
        // the first one; and never more than fit
        let mut p = vec![];
        assert!(place_tray_pin(&mut p, "n", &[], 0) && p == v("n"));
        let mut p: Vec<String> = (0..MAX_TRAY_PINS).map(|i| i.to_string()).collect();
        assert!(!place_tray_pin(&mut p, "n", &[], 0) && p.len() == MAX_TRAY_PINS);
        assert!(place_tray_pin(&mut p, "3", &v("0 1"), 0) && p[0] == "3");
    }
}
