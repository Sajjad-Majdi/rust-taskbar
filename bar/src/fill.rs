//! The strip under the islands while a maximized app keeps it free ("Reserve space"). The app itself never goes
//! under the islands: it ends above the strip. The strip shows the app going on, blurred (Sajjad 2026-12-01: «باید
//! تصویر پایین اپ maximize شده باشه که از پایین به پایین ادامه پیدا کرده و بلور شده ... حس کنی ادامه همون اپه»,
//! never one flat colour): the app's lowest rows, as high as the strip, are read small from the screen, mirrored
//! down across the strip's top edge (so the picture goes on without a seam), blurred heavily (nothing in it can be
//! read) and drawn a little darker toward the screen's edge. A plain GDI window under the islands, click-through,
//! painted again only when the app's lowest rows changed.
use std::collections::HashMap;
use std::sync::Mutex;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

pub const FILL_CLASS: &str = "RustTaskbarFill";
/// the app's rows are read this many times smaller (the blur hides it; the work stays tiny)
pub const SHRINK: i32 = 6;
/// blur reach in small pixels (three box passes each way): about 40 px across and 26 px up and down on the screen
const BLUR_X: i32 = 6;
const BLUR_Y: i32 = 4;
/// how much darker the strip is at the screen's edge than at its top
const DEEPEN: f32 = 0.20;
const T_FADE: usize = 1;

/// The app's lowest rows, read small: `w` x `h` colours (RGB), the top row first.
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 3]>,
}

impl Band {
    /// Nearly the same picture (a blinking caret, a clock's digit): not worth a repaint.
    pub fn close_to(&self, o: &Band) -> bool {
        self.w == o.w && self.h == o.h && self.px.iter().zip(&o.px).all(|(a, b)| a.iter().zip(b).all(|(x, y)| (*x as i32 - *y as i32).abs() <= 3))
    }
}

struct Strip {
    band: Band,
    /// the picture drawn (BGRX, top row first) and its size
    pic: Vec<u8>,
    size: (i32, i32),
    /// 0..255 while it fades in
    alpha: u8,
}

static STRIPS: Mutex<Option<HashMap<isize, Strip>>> = Mutex::new(None);

/// One box blur pass along x or y (ends held).
fn box_pass(src: &[[f32; 3]], w: usize, h: usize, r: i32, along_x: bool) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; src.len()];
    let k = (2 * r + 1) as f32;
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut acc = [0.0f32; 3];
            for d in -r..=r {
                let (sx, sy) = if along_x { ((x + d).clamp(0, w as i32 - 1), y) } else { (x, (y + d).clamp(0, h as i32 - 1)) };
                let p = src[sy as usize * w + sx as usize];
                acc[0] += p[0];
                acc[1] += p[1];
                acc[2] += p[2];
            }
            out[y as usize * w + x as usize] = [acc[0] / k, acc[1] / k, acc[2] / k];
        }
    }
    out
}

/// The strip's picture in small pixels: the band and, below it, the band mirrored (its last row first), blurred
/// together, so the blur at the strip's top edge mixes the app's real rows with their own mirror image: the picture
/// goes on without a seam. Returns the lower half (the strip): `band.w` x `band.h`.
pub fn soft(band: &Band) -> Vec<[f32; 3]> {
    let (w, h) = (band.w, band.h);
    if w == 0 || h == 0 {
        return vec![];
    }
    let mut v: Vec<[f32; 3]> = Vec::with_capacity(w * h * 2);
    for y in 0..2 * h {
        let sy = if y < h { y } else { 2 * h - 1 - y };
        v.extend(band.px[sy * w..(sy + 1) * w].iter().map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]));
    }
    for _ in 0..3 {
        v = box_pass(&v, w, 2 * h, BLUR_X, true);
        v = box_pass(&v, w, 2 * h, BLUR_Y, false);
    }
    v.split_off(w * h)
}

/// The strip's picture at its real size (`out_w` x `out_h`, BGRX, top row first): the soft picture drawn smoothly
/// larger, a little darker toward the screen's edge, with a fine dither (dark gradients show no bands).
pub fn render(band: &Band, out_w: usize, out_h: usize) -> Vec<u8> {
    let mut out = vec![0u8; out_w * out_h * 4];
    let (w, h) = (band.w, band.h);
    if w == 0 || h == 0 || out_w == 0 || out_h == 0 {
        return out;
    }
    let s = soft(band);
    let at = |x: usize, y: usize| s[y.min(h - 1) * w + x.min(w - 1)];
    for oy in 0..out_h {
        let fy = ((oy as f32 + 0.5) * h as f32 / out_h as f32 - 0.5).clamp(0.0, h as f32 - 1.0);
        let (y0, ty) = (fy.floor() as usize, fy - fy.floor());
        let dark = 1.0 - DEEPEN * ((oy as f32 + 0.5) / out_h as f32).powf(1.3);
        for ox in 0..out_w {
            let fx = ((ox as f32 + 0.5) * w as f32 / out_w as f32 - 0.5).clamp(0.0, w as f32 - 1.0);
            let (x0, tx) = (fx.floor() as usize, fx - fx.floor());
            let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
            // a small steady noise per pixel (a hash of its place), under one level
            let n = ((ox as u32).wrapping_mul(0x9E37_79B1) ^ (oy as u32).wrapping_mul(0x85EB_CA6B)).wrapping_mul(0xC2B2_AE35);
            let dither = ((n >> 24) as f32 / 255.0) - 0.5;
            let o = (oy * out_w + ox) * 4;
            for q in 0..3 {
                let top = a[q] + (b[q] - a[q]) * tx;
                let bot = c[q] + (d[q] - c[q]) * tx;
                let v = (top + (bot - top) * ty) * dark + dither;
                // BGRX
                out[o + 2 - q] = v.round().clamp(0.0, 255.0) as u8;
            }
            out[o + 3] = 255;
        }
    }
    out
}

/// The app's lowest rows right above the strip, as high as the strip, over the monitor's width, read SHRINK times
/// smaller (HALFTONE averages every pixel). None when the screen cannot be read.
pub fn capture(mon: RECT, strip: i32) -> Option<Band> {
    let w = mon.right - mon.left;
    let y = mon.bottom - 2 * strip;
    if w <= 0 || strip <= 0 || y < mon.top {
        return None;
    }
    let (sw, sh) = ((w / SHRINK).max(8), (strip / SHRINK).max(4));
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, sw, sh);
        let old = SelectObject(mem, bmp.into());
        SetStretchBltMode(mem, HALFTONE);
        let _ = SetBrushOrgEx(mem, 0, 0, None);
        let ok = StretchBlt(mem, 0, 0, sw, sh, Some(screen), mon.left, y, w, strip, SRCCOPY).as_bool();
        let _ = SelectObject(mem, old);
        let mut out = None;
        if ok {
            let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: sw, biHeight: -sh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            let mut px = vec![0u8; (sw * sh * 4) as usize];
            if GetDIBits(mem, bmp, 0, sh as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS) == sh {
                // BGRX -> RGB
                out = Some(Band { w: sw as usize, h: sh as usize, px: px.chunks_exact(4).map(|p| [p[2], p[1], p[0]]).collect() });
            }
        }
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

pub fn register_class() {
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let cls = rtbcore::util::wide(FILL_CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(fill_proc), hInstance: inst.into(), lpszClassName: PCWSTR(cls.as_ptr()), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&wc);
    }
}

/// A strip window (hidden, fully see-through until its first picture), click-through: clicks there go on to what
/// is under it.
pub fn create() -> Option<HWND> {
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok()?;
        let cls = rtbcore::util::wide(FILL_CLASS);
        let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED, PCWSTR(cls.as_ptr()), PCWSTR(cls.as_ptr()), WS_POPUP, 0, 0, 1, 1, None, None, Some(inst.into()), None).ok()?;
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
        Some(h)
    }
}

/// Has this strip window a picture yet?
pub fn has_picture(h: HWND) -> bool {
    STRIPS.lock().ok().is_some_and(|g| g.as_ref().is_some_and(|m| m.contains_key(&(h.0 as isize))))
}

/// True when `h` already holds a rendered strip of `size` whose captured band matches `band`.
pub fn unchanged(h: HWND, band: &Band, size: (i32, i32)) -> bool {
    STRIPS.lock().ok().is_some_and(|g| g.as_ref().and_then(|m| m.get(&(h.0 as isize))).is_some_and(|s| s.size == size && s.band.close_to(band)))
}

/// Apply an already-rendered picture (produced off the UI thread) to strip window `h`.
pub fn set_rendered(h: HWND, band: Band, pic: Vec<u8>, size: (i32, i32)) -> bool {
    if size.0 <= 0 || size.1 <= 0 || pic.len() != size.0 as usize * size.1 as usize * 4 {
        return false;
    }
    let first;
    {
        let Ok(mut g) = STRIPS.lock() else { return false };
        let map = g.get_or_insert_with(HashMap::new);
        let k = h.0 as isize;
        first = !map.contains_key(&k);
        let alpha = map.get(&k).map(|s| s.alpha).unwrap_or(0);
        map.insert(k, Strip { band, pic, size, alpha });
    }
    unsafe {
        if IsWindow(Some(h)).as_bool() {
            let _ = InvalidateRect(Some(h), None, false);
            if first {
                SetTimer(Some(h), T_FADE, 16, None);
            }
        }
    }
    true
}

/// The app's rows as read now, for a strip window of `size`: drawn again only when they changed (or the size did).
/// The first picture fades in (160 ms). True when the strip was drawn again.
#[allow(dead_code)]
pub fn set_band(h: HWND, band: Band, size: (i32, i32)) -> bool {
    if size.0 <= 0 || size.1 <= 0 || unchanged(h, &band, size) {
        return false;
    }
    let pic = render(&band, size.0 as usize, size.1 as usize);
    set_rendered(h, band, pic, size)
}

pub fn forget(h: HWND) {
    if let Ok(mut g) = STRIPS.lock() {
        if let Some(m) = g.as_mut() {
            m.remove(&(h.0 as isize));
        }
    }
}

unsafe extern "system" fn fill_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_TIMER if wp.0 == T_FADE => {
                // the strip comes in softly: ten steps to full
                let a = STRIPS.lock().ok().and_then(|mut g| {
                    g.as_mut().and_then(|m| m.get_mut(&(h.0 as isize))).map(|s| {
                        s.alpha = s.alpha.saturating_add(26);
                        s.alpha
                    })
                });
                let a = a.unwrap_or(255);
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), a, LWA_ALPHA);
                if a == 255 {
                    let _ = KillTimer(Some(h), T_FADE);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(h, &mut rc);
                if let Ok(g) = STRIPS.lock() {
                    if let Some(s) = g.as_ref().and_then(|m| m.get(&(h.0 as isize))) {
                        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: s.size.0, biHeight: -s.size.1, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
                        SetStretchBltMode(dc, COLORONCOLOR);
                        StretchDIBits(dc, 0, 0, rc.right - rc.left, rc.bottom - rc.top, 0, 0, s.size.0, s.size.1, Some(s.pic.as_ptr() as *const _), &bi, DIB_RGB_COLORS, SRCCOPY);
                    }
                }
                let _ = EndPaint(h, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Band {
        Band { w, h, px: (0..w * h).map(|i| f(i % w, i / w)).collect() }
    }

    #[test]
    fn the_strip_goes_on_from_the_apps_last_rows() {
        // a flat app stays flat; the strip only gets a little darker toward the screen's edge
        let flat = band(40, 10, |_, _| [100, 150, 200]);
        let p = render(&flat, 240, 60);
        let px = |x: usize, y: usize| [p[(y * 240 + x) * 4 + 2] as i32, p[(y * 240 + x) * 4 + 1] as i32, p[(y * 240 + x) * 4] as i32];
        assert!((px(120, 0)[0] - 100).abs() <= 2 && (px(120, 0)[2] - 200).abs() <= 2, "the top is the app's colour: {:?}", px(120, 0));
        assert!(px(120, 59)[2] < px(120, 0)[2] - 20 && px(120, 59)[2] > 140, "darker at the edge, not black: {:?}", px(120, 59));
        // an app with a dark left and a light right keeps its sides (it is the app going on, not one colour) ...
        let two = band(40, 10, |x, _| if x < 20 { [20, 30, 40] } else { [230, 230, 230] });
        let p = render(&two, 240, 60);
        let r = |x: usize, y: usize| p[(y * 240 + x) * 4 + 2] as i32;
        assert!(r(10, 5) < 60 && r(230, 5) > 180, "sides kept: {} {}", r(10, 5), r(230, 5));
        // ... with no sharp edge between them: no step of one pixel is more than a few levels
        let steps: Vec<i32> = (1..240).map(|x| (r(x, 5) - r(x - 1, 5)).abs()).collect();
        assert!(steps.iter().all(|d| *d <= 6), "soft: {:?}", steps.iter().max());
        // thin lines (text) leave nothing readable: a row of one-pixel stripes turns into an even tone
        let lines = band(120, 10, |x, _| if x % 2 == 0 { [0, 0, 0] } else { [255, 255, 255] });
        let s = soft(&lines);
        assert!(s.iter().skip(40).take(40).all(|c| (c[0] - 127.5).abs() < 3.0), "no stripes left");
    }

    #[test]
    fn the_picture_is_mirrored_across_the_strips_top() {
        // the app's very last rows are light, the rows above them dark: the strip is lightest at its top edge
        let b = band(20, 12, |_, y| if y >= 9 { [240, 240, 240] } else { [10, 10, 10] });
        let s = soft(&b);
        let row = |y: usize| s[y * 20 + 10][0];
        assert!(row(0) > row(6) && row(6) > row(11), "{} {} {}", row(0), row(6), row(11));
        assert!(soft(&Band { w: 0, h: 0, px: vec![] }).is_empty());
    }

    #[test]
    fn small_changes_do_not_repaint() {
        let a = band(8, 4, |_, _| [100, 100, 100]);
        let mut b = a.clone();
        b.px[3] = [102, 99, 101];
        assert!(a.close_to(&b));
        b.px[3] = [140, 100, 100];
        assert!(!a.close_to(&b));
        assert!(!a.close_to(&band(8, 5, |_, _| [100, 100, 100])));
    }
}
