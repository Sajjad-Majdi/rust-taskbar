//! Every small picture of the menu: app icons (a worker loads them at the exact size), the coloured sheets of files, the
//! page's line signs and the letters. Each is painted once for each size it is shown at and shared by all that show it.
use super::scene::*;
use super::signs::{SHEETS, SIGNS};
use super::text::{self, Sty};
use crate::gfx::{C, Canvas, R};
use rtbcore::icons::Image;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::UI::Composition::{CompositionMaskBrush, CompositionStretch, CompositionSurfaceBrush, SpriteVisual};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Line,
    /// a line and filled
    Both,
    /// only filled
    Body,
}

// ---------------------------------------------------------------------------------------------------------------
// line drawings

/// The numbers of an SVG path. The flags of an arc may stand without a space between them.
struct Read<'a> {
    b: &'a [u8],
    i: usize,
}

impl Read<'_> {
    fn gap(&mut self) {
        while self.i < self.b.len() && (self.b[self.i] == b' ' || self.b[self.i] == b',') {
            self.i += 1;
        }
    }
    fn more(&mut self) -> bool {
        self.gap();
        self.i < self.b.len() && (self.b[self.i].is_ascii_digit() || matches!(self.b[self.i], b'-' | b'.' | b'+'))
    }
    fn num(&mut self) -> f32 {
        self.gap();
        let from = self.i;
        let mut dot = false;
        while self.i < self.b.len() {
            match self.b[self.i] {
                b'-' | b'+' if self.i == from => {}
                b'.' if !dot => dot = true,
                c if c.is_ascii_digit() => {}
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.b[from..self.i]).ok().and_then(|s| s.parse().ok()).unwrap_or(0.0)
    }
    fn flag(&mut self) -> bool {
        self.gap();
        let f = self.b.get(self.i) == Some(&b'1');
        self.i += 1;
        f
    }
}

/// An SVG path (M L H V C S A Z, both cases) as a shape of Direct2D.
pub fn path(k: &Kit, d: &str) -> Option<ID2D1PathGeometry1> {
    let p = |x: f32, y: f32| Vector2 { X: x, Y: y };
    unsafe {
        let g = k.dev.d2.CreatePathGeometry().ok()?;
        let sink = g.Open().ok()?;
        let mut r = Read { b: d.as_bytes(), i: 0 };
        let (mut x, mut y, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut cx, mut cy) = (0.0f32, 0.0f32);
        let mut open = false;
        let mut cmd = b'M';
        loop {
            r.gap();
            if r.i >= r.b.len() {
                break;
            }
            let c = r.b[r.i];
            if c.is_ascii_alphabetic() {
                cmd = c;
                r.i += 1;
            }
            let rel = cmd.is_ascii_lowercase();
            let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
            let up = cmd.to_ascii_uppercase();
            if up == b'Z' {
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
                (x, y) = (sx, sy);
                continue;
            }
            if !r.more() {
                break;
            }
            if up == b'M' {
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    open = false;
                }
                (x, y) = (ox + r.num(), oy + r.num());
                (sx, sy) = (x, y);
                // more numbers after a move are lines
                cmd = if rel { b'l' } else { b'L' };
                (cx, cy) = (x, y);
                continue;
            }
            if !open {
                sink.BeginFigure(p(x, y), D2D1_FIGURE_BEGIN_FILLED);
                open = true;
            }
            match up {
                b'L' => {
                    (x, y) = (ox + r.num(), oy + r.num());
                    sink.AddLine(p(x, y));
                }
                b'H' => {
                    x = ox + r.num();
                    sink.AddLine(p(x, y));
                }
                b'V' => {
                    y = oy + r.num();
                    sink.AddLine(p(x, y));
                }
                b'C' | b'S' => {
                    let (x1, y1) = if up == b'C' { (ox + r.num(), oy + r.num()) } else { (2.0 * x - cx, 2.0 * y - cy) };
                    let (x2, y2) = (ox + r.num(), oy + r.num());
                    (x, y) = (ox + r.num(), oy + r.num());
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: p(x1, y1), point2: p(x2, y2), point3: p(x, y) });
                    (cx, cy) = (x2, y2);
                }
                b'A' => {
                    let (rx, ry, turn) = (r.num(), r.num(), r.num());
                    let (large, sweep) = (r.flag(), r.flag());
                    (x, y) = (ox + r.num(), oy + r.num());
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: p(x, y),
                        size: D2D_SIZE_F { width: rx, height: ry },
                        rotationAngle: turn,
                        sweepDirection: if sweep { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    });
                }
                _ => break,
            }
            if !matches!(up, b'C' | b'S') {
                (cx, cy) = (x, y);
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close().ok()?;
        Some(g)
    }
}

fn round_ends(k: &Kit) -> Option<ID2D1StrokeStyle1> {
    let p = D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0, transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL };
    unsafe { k.dev.d2.CreateStrokeStyle(&p, None).ok() }
}

fn with_scale(cv: &Canvas, x: f32, y: f32, s: f32, f: impl FnOnce()) {
    let mut old = Matrix3x2::default();
    unsafe {
        cv.dc.GetTransform(&mut old);
        cv.dc.SetTransform(&(Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: x, M32: y } * old));
        f();
        cv.dc.SetTransform(&old);
    }
}

fn brush(cv: &Canvas, c: C) -> Option<ID2D1SolidColorBrush> {
    unsafe { cv.dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: c.0, g: c.1, b: c.2, a: c.3 }, None).ok() }
}

/// A line sign in a square of `size` at (x, y).
fn sign(k: &Kit, cv: &Canvas, name: &str, x: f32, y: f32, size: f32, c: C, wide: f32) {
    let Some((_, parts)) = SIGNS.iter().find(|s| s.0 == name) else { return };
    let (Some(b), Some(ends)) = (brush(cv, c), round_ends(k)) else { return };
    with_scale(cv, x, y, size / 24.0, || {
        for (d, way) in parts.iter() {
            let Some(g) = path(k, d) else { continue };
            unsafe {
                if *way != Way::Line {
                    cv.dc.FillGeometry(&g, &b, None);
                }
                if *way != Way::Body {
                    cv.dc.DrawGeometry(&g, &b, wide, &ends);
                }
            }
        }
    });
}

/// Which of the page's sheets a file gets.
pub fn sheet_of(name: &str, folder: bool) -> &'static str {
    if folder {
        return "dir";
    }
    let ext = name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" | "epub" | "djvu" => "pdf",
        "docx" | "doc" | "docm" | "rtf" | "odt" | "dotx" => "docx",
        "xlsx" | "xls" | "xlsm" | "csv" | "ods" | "xlsb" => "xlsx",
        "pptx" | "ppt" | "ppsx" | "pptm" | "odp" => "pptx",
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" | "m4v" | "flv" | "mpg" | "mpeg" | "3gp" => "mp4",
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "wma" | "opus" | "mid" => "mp3",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "heic" | "tif" | "tiff" | "avif" | "psd" => "png",
        "rs" | "c" | "h" | "cpp" | "hpp" | "cs" | "py" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "vue" | "java" | "kt" | "go" | "html" | "css" | "json" | "xml" | "toml" | "yaml" | "yml" | "sh" | "ps1" | "bat" | "cmd" | "sql" | "php" | "lua" | "swift" | "ipynb" => "rs",
        "zip" | "rar" | "7z" | "gz" | "tar" | "xz" | "iso" | "cab" => "zip",
        "md" | "markdown" => "md",
        _ => "any",
    }
}
pub fn sheet_color(kind: &str) -> u32 {
    SHEETS.iter().find(|s| s.0 == kind).map(|s| s.1).unwrap_or(0x6B7C93)
}

/// A file's sheet, 28 x 32 units in the middle of a `w` x `h` box.
fn sheet(k: &Kit, cv: &Canvas, kind: &str, x: f32, y: f32, w: f32, h: f32) {
    let s = (w / 28.0).min(h / 32.0);
    let (x, y) = (x + (w - 28.0 * s) / 2.0, y + (h - 32.0 * s) / 2.0);
    let Some((_, col, d)) = SHEETS.iter().find(|s| s.0 == kind) else { return };
    let (Some(b), Some(ends)) = (brush(cv, C::hex(*col)), round_ends(k)) else { return };
    let Some(white) = brush(cv, C(1.0, 1.0, 1.0, 1.0)) else { return };
    with_scale(cv, x, y, s, || unsafe {
        let fill = |d: &str, br: &ID2D1SolidColorBrush| {
            if let Some(g) = path(k, d) {
                cv.dc.FillGeometry(&g, br, None);
            }
        };
        if kind == "dir" {
            fill("M1.5 9a3 3 0 0 1 3-3h6l3 3.5h10a3 3 0 0 1 3 3V24a3 3 0 0 1-3 3h-19a3 3 0 0 1-3-3z", &b);
            white.SetOpacity(0.28);
            fill("M1.5 14h25v10a3 3 0 0 1-3 3h-19a3 3 0 0 1-3-3z", &white);
        } else {
            fill("M5 1h12.5L25 8.5V28a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V3a2 2 0 0 1 2-2z", &b);
            white.SetOpacity(0.45);
            fill("M17.5 1 25 8.5h-5.5a2 2 0 0 1-2-2z", &white);
            white.SetOpacity(1.0);
            if let Some(g) = path(k, d) {
                cv.dc.DrawGeometry(&g, &white, 1.7, &ends);
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------
// the pictures, each made once for a size

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Pict {
    /// the app's id
    App(String),
    /// a file's sheet; the box is `h` = 32/28 .. of the size (rows: 26 x 31)
    Sheet(&'static str),
    /// the sheet in a square box (search results)
    SheetSq(&'static str),
    Sign(&'static str),
    /// a thinner line (stars 1.5, keys 1.7): the width in tenths
    SignW(&'static str, u8),
    /// a letter of the bottom row: the text, the weight; the size is that of its box, twice the type's
    Letter(String),
}

impl Pict {
    /// Only its shape counts, the colour comes from an ink.
    fn thin(&self) -> bool {
        matches!(self, Pict::Sign(_) | Pict::SignW(..) | Pict::Letter(_))
    }
}

struct Entry {
    brush: CompositionSurfaceBrush,
    got: Cell<bool>,
}

/// How an app's icon is read: (id, pixels). The real one asks Windows' shell; a test reads its own pictures.
pub type Load = std::sync::Arc<dyn Fn(&str, u32) -> Option<Image> + Send + Sync>;

pub struct Icons {
    k: Rc<Kit>,
    map: RefCell<HashMap<(Pict, u32, bool), Rc<Entry>>>,
    ask: Sender<(String, u32)>,
    got: Receiver<(String, u32, Option<Image>)>,
    /// each app's main colour (None: a grey icon, it takes the accent)
    colors: RefCell<HashMap<String, Option<u32>>>,
    /// how strong and how far down an icon's shadow is, at 100 %
    pub scale: Cell<f32>,
    pub drop: Cell<f32>,
    pub waiting: Cell<usize>,
    /// the light theme: a plain light glyph is painted dark, as on the bar
    light: Cell<bool>,
}

impl Icons {
    /// `wake` is called on the worker's thread when pictures are there.
    pub fn new(k: &Rc<Kit>, load: Load, wake: impl Fn() + Send + Sync + 'static) -> Rc<Icons> {
        let (ask, todo) = channel::<(String, u32)>();
        let (out, got) = channel();
        // small pictures of images and films take long: they have a worker of their own and hold up no icon
        let (slow, films) = channel::<(String, u32)>();
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(wake);
        for (todo, slow) in [(todo, Some(slow)), (films, None)] {
            let (load, out, wake) = (load.clone(), out.clone(), wake.clone());
            let _ = std::thread::Builder::new().name("start-icons".into()).spawn(move || {
                let _c = rtbcore::util::Com::init();
                let mut wait: Vec<(String, u32)> = vec![];
                loop {
                    wait.extend(todo.try_iter());
                    // of the files, what was asked for last is on the screen now; apps come in their order
                    let next = wait.iter().rposition(|w| w.0.starts_with("file:") || w.0.starts_with("ext:")).or((!wait.is_empty()).then_some(0));
                    let Some((id, px)) = next.map(|i| wait.remove(i)).or_else(|| todo.recv().ok()) else { break };
                    if let Some(s) = slow.as_ref().filter(|_| id.starts_with("file:")) {
                        let _ = s.send((id, px));
                        continue;
                    }
                    let img = load(&id, px).map(|i| exact(i, px));
                    if out.send((id, px, img)).is_err() {
                        break;
                    }
                    wake();
                }
            });
        }
        Rc::new(Icons { k: k.clone(), map: RefCell::default(), ask, got, colors: RefCell::default(), scale: Cell::new(1.0), drop: Cell::new(0.2), waiting: Cell::new(0), light: Cell::new(false) })
    }

    /// Paints what the worker has brought (a few each time). True: there is more. The second: apps whose colour is new.
    pub fn take(&self) -> bool {
        let t0 = std::time::Instant::now();
        while let Ok((id, px, img)) = self.got.try_recv() {
            self.waiting.set(self.waiting.get().saturating_sub(1));
            if let Some(img) = img {
                self.colors.borrow_mut().entry(id.clone()).or_insert_with(|| main_color(&img));
                for shadow in [false, true] {
                    let e = self.map.borrow().get(&(Pict::App(id.clone()), px, shadow)).cloned();
                    if let Some(e) = e.filter(|e| !e.got.get()) {
                        self.app(&e, &img, px, shadow);
                        // the picture of its kind stands in for a file whose own one is not here yet
                        if let (Some(ext), Ok(p)) = (id.strip_prefix("ext:"), e.brush.Surface()) {
                            for ((w, n, _), o) in self.map.borrow().iter() {
                                if *n == px && !o.got.get() && matches!(w, Pict::App(f) if f.starts_with("file:") && ending(f) == ext) {
                                    let _ = o.brush.SetSurface(&p);
                                }
                            }
                        }
                    }
                }
            }
            if t0.elapsed().as_millis() >= 4 {
                return true;
            }
        }
        false
    }
    fn app(&self, e: &Entry, img: &Image, px: u32, shadow: bool) {
        let k = &self.k;
        let dark;
        let img = if self.light.get() {
            dark = img.clone().for_light_bar();
            &dark
        } else {
            img
        };
        let Some(b) = k.cv.make_bitmap(img.w, img.h, &img.px) else { return };
        let m = self.margin(shadow);
        let (s, a) = (self.scale.get(), self.drop.get());
        let r = R::new(m, m, px as f32, px as f32);
        let n = px as i32 + 2 * m as i32;
        let pale = is_pale(img);
        if let Ok(p) = k.picture(n, n, false, &|cv| {
            if pale {
                // a white icon on the light glass: a soft edge all round (on the dark one it is not seen)
                cv.bitmap_shadow(&b, r, 1.5 * s, 0.0, 0.4);
            }
            if shadow {
                cv.bitmap_shadow(&b, r, 3.0 * s, 2.0 * s, a);
            }
            cv.bitmap(&b, r, 1.0);
        }) {
            let _ = e.brush.SetStretch(CompositionStretch::None);
            let _ = e.brush.SetSurface(&p);
            e.got.set(true);
        }
    }
    /// Room around the picture for its shadow.
    fn margin(&self, shadow: bool) -> f32 {
        if shadow { (10.0 * self.scale.get()).ceil() } else { 0.0 }
    }
    pub fn color(&self, id: &str) -> Option<u32> {
        self.colors.borrow().get(id).copied().flatten()
    }
    /// The theme changed: the app icons are read and painted again, in their places.
    pub fn set_light(&self, on: bool) {
        if self.light.replace(on) == on {
            return;
        }
        let mut again = std::collections::HashSet::new();
        for ((what, px, _), e) in self.map.borrow().iter() {
            if let Pict::App(id) = what {
                e.got.set(false);
                again.insert((id.clone(), *px));
            }
        }
        for a in again {
            self.waiting.set(self.waiting.get() + 1);
            let _ = self.ask.send(a);
        }
    }
    /// The small pictures of files are many: only some hundred are kept.
    pub fn forget_files(&self) {
        let mut m = self.map.borrow_mut();
        let own = |w: &Pict| matches!(w, Pict::App(id) if id.starts_with("file:"));
        if m.keys().filter(|k| own(&k.0)).count() > 400 {
            m.retain(|k, _| !own(&k.0));
            self.colors.borrow_mut().retain(|id, _| !id.starts_with("file:"));
        }
    }
    /// Forget pictures nobody shows any more (a new scale).
    pub fn clear(&self) {
        self.map.borrow_mut().clear();
    }

    fn get(&self, what: &Pict, px: u32, shadow: bool) -> Option<Rc<Entry>> {
        let key = (what.clone(), px, shadow);
        if let Some(e) = self.map.borrow().get(&key) {
            return Some(e.clone());
        }
        let k = &self.k;
        let e = Rc::new(Entry { brush: k.surface_brush().ok()?, got: Cell::new(false) });
        let s = px as f32;
        let white = C(1.0, 1.0, 1.0, 1.0);
        let pic = match what {
            Pict::App(id) => {
                if id.starts_with("file:")
                    && let Some(k) = self.get(&Pict::App(format!("ext:{}", ending(id))), px, shadow)
                    && k.got.get()
                    && let Ok(p) = k.brush.Surface()
                {
                    let _ = e.brush.SetSurface(&p);
                }
                self.waiting.set(self.waiting.get() + 1);
                let _ = self.ask.send((id.clone(), px));
                None
            }
            Pict::Sheet(kind) => k.picture(px as i32, px as i32, false, &|cv| sheet(k, cv, kind, (s * 2.5 / 31.0).round(), 0.0, (s * 26.0 / 31.0).round(), s)).ok(),
            Pict::SheetSq(kind) => k.picture(px as i32, px as i32, false, &|cv| sheet(k, cv, kind, 0.0, 0.0, s, s)).ok(),
            Pict::Sign(n) => k.picture(px as i32, px as i32, true, &|cv| sign(k, cv, n, 0.0, 0.0, s, white, 1.6)).ok(),
            Pict::SignW(n, w) => k.picture(px as i32, px as i32, true, &|cv| sign(k, cv, n, 0.0, 0.0, s, white, *w as f32 / 10.0)).ok(),
            Pict::Letter(t) => {
                let st = Sty::new(s / 2.0, 600, s).center();
                let l = text::lay(k, t, &st, s)?;
                k.picture(px as i32, px as i32, true, &|cv| text::draw(cv, &l.l, 0.0, 0.0, white)).ok()
            }
        };
        if let Some(p) = pic {
            let _ = e.brush.SetSurface(&p);
            e.got.set(true);
        } else {
            // until it is read, the nearest size that is there already stands in for it: never an empty place
            let map = self.map.borrow();
            let near = map.iter().filter(|((w, _, sh), o)| w == what && *sh == shadow && o.got.get()).min_by_key(|((_, p, _), _)| p.abs_diff(px));
            if let Some(p) = near.and_then(|(_, o)| o.brush.Surface().ok()) {
                let _ = e.brush.SetStretch(CompositionStretch::Fill);
                let _ = e.brush.SetSurface(&p);
            }
        }
        self.map.borrow_mut().insert(key, e.clone());
        Some(e)
    }
}

/// A file's ending in small letters.
fn ending(name: &str) -> String {
    name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default()
}

/// Mostly almost white: it needs an edge to be seen on a light ground.
fn is_pale(img: &Image) -> bool {
    let solid = img.px.chunks_exact(4).filter(|p| p[3] >= 120);
    let (all, white) = solid.fold((0u32, 0u32), |(all, white), p| (all + 1, white + (p[0].min(p[1]).min(p[2]) >= 215) as u32));
    all > 0 && white * 10 >= all * 6
}

/// The page's rule for the light: the main colour of the icon; grey icons have none.
pub fn main_color(img: &Image) -> Option<u32> {
    // 24 kinds of hue, each with the weight of its strong pixels
    let mut bins = [[0.0f64; 4]; 24];
    let mut all = 0.0f64;
    for p in img.px.chunks_exact(4) {
        if p[3] < 120 {
            continue;
        }
        let (b, g, r) = (p[0] as f64, p[1] as f64, p[2] as f64);
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        let d = hi - lo;
        all += 1.0;
        if d < 38.0 || hi < 40.0 {
            continue;
        }
        let h = if hi == r { (g - b) / d + 6.0 } else if hi == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 } % 6.0;
        let w = d / 255.0 * (hi / 255.0);
        let bin = &mut bins[(h * 4.0) as usize % 24];
        for (i, v) in [r, g, b].into_iter().enumerate() {
            bin[i] += v * w;
        }
        bin[3] += w;
    }
    // neighbours count half: one colour often lies on both sides of a line between two kinds
    let score = |i: usize| bins[i][3] + 0.5 * (bins[(i + 1) % 24][3] + bins[(i + 23) % 24][3]);
    let best = (0..24).max_by(|a, b| score(*a).total_cmp(&score(*b)))?;
    let mut s = [0.0f64; 4];
    for (i, k) in [(best, 1.0), ((best + 1) % 24, 0.5), ((best + 23) % 24, 0.5)] {
        for (a, b) in s.iter_mut().zip(bins[i]) {
            *a += b * k;
        }
    }
    if all < 1.0 || s[3] / all < 0.02 {
        return None;
    }
    let c = [s[0] / s[3], s[1] / s[3], s[2] / s[3]].map(|v| v.round().clamp(0.0, 255.0) as u32);
    (c.iter().max()? - c.iter().min()? >= 38).then_some(c[0] << 16 | c[1] << 8 | c[2])
}

/// The picture at exactly `px`, made smaller with every pixel counted by its share (the shell often gives a bigger one).
pub fn exact(img: Image, px: u32) -> Image {
    if img.w == px && img.h == px || img.w == 0 || img.h == 0 || px == 0 {
        return img;
    }
    let n = px as usize;
    let side = img.w.max(img.h) as f32;
    let k = side / px as f32;
    let (offx, offy) = ((side - img.w as f32) / 2.0, (side - img.h as f32) / 2.0);
    // Lanczos 3 along one side, then the other, in premultiplied colours
    let lanczos = |x: f32| {
        let x = x.abs();
        if x < 1e-4 {
            return 1.0;
        }
        if x >= 3.0 {
            return 0.0;
        }
        let a = std::f32::consts::PI * x;
        3.0 * a.sin() * (a / 3.0).sin() / (a * a)
    };
    let sup = k.max(1.0);
    let row = |len: u32, off: f32| -> Vec<(usize, Vec<f32>)> {
        (0..n)
            .map(|i| {
                let c = (i as f32 + 0.5) * k - off;
                let a = (c - 3.0 * sup).floor().max(0.0) as usize;
                let b = ((c + 3.0 * sup).ceil().max(0.0) as usize).min(len as usize);
                let mut w: Vec<f32> = (a..b).map(|j| lanczos((j as f32 + 0.5 - c) / sup)).collect();
                // (outside the picture is nothing: the sum is over the whole kernel)
                let all: f32 = (((c - 3.0 * sup).floor() as i32)..((c + 3.0 * sup).ceil() as i32)).map(|j| lanczos((j as f32 + 0.5 - c) / sup)).sum();
                w.iter_mut().for_each(|v| *v /= all.max(1e-6));
                (a, w)
            })
            .collect()
    };
    let (cols, rows) = (row(img.w, offx), row(img.h, offy));
    let (w, h) = (img.w as usize, img.h as usize);
    let mut mid = vec![0.0f32; n * h * 4];
    for y in 0..h {
        for (x, (a, ws)) in cols.iter().enumerate() {
            let o = (y * n + x) * 4;
            for (j, f) in ws.iter().enumerate() {
                let p = &img.px[(y * w + a + j) * 4..][..4];
                let al = p[3] as f32 / 255.0;
                for c in 0..3 {
                    mid[o + c] += p[c] as f32 * al * f;
                }
                mid[o + 3] += p[3] as f32 * f;
            }
        }
    }
    let mut out = vec![0u8; n * n * 4];
    for (y, (a, ws)) in rows.iter().enumerate() {
        for x in 0..n {
            let mut s = [0.0f32; 4];
            for (j, f) in ws.iter().enumerate() {
                let p = &mid[((a + j) * n + x) * 4..][..4];
                for c in 0..4 {
                    s[c] += p[c] * f;
                }
            }
            let al = (s[3] / 255.0).clamp(0.0, 1.0);
            let o = (y * n + x) * 4;
            for c in 0..3 {
                out[o + c] = if al > 0.002 { (s[c] / al).round().clamp(0.0, 255.0) as u8 } else { 0 };
            }
            out[o + 3] = (al * 255.0).round() as u8;
        }
    }
    Image { w: px, h: px, px: out }
}

// ---------------------------------------------------------------------------------------------------------------
// one icon in the scene

/// An icon at a place, always seen in a picture of its real size when it stands still: while it grows, the bigger
/// picture grows out of the smaller size; while it shrinks, the bigger one shrinks and the small one takes its place at
/// the end.
#[derive(Clone)]
pub struct Icon(Rc<RefCell<In>>);

struct In {
    k: Rc<Kit>,
    ic: Rc<Icons>,
    n: Node,
    sprite: SpriteVisual,
    mask: Option<(CompositionMaskBrush, Ink)>,
    what: Pict,
    shadow: bool,
    /// the side of the picture shown, without its margin
    px: f32,
    m: f32,
    /// where it goes: its middle and size
    cx: f32,
    cy: f32,
    size: f32,
    /// it was looked for with this many pixels already
    shown: Option<Rc<Entry>>,
}

impl In {
    fn picture(&mut self, px: f32) {
        self.px = px;
        self.m = self.ic.margin(self.shadow);
        let Some(e) = self.ic.get(&self.what, px as u32, self.shadow) else { return };
        let _ = match &self.mask {
            Some((m, _)) => m.SetMask(&e.brush),
            None => self.sprite.SetBrush(&e.brush),
        };
        self.shown = Some(e);
        let n = px + 2.0 * self.m;
        self.n.to_wh(&self.k.clone(), n, n, How::Now);
        self.n.pivot(n / 2.0, n / 2.0);
    }
    fn corner(&self) -> (f32, f32) {
        ((self.cx - self.px / 2.0 + 0.01).round() - self.m, (self.cy - self.px / 2.0 + 0.01).round() - self.m)
    }
    fn still(&mut self) {
        let k = self.k.clone();
        if self.px != self.size {
            self.picture(self.size);
        }
        let (x, y) = self.corner();
        for (p, v) in [(P::X, x), (P::Y, y), (P::S, 1.0)] {
            self.n.start(&k, p, None, v, How::Now);
        }
    }
}

impl Icon {
    pub fn new(k: &Rc<Kit>, ic: &Rc<Icons>, what: Pict, shadow: bool, ink: Option<C>) -> Result<Icon> {
        let sprite = k.comp.CreateSpriteVisual()?;
        let mask = if what.thin() {
            let i = Ink::new(k, ink.unwrap_or(C(1.0, 1.0, 1.0, 1.0)))?;
            let m = k.comp.CreateMaskBrush()?;
            m.SetSource(&i.b)?;
            sprite.SetBrush(&m)?;
            Some((m, i))
        } else {
            None
        };
        Ok(Icon(Rc::new(RefCell::new(In { k: k.clone(), ic: ic.clone(), n: Node::new(&sprite)?, sprite, mask, what, shadow, px: 0.0, m: 0.0, cx: 0.0, cy: 0.0, size: 0.0, shown: None }))))
    }
    pub fn visual(&self) -> SpriteVisual {
        self.0.borrow().sprite.clone()
    }
    pub fn what(&self) -> Pict {
        self.0.borrow().what.clone()
    }
    /// Another picture in the same place.
    pub fn change(&self, what: Pict) {
        let mut i = self.0.borrow_mut();
        if i.what != what {
            i.what = what;
            let px = i.px;
            if px > 0.0 {
                i.picture(px);
            }
        }
    }
    pub fn ink(&self, c: C, ms: f32) {
        let mut i = self.0.borrow_mut();
        let k = i.k.clone();
        if let Some((_, ink)) = &mut i.mask {
            ink.go(&k, c, ms);
        }
    }
    pub fn fade(&self, o: f32, how: How) {
        let mut i = self.0.borrow_mut();
        let k = i.k.clone();
        i.n.go(&k, P::O, o, how);
    }
    pub fn turn(&self, deg: f32, how: How) {
        let mut i = self.0.borrow_mut();
        let k = i.k.clone();
        i.n.go(&k, P::R, deg, how);
    }
    /// Its middle and its size, when it stands still.
    pub fn target(&self) -> (f32, f32, f32) {
        let i = self.0.borrow();
        (i.cx, i.cy, i.size)
    }
    /// Its middle goes to (cx, cy) and it becomes `size` pixels wide.
    pub fn place(&self, cx: f32, cy: f32, size: f32, how: How) {
        let mut g = self.0.borrow_mut();
        let i = &mut *g;
        let size = size.round().max(1.0);
        if (i.cx, i.cy, i.size) == (cx, cy, size) && i.shown.is_some() {
            return;
        }
        let k = i.k.clone();
        let first = i.shown.is_none();
        let same = i.size == size;
        (i.cx, i.cy, i.size) = (cx, cy, size);
        if first || how == How::Now || !k.motion.get() {
            i.still();
            return;
        }
        if size >= i.px {
            if size > i.px {
                // the middle and the size as they are seen now, told of the new picture
                let half = i.px / 2.0 + i.m;
                let (mx, my, s) = (i.n.now(P::X) + half, i.n.now(P::Y) + half, i.n.now(P::S) * i.px / size);
                i.picture(size);
                let half = i.px / 2.0 + i.m;
                let (x, y) = i.corner();
                i.n.start(&k, P::X, Some(mx - half), x, how);
                i.n.start(&k, P::Y, Some(my - half), y, how);
                i.n.start(&k, P::S, Some(s), 1.0, how);
            } else {
                let (x, y) = i.corner();
                i.n.to_xy(&k, x, y, how);
                i.n.go(&k, P::S, 1.0, how);
            }
            return;
        }
        let (x, y) = (cx - i.px / 2.0 - i.m, cy - i.px / 2.0 - i.m);
        i.n.to_xy(&k, x, y, how);
        i.n.go(&k, P::S, size / i.px, how);
        if !same {
            let me = Rc::downgrade(&self.0);
            k.later(how.secs() + 0.02, move || {
                if let Some(i) = me.upgrade() {
                    let mut i = i.borrow_mut();
                    // (it may have been sent elsewhere in the meantime)
                    if i.size == size && !i.n.moving(P::S) {
                        i.still();
                    }
                }
            });
        }
    }
}

pub fn app_icon(k: &Rc<Kit>, ic: &Rc<Icons>, id: &str, shadow: bool) -> Result<Icon> {
    Icon::new(k, ic, Pict::App(id.to_string()), shadow, None)
}
pub fn sign_icon(k: &Rc<Kit>, ic: &Rc<Icons>, name: &'static str, c: C) -> Result<Icon> {
    Icon::new(k, ic, Pict::Sign(name), false, Some(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_icon_has_no_colour_and_a_red_one_has() {
        let img = |c: [u8; 4]| Image { w: 8, h: 8, px: c.repeat(64) };
        assert_eq!(main_color(&img([120, 125, 118, 255])), None);
        let c = main_color(&img([40, 30, 220, 255])).unwrap();
        assert!(c >> 16 > 200 && (c & 255) < 60, "{c:x}");
        // clear pixels do not count
        assert_eq!(main_color(&img([40, 30, 220, 10])), None);
    }

    #[test]
    fn an_icon_is_made_exactly_as_small_as_asked() {
        let img = Image { w: 96, h: 96, px: [10u8, 200, 60, 255].repeat(96 * 96) };
        for px in [17, 26, 48, 51, 96] {
            let i = exact(img.clone(), px);
            assert_eq!((i.w, i.h, i.px.len()), (px, px, (px * px * 4) as usize));
            // the middle keeps its colour
            let m = ((px / 2 * px + px / 2) * 4) as usize;
            assert!((i.px[m + 1] as i32 - 200).abs() <= 2 && i.px[m + 3] == 255);
        }
    }

    #[test]
    fn numbers_of_a_path_without_spaces() {
        let mut r = Read { b: b"1.5.5-2,.3 10", i: 0 };
        let v: Vec<f32> = std::iter::from_fn(|| r.more().then(|| r.num())).collect();
        assert_eq!(v, [1.5, 0.5, -2.0, 0.3, 10.0]);
        // the flags of an arc
        let mut r = Read { b: b"4 4 0 018 0", i: 0 };
        let a = (r.num(), r.num(), r.num());
        assert_eq!((a, r.flag(), r.flag(), r.num(), r.num()), ((4.0, 4.0, 0.0), false, true, 8.0, 0.0));
    }
}
