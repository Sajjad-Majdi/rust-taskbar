//! Show Desktop strip (G16): thin clickable strip at the end of the bar; first click minimizes
//! all visible windows to reveal the desktop, second click restores them in their prior order.
use crate::gfx::*;
use crate::theme::Theme;
use rtbcore::winlist::WinInfo;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Width (or height when upright) of the thin Show Desktop strip at 100% DPI.
pub const STRIP_W: f32 = 10.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Minimize these windows (front to back) to show the desktop.
    Minimize(Vec<isize>),
    /// Restore these previously minimized windows (back to front, bringing last to foreground).
    Restore(Vec<isize>),
}

/// Pure toggle decision: given the currently saved minimized handles and the current visible
/// non-minimized handles (front-to-back), plus a live-window predicate, decide whether to
/// minimize or restore.
pub fn plan_toggle(saved: &mut Vec<isize>, visible_open: &[isize], is_live: impl Fn(isize) -> bool) -> Action {
    // Drop closed handles from saved list.
    saved.retain(|&h| is_live(h));
    if !visible_open.is_empty() {
        *saved = visible_open.to_vec();
        Action::Minimize(visible_open.to_vec())
    } else if !saved.is_empty() {
        let mut restore = std::mem::take(saved);
        restore.reverse();
        Action::Restore(restore)
    } else {
        Action::Minimize(vec![])
    }
}

#[derive(Default, Debug)]
pub struct ShowDesktop {
    saved: Vec<isize>,
}

impl ShowDesktop {
    /// Toggle between showing the desktop and restoring the windows that were minimized by the
    /// prior click. Uses strictly async Win32 calls so hung windows never block.
    pub fn toggle(&mut self, wins: &[WinInfo]) {
        let mut open = vec![];
        let fg = unsafe { GetForegroundWindow().0 as isize };
        for w in wins {
            let h = HWND(w.hwnd as *mut _);
            unsafe {
                if !IsWindow(Some(h)).as_bool() || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                    continue;
                }
            }
            open.push(w.hwnd);
        }
        // front to back, as they lie now (the bar's own list is in the order they were opened)
        let mut z: std::collections::HashMap<isize, usize> = Default::default();
        unsafe {
            let mut h = GetTopWindow(None).unwrap_or_default();
            while !h.0.is_null() && z.len() < 5000 {
                z.insert(h.0 as isize, z.len());
                h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
            }
        }
        open.sort_by_key(|h| z.get(h).copied().unwrap_or(usize::MAX));
        // Keep previously active window first so restoring in reverse puts it back on top.
        if let Some(pos) = open.iter().position(|&h| h == fg) {
            let front = open.remove(pos);
            open.insert(0, front);
        }
        match plan_toggle(&mut self.saved, &open, |hw| unsafe { IsWindow(Some(HWND(hw as *mut _))).as_bool() }) {
            Action::Minimize(list) => {
                for hw in list {
                    unsafe {
                        let _ = ShowWindowAsync(HWND(hw as *mut _), SW_MINIMIZE);
                    }
                }
            }
            Action::Restore(list) => {
                for &hw in &list {
                    unsafe {
                        let _ = ShowWindowAsync(HWND(hw as *mut _), SW_RESTORE);
                    }
                }
                if let Some(&top) = list.last() {
                    let h = HWND(top as *mut _);
                    unsafe {
                        if !IsHungAppWindow(h).as_bool() {
                            SwitchToThisWindow(h, true);
                        }
                    }
                }
            }
        }
    }
}

/// Draw the thin Show Desktop strip at the end of the status island (horizontal or upright).
pub fn draw_strip(cv: &Canvas, t: &Theme, r: R, vertical: bool, hover: bool, flat: bool, s: f32) {
    let rad = if flat { 4.0 * s } else { 8.0 * s };
    if hover {
        cv.fill_round(r, rad, t.hover);
    }
    // Subtle hairline at the inner edge + gentle accent bar on hover
    let line_c = if hover { t.accent.a(0.85) } else { t.line };
    if vertical {
        let len = (r.w * 0.48).max(12.0 * s);
        let th = (2.0 * s).round().max(1.0);
        cv.fill_round(R::new(r.cx() - len / 2.0, r.cy() - th / 2.0, len, th), th / 2.0, line_c);
    } else {
        let len = (r.h * 0.48).max(12.0 * s);
        let th = (2.0 * s).round().max(1.0);
        cv.fill_round(R::new(r.cx() - th / 2.0, r.cy() - len / 2.0, th, len), th / 2.0, line_c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_click_minimizes_second_restores_in_reverse() {
        let mut saved = vec![];
        // First click: windows 10 (front), 20, 30 are open
        let a1 = plan_toggle(&mut saved, &[10, 20, 30], |_| true);
        assert_eq!(a1, Action::Minimize(vec![10, 20, 30]));
        assert_eq!(saved, vec![10, 20, 30]);

        // Second click: no windows visible -> restores back-to-front so 10 ends up on top
        let a2 = plan_toggle(&mut saved, &[], |_| true);
        assert_eq!(a2, Action::Restore(vec![30, 20, 10]));
        assert!(saved.is_empty());
    }

    #[test]
    fn opening_window_after_show_desktop_minimizes_again() {
        let mut saved = vec![10, 20];
        // User opened window 99 manually while desktop was shown
        let a = plan_toggle(&mut saved, &[99], |_| true);
        assert_eq!(a, Action::Minimize(vec![99]));
        assert_eq!(saved, vec![99]);
    }

    #[test]
    fn closed_windows_are_skipped_on_restore() {
        let mut saved = vec![10, 20, 30];
        let a = plan_toggle(&mut saved, &[], |h| h != 20);
        assert_eq!(a, Action::Restore(vec![30, 10]));
    }
}
