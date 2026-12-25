//! System tray UI helpers: overflow popup drawing, >6 pinned icons + drag reordering, and floating overflow tooltips.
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

/// Active drag state for reordering a pinned tray icon (on the bar or inside the overflow pin-mode grid).
#[derive(Clone, Debug)]
pub struct TrayDrag {
    pub bar: usize,
    pub key: String,
    pub start: (f32, f32),
    pub moved: bool,
    pub off: bool,
    pub in_popup: bool,
}

/// Toggle `key` in `pins`, allowing up to `MAX_TRAY_PINS` pinned icons. Returns true if the list changed.
pub fn toggle_tray_pin(pins: &mut Vec<String>, key: &str) -> bool {
    if let Some(pos) = pins.iter().position(|k| k == key) {
        pins.remove(pos);
        true
    } else if pins.len() < MAX_TRAY_PINS {
        pins.push(key.to_string());
        true
    } else {
        false
    }
}

/// Move `dragged_key` to the slot currently occupied by `target_key` in `pins`. Returns true if order changed.
pub fn reorder_tray_pin(pins: &mut Vec<String>, dragged_key: &str, target_key: &str) -> bool {
    if dragged_key == target_key {
        return false;
    }
    let (Some(from), Some(to)) = (pins.iter().position(|k| k == dragged_key), pins.iter().position(|k| k == target_key)) else {
        return false;
    };
    if from == to {
        return false;
    }
    let item = pins.remove(from);
    pins.insert(to, item);
    true
}

/// Draw the tray overflow popup. Supports >6 pinned icons, pin-mode ordering, and crisp pixel-aligned icons.
pub fn draw_tray(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, anchor: R, s: f32) -> (R, Vec<(R, Hit)>, Vec<R>) {
    let tray = m.tray.clone();
    let pinned_keys = m.cfg.tray_pins.clone();
    let shown: Vec<usize> = if m.tray_pin_mode {
        // Show pinned icons first in their pinned order (so dragging reorders them visually), then unpinned icons.
        let mut out = Vec::with_capacity(tray.len());
        for k in &pinned_keys {
            if let Some(i) = tray.iter().position(|ic| !ic.hidden && ic.stable_key() == *k) {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        }
        for i in 0..tray.len() {
            if !out.contains(&i) {
                out.push(i);
            }
        }
        out
    } else {
        let hidden_only: Vec<usize> = (0..tray.len()).filter(|i| !pinned_keys.contains(&tray[*i].stable_key())).collect();
        if hidden_only.is_empty() { (0..tray.len()).collect() } else { hidden_only }
    };
    let n = shown.len().max(1);
    let cols = n.min(6).max(if tray.is_empty() { 1 } else { 3 });
    let rows = n.div_ceil(6);
    let cell = (34.0 * s).round();
    let pad = (6.0 * s).round();
    let foot_h = if tray.is_empty() { 0.0 } else { (28.0 * s).round() };
    let (pw, ph) = ((cols as f32 * cell + pad * 2.0).max(if tray.is_empty() { 120.0 * s } else { 114.0 * s }), rows as f32 * cell + pad * 2.0 + foot_h);
    let (sw, sh) = (if m.scr_w > 0.0 { m.scr_w } else { 1e5 }, if m.scr_h > 0.0 { m.scr_h } else { 1e5 });
    let (px, py) = pop_place(anchor, pw, ph, sw, sh, 10.0 * s, m.pop_edge, false, s);
    let (px, py) = crate::ui::to_wall(px, py, pw, ph, m.pop_isl, sw, sh, m.pop_edge, s);
    let panel = R::new(px, py, pw, ph).snap();
    float_glass(cv, t, panel, 14.0 * s, s, None, m.cfg.blur);
    let mut hits = vec![];
    if tray.is_empty() {
        cv.text("No hidden icons", panel.inset(pad, 0.0), 11.5 * s, 500, Align::Center, t.text2);
        return (panel, hits, vec![]);
    }
    let isz = (16.0 * s).round();
    for (slot, &i) in shown.iter().enumerate() {
        let ic = &tray[i];
        let r = R::new(panel.x + pad + (slot % 6) as f32 * cell, panel.y + pad + (slot / 6) as f32 * cell, cell, cell);
        let hit = Hit::Dock(i);
        let hk = m.fx.get(&format!("tray:{i}"), if m.hover == Some(hit) { 1.0 } else { 0.0 }, 0.12);
        let pk = m.fx.get(&format!("trayp:{i}"), if m.pressed == Some(hit) { 1.0 } else { 0.0 }, 0.08);
        let is_pinned = pinned_keys.contains(&ic.stable_key());
        if m.tray_pin_mode && is_pinned {
            cv.fill_round(r.inset(2.0 * s, 2.0 * s), 8.0 * s, t.accent_soft.a(0.7));
            cv.stroke_round(r.inset(2.0 * s, 2.0 * s), 8.0 * s, t.accent.a(0.8), 1.0);
        } else if hk > 0.001 {
            cv.fill_round(r.inset(2.0 * s, 2.0 * s), 8.0 * s, t.hover.a(t.hover.3 * hk));
        }
        draw_tray_icon_bitmap(cv, m, icons, ic, r, isz, pk);
        hits.push((r, hit));
    }
    let fy = panel.b() - foot_h;
    cv.line(panel.x + pad, fy, panel.r() - pad, fy, t.line, 1.0);
    let br = R::new(panel.x + pad, fy + 3.0 * s, panel.w - 2.0 * pad, foot_h - 6.0 * s).snap();
    if m.hover == Some(Hit::TrayPinToggle) || m.tray_pin_mode {
        cv.fill_round(br, 6.0 * s, if m.tray_pin_mode { t.accent_soft } else { t.hover });
    }
    let label = if m.tray_pin_mode { "Done" } else { "Pin to bar" };
    cv.text(label, br, 11.0 * s, 500, Align::Center, if m.tray_pin_mode { t.accent } else { t.text2 });
    hits.push((br, Hit::TrayPinToggle));
    (panel, hits, vec![])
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
    fn tray_pins_allow_more_than_six_and_reorder() {
        let mut pins = vec![];
        for i in 0..10 {
            assert!(toggle_tray_pin(&mut pins, &format!("exe:app{i}.exe:1")));
        }
        assert_eq!(pins.len(), 10);
        // Reorder forward and backward
        assert!(reorder_tray_pin(&mut pins, "exe:app8.exe:1", "exe:app1.exe:1"));
        assert_eq!(pins[1], "exe:app8.exe:1");
        assert!(reorder_tray_pin(&mut pins, "exe:app0.exe:1", "exe:app9.exe:1"));
        assert_eq!(pins[9], "exe:app0.exe:1");
        // No-op on same or unknown key
        assert!(!reorder_tray_pin(&mut pins, "exe:app0.exe:1", "exe:app0.exe:1"));
        assert!(!reorder_tray_pin(&mut pins, "missing", "exe:app1.exe:1"));
        // Toggle off removes
        assert!(toggle_tray_pin(&mut pins, "exe:app8.exe:1"));
        assert_eq!(pins.len(), 9);
    }
}
