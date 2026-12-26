//! Liquid Glass takes after what lies behind it (Sajjad 2026-12-26): the screen beside each island is read small, and
//! the bar's words, icons and glass follow it: dark ones on a bright picture, light ones on a dark one, the glass with
//! a little of its colour. Read off the UI thread, about once a second; a new look comes in softly.
use crate::gfx::C;
use crate::theme::{Theme, to_oklch};
use std::time::Instant;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;

/// how long a new look takes to come in
const SOFT: f32 = 0.35;

/// The mean colour of these places of the screen, wide ones counting more. None when the screen cannot be read.
pub fn mean(places: &[RECT]) -> Option<C> {
    const N: i32 = 24;
    const M: i32 = 2;
    let (mut sum, mut all) = ([0.0f64; 3], 0.0f64);
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, N, M);
        SetStretchBltMode(mem, HALFTONE);
        for r in places {
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if w <= 0 || h <= 0 {
                continue;
            }
            let old = SelectObject(mem, bmp.into());
            let ok = StretchBlt(mem, 0, 0, N, M, Some(screen), r.left, r.top, w, h, SRCCOPY).as_bool();
            let _ = SelectObject(mem, old);
            let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: N, biHeight: -M, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            let mut px = [0u8; (N * M * 4) as usize];
            if ok && GetDIBits(mem, bmp, 0, M as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS) == M {
                let k = (w as f64 * h as f64) / (N * M) as f64;
                for p in px.chunks_exact(4) {
                    for (s, v) in sum.iter_mut().zip([p[2], p[1], p[0]]) {
                        *s += v as f64 * k;
                    }
                }
                all += w as f64 * h as f64;
            }
        }
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
    (all > 0.0).then(|| C((sum[0] / all / 255.0) as f32, (sum[1] / all / 255.0) as f32, (sum[2] / all / 255.0) as f32, 1.0))
}

/// Light words (true) or dark ones on this colour? Near the border the present answer stays, so nothing flickers.
pub fn dark_on(back: C, now: Option<bool>) -> bool {
    let l = to_oklch(back).0;
    l < match now {
        Some(true) => 0.70,
        Some(false) => 0.60,
        None => 0.65,
    }
}

/// The look of one bar's glass: what lies behind it, and the look it comes from.
pub struct Tone {
    back: C,
    dark: bool,
    from: Option<(Theme, Instant)>,
}

impl Tone {
    pub fn new(back: C) -> Tone {
        Tone { back, dark: dark_on(back, None), from: None }
    }
    /// The screen was read again. True: another look comes in from now on.
    pub fn follow(&mut self, back: C, accent: u32, soft: bool) -> bool {
        let far = (self.back.0 - back.0).abs().max((self.back.1 - back.1).abs()).max((self.back.2 - back.2).abs());
        if far < 0.05 {
            return false;
        }
        let was = self.theme(accent);
        self.back = back;
        self.dark = dark_on(back, Some(self.dark));
        self.from = soft.then(|| (was, Instant::now()));
        true
    }
    pub fn moving(&self) -> bool {
        self.from.as_ref().is_some_and(|f| f.1.elapsed().as_secs_f32() < SOFT)
    }
    pub fn theme(&self, accent: u32) -> Theme {
        let to = Theme::over(self.dark, accent, self.back);
        match &self.from {
            Some((a, t0)) if t0.elapsed().as_secs_f32() < SOFT => {
                let k = t0.elapsed().as_secs_f32() / SOFT;
                a.mix(&to, k * k * (3.0 - 2.0 * k))
            }
            _ => to,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;

    #[test]
    fn words_read_on_every_background() {
        for back in [0x14C8CDu32, 0xFFFFFF, 0x000000, 0x1E1E1E, 0x808080, 0xF2B84B, 0x2050C0, 0xC04040, 0x3A7CA8, 0x9AA0A6, 0xFFE000, 0x00FF40] {
            let c = C::hex(back);
            for acc in [0x4C8DD6, 0xFFD60A, 0x14C8CD, 0x808080] {
                let t = Tone::new(c).theme(acc);
                let g = c.mix(t.glass.a(1.0), t.glass.3);
                assert!(contrast(t.text, g) >= 4.4, "{back:06X} text {}", contrast(t.text, g));
                assert!(contrast(t.text2, g) >= 3.4, "{back:06X} text2 {}", contrast(t.text2, g));
                assert!(contrast(t.accent, g) >= 2.9, "{back:06X} {acc:06X} accent {}", contrast(t.accent, g));
            }
        }
    }
    #[test]
    fn a_bright_sea_takes_dark_words_and_the_border_does_not_flicker() {
        assert!(!dark_on(C::hex(0x14C8CD), None));
        assert!(dark_on(C::hex(0x1E1E1E), None));
        let mid = crate::theme::oklch(0.65, 0.0, 0.0);
        assert!(dark_on(mid, Some(true)) && !dark_on(mid, Some(false)));
    }
}
