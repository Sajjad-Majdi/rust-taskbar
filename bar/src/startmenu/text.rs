//! Text as the page sets it: its line heights and base lines, cut with three dots, Persian from right to left inside
//! its own box. A line is painted once as a shape; its colour is the compositor's.
use super::scene::*;
use crate::gfx::{Align, C, Canvas};
use rtbcore::util::wide;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::Vector2;

#[derive(Clone, Copy, PartialEq, Debug, Hash, Eq)]
pub enum Face {
    Text,
    /// large headings
    Display,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sty {
    pub face: Face,
    /// pixels
    pub size: f32,
    pub weight: u32,
    /// line height in pixels
    pub lh: f32,
    pub lines: u32,
    pub align: Align,
    /// digits of one width
    pub tab: bool,
    /// nearer together by so many pixels
    pub near: f32,
}

impl Sty {
    pub fn new(size: f32, weight: u32, lh: f32) -> Sty {
        Sty { face: Face::Text, size, weight, lh, lines: 1, align: Align::Left, tab: false, near: 0.0 }
    }
    pub fn center(mut self) -> Sty {
        self.align = Align::Center;
        self
    }
    pub fn right(mut self) -> Sty {
        self.align = Align::Right;
        self
    }
    pub fn lines(mut self, n: u32) -> Sty {
        self.lines = n;
        self
    }
    pub fn display(mut self) -> Sty {
        self.face = Face::Display;
        self
    }
    fn key(&self) -> (Face, u32, u32) {
        (self.face, self.size.to_bits(), self.weight)
    }
}

/// The page's rule: the first letter decides (digits and signs do not count).
pub fn rtl(s: &str) -> bool {
    s.chars().find(|c| c.is_ascii_alphabetic() || ('\u{590}'..='\u{8ff}').contains(c) || ('\u{fb1d}'..='\u{fefc}').contains(c)).is_some_and(|c| c >= '\u{590}')
}

type Formats = HashMap<(Face, u32, u32), IDWriteTextFormat>;
thread_local! {
    static FORMATS: RefCell<Formats> = RefCell::default();
    static FAMILY: RefCell<[Option<Vec<u16>>; 2]> = const { RefCell::new([None, None]) };
}

fn family(k: &Kit, f: Face) -> Vec<u16> {
    let i = f as usize;
    if let Some(n) = FAMILY.with(|x| x.borrow()[i].clone()) {
        return n;
    }
    let want = wide(["Segoe UI Variable Text", "Segoe UI Variable Display"][i]);
    let has = unsafe {
        let mut c = None;
        let mut at = 0u32;
        let mut yes = windows::core::BOOL(0);
        k.dev.dw.GetSystemFontCollection(&mut c, false).is_ok() && c.is_some_and(|c| c.FindFamilyName(PCWSTR(want.as_ptr()), &mut at, &mut yes).is_ok() && yes.as_bool())
    };
    // (Windows 10 has only the old Segoe UI)
    let name = if has { want } else { wide("Segoe UI") };
    FAMILY.with(|x| x.borrow_mut()[i] = Some(name.clone()));
    name
}

pub fn format(k: &Kit, s: &Sty) -> Option<IDWriteTextFormat> {
    if let Some(f) = FORMATS.with(|x| x.borrow().get(&s.key()).cloned()) {
        return Some(f);
    }
    let fam = family(k, s.face);
    let f = unsafe { k.dev.dw.CreateTextFormat(PCWSTR(fam.as_ptr()), None, DWRITE_FONT_WEIGHT(s.weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, s.size, w!("en-us")) }.ok()?;
    FORMATS.with(|x| {
        let mut x = x.borrow_mut();
        // (scales come and go; a few dozen are in use at one time)
        if x.len() > 200 {
            x.clear();
        }
        x.insert(s.key(), f.clone())
    });
    Some(f)
}

/// The base line below the top of a line `lh` high (the page rounds both parts of the letters' height).
pub fn base(size: f32, lh: f32) -> f32 {
    let (a, d) = ((size * 1.079).round(), (size * 0.251).round());
    ((lh - a - d) / 2.0 + a).round()
}

pub struct Laid {
    pub l: IDWriteTextLayout,
    pub w: f32,
    /// it does not fit and was cut
    pub cut: bool,
}

/// `max`: the width it may take.
pub fn lay(k: &Kit, s: &str, st: &Sty, max: f32) -> Option<Laid> {
    let f = format(k, st)?;
    let u: Vec<u16> = s.encode_utf16().collect();
    let max = max.max(1.0);
    unsafe {
        let l = k.dev.dw.CreateTextLayout(&u, &f, max, st.lh * st.lines as f32 + 0.5).ok()?;
        let r = rtl(s);
        if r {
            let _ = l.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
        }
        let _ = l.SetTextAlignment(match (st.align, r) {
            (Align::Left, false) | (Align::Right, true) => DWRITE_TEXT_ALIGNMENT_LEADING,
            (Align::Center, _) => DWRITE_TEXT_ALIGNMENT_CENTER,
            _ => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        let _ = l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, st.lh, base(st.size, st.lh));
        let _ = l.SetWordWrapping(if st.lines > 1 { DWRITE_WORD_WRAPPING_EMERGENCY_BREAK } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        if st.tab
            && let Ok(t) = k.dev.dw.CreateTypography()
        {
            let _ = t.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 });
            let _ = l.SetTypography(&t, DWRITE_TEXT_RANGE { startPosition: 0, length: u.len() as u32 });
        }
        if st.near != 0.0
            && let Ok(l1) = l.cast::<IDWriteTextLayout1>()
        {
            let _ = l1.SetCharacterSpacing(0.0, -st.near, 0.0, DWRITE_TEXT_RANGE { startPosition: 0, length: u.len() as u32 });
        }
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        let cut = if st.lines > 1 { m.lineCount > st.lines } else { m.widthIncludingTrailingWhitespace > max + 0.5 };
        if cut {
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            if let Ok(dots) = k.dev.dw.CreateEllipsisTrimmingSign(&f) {
                let _ = l.SetTrimming(&trim, &dots);
            }
        }
        Some(Laid { l, w: m.width.min(max), cut })
    }
}

/// How wide a line is.
pub fn width(k: &Kit, s: &str, st: &Sty) -> f32 {
    thread_local! {
        static W: RefCell<HashMap<(String, Face, u32, u32), f32>> = RefCell::default();
    }
    let (a, b, c) = st.key();
    let key = (s.to_string(), a, b, c);
    if let Some(w) = W.with(|x| x.borrow().get(&key).copied()) {
        return w;
    }
    let w = lay(k, s, &Sty { align: Align::Left, lines: 1, ..*st }, 1e5).map(|l| l.w).unwrap_or(0.0);
    W.with(|x| {
        let mut x = x.borrow_mut();
        if x.len() > 3000 {
            x.clear();
        }
        x.insert(key, w)
    });
    w
}

pub fn draw(cv: &Canvas, l: &IDWriteTextLayout, x: f32, y: f32, c: C) {
    unsafe {
        let Ok(b) = cv.dc.CreateSolidColorBrush(&windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { r: c.0, g: c.1, b: c.2, a: c.3 }, None) else { return };
        cv.dc.DrawTextLayout(Vector2 { X: x, Y: y }, l, &b, D2D1_DRAW_TEXT_OPTIONS_NONE);
    }
}

/// A line (or two) of text at a place.
pub struct Label {
    pub pic: Pic,
    pub text: String,
    /// its box, and where the picture lies in it
    pub x: f32,
    pub y: f32,
    dx: f32,
    pub cut: bool,
    /// how wide the words are
    pub w: f32,
}

/// Room above and below a line for what stands out of it (the dots and tails of Persian letters).
const UP: f32 = 4.0;

impl Label {
    pub fn new(k: &Kit, c: C) -> windows::core::Result<Label> {
        Ok(Label { pic: Pic::new(k, Some(c))?, text: String::new(), x: 0.0, y: 0.0, dx: 0.0, cut: false, w: 0.0 })
    }
    /// `max`: its box is so wide. True: it was painted (its content is new).
    pub fn set(&mut self, k: &Kit, s: &str, st: &Sty, max: f32) -> bool {
        self.set_marked(k, s, st, max, &[], None)
    }
    /// Some letters in a colour of their own (`marks`: char indexes); then the picture has colours: (text, marked).
    pub fn set_marked(&mut self, k: &Kit, s: &str, st: &Sty, max: f32, marks: &[usize], two: Option<(C, C)>) -> bool {
        let key = key_of(&(s, st.key(), st.lh.to_bits(), st.lines, st.align as u8, max.to_bits(), marks, two.map(|(a, b)| [a.0, a.1, a.2, b.0, b.1, b.2].map(f32::to_bits))));
        if self.text == s && self.pic.is(key) {
            return false;
        }
        self.text = s.to_string();
        let Some(l) = lay(k, s, st, max) else { return false };
        let mut w = l.w;
        if let Some((_, m)) = two {
            unsafe {
                let u: Vec<(u32, u32)> = s
                    .chars()
                    .scan(0u32, |at, c| {
                        let r = (*at, c.len_utf16() as u32);
                        *at += r.1;
                        Some(r)
                    })
                    .collect();
                if let Ok(b) = k.cv.dc.CreateSolidColorBrush(&windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { r: m.0, g: m.1, b: m.2, a: 1.0 }, None) {
                    for (at, n) in marks.iter().filter_map(|i| u.get(*i)) {
                        let r = DWRITE_TEXT_RANGE { startPosition: *at, length: *n };
                        let _ = l.l.SetDrawingEffect(&b, r);
                        let _ = l.l.SetFontWeight(DWRITE_FONT_WEIGHT(700), r);
                    }
                }
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.l.GetMetrics(&mut m);
                w = m.width.min(max);
            }
        }
        self.cut = l.cut;
        self.w = w;
        let up = (UP * st.size / 13.0).ceil();
        // the picture is only as wide as the words
        let left = match st.align {
            Align::Left => 0.0,
            Align::Center => ((max - w) / 2.0).max(0.0),
            Align::Right => (max - w).max(0.0),
        };
        self.dx = left.floor() - 2.0;
        let pw = (w + 5.0).ceil().min(max.ceil() + 4.0);
        let ph = (st.lh * st.lines as f32).ceil() + 2.0 * up;
        let dx = self.dx;
        let c = two.map(|t| t.0).unwrap_or(C(1.0, 1.0, 1.0, 1.0));
        self.pic.paint(k, pw as i32, ph as i32, key, &|cv| draw(cv, &l.l, -dx, up, c));
        self.pic.up = up;
        true
    }
    pub fn place(&mut self, k: &Kit, x: f32, y: f32, how: How) {
        (self.x, self.y) = (x, y);
        let up = self.pic.up;
        self.pic.n.to_xy(k, x.round() + self.dx, y.round() - up, how);
    }
}

/// `f3` is not everywhere: the text renderer of the menu's canvas.
pub fn sharp(k: &Kit) {
    unsafe {
        if let Ok(f) = k.dev.dw.cast::<IDWriteFactory3>()
            && let Ok(p) = f.CreateCustomRenderingParams(1.8, 0.5, 0.5, 0.0, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC, DWRITE_GRID_FIT_MODE_ENABLED)
        {
            k.cv.dc.SetTextRenderingParams(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_first_letter_gives_the_direction() {
        assert!(super::rtl("جزوه سیستم.pdf"));
        assert!(super::rtl("4 دفترچه"));
        assert!(!super::rtl("main.rs"));
        assert!(!super::rtl("7 more"));
        assert!(!super::rtl("a دفترچه"));
    }
}
