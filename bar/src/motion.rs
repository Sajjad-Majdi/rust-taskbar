//! The bar's motion, done by Windows' compositor (Windows 11, with the backdrop visual).
//!
//! The bar used to paint itself whole for every frame of a motion: 3 to 60 ms on the UI thread, where a frame of a
//! 360 Hz screen lasts 2.8 ms. Here every part of the bar is a picture of its own (a piece): the glass, each item,
//! each app's icon. A piece is painted when what it shows changes, and never because it moves. Where the pieces are
//! is told to the compositor as formulas over five numbers in one property set: the pointer's place along the apps
//! island (`px`), the magnifier's strength (`k`) and how far each island is out (`f0` to `f2`). A motion runs on
//! these numbers, on the compositor's side, at the screen's own rate, also while the UI thread is busy.
//!
//! - Which piece changed is found by summing up its drawing calls (gfx::Record): `draw_bar` stays the one place
//!   that knows how the bar looks (ui::Part names the pieces).
//! - A window never changes while something in it moves: it is made for the whole way of its island. Its region (one
//!   rectangle) takes the pointer: the island at rest, the way while it slides, the handle when it is away.
//! - `layout_bar` still says where everything is at this moment (clicks, hover, pages): the same easing, asked when
//!   a pointer message comes.
//! - What a tile shows while an app is carried, a page's button lights up or the language changes is still painted,
//!   but only that piece.
//! - Windows 10, "old_glass" and a call that fails: the bar paints itself as before (live.rs).
//!
//! Child module of `live`: it works on the bar's own state, on the UI thread.
use super::*;
use std::rc::Rc;
use std::time::Instant;
use windows::Foundation::{Size, TimeSpan};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionGraphicsDevice, CompositionNineGridBrush, CompositionObject, CompositionPropertySet, CompositionStretch, CompositionSurfaceBrush, Compositor, ContainerVisual,
    CompositionMappingMode, CompositionRoundedRectangleGeometry, CubicBezierEasingFunction, RectangleClip, ShapeVisual, SpriteVisual, Visual,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::System::WinRT::Composition::{ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop};
use windows::core::{Error, HSTRING, Interface, Result, h};
use windows_numerics::{Vector2, Vector3};

/// everything that moved has come to rest: the windows' regions and the bar's own layout follow
pub(super) const T_MOTION: usize = 41;
/// where a part waits that must not be seen (an opacity on a parent would take the blur behind the glass away)
const NOWHERE: f32 = -20000.0;
/// bars that could not be made this way, one after the other: after three the bar paints itself for good
static FAILS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

// ---------------------------------------------------------------------------------------------------------------
// tests: what was painted, and when

static PIECES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static PIXELS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// RTB_TRACE_MOTION=FILE: one line for each time the bar works (tests only).
pub(super) fn tracing() -> Option<&'static str> {
    static FILE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    FILE.get_or_init(|| std::env::var("RTB_TRACE_MOTION").ok()).as_deref()
}

pub(super) fn trace(what: &str, t0: Instant) {
    use std::io::Write;
    let (n, px) = (PIECES.swap(0, Ordering::Relaxed), PIXELS.swap(0, Ordering::Relaxed));
    let Some(f) = tracing() else { return };
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
        let _ = writeln!(f, "{at:.4} {what} {n} {px} {:.3}", t0.elapsed().as_secs_f64() * 1000.0);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the compositor's side

struct Gfx {
    dev: *const Dev,
    comp: Compositor,
    surfaces: CompositionGraphicsDevice,
    /// 1 - (1 - t)^3 as a curve: exactly `ease_val`
    ease: CubicBezierEasingFunction,
}

/// The thread's compositor with our graphics device; made again when either is a new one (a lost device).
fn gfx(dev: &'static Dev) -> Result<Rc<Gfx>> {
    thread_local! {
        static NOW: RefCell<Option<Rc<Gfx>>> = const { RefCell::new(None) };
    }
    let comp = crate::gfx::compositor()?;
    if let Some(g) = NOW.with(|n| n.borrow().clone()).filter(|g| std::ptr::eq(g.dev, dev) && g.comp == comp) {
        return Ok(g);
    }
    let surfaces = unsafe { comp.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&dev.d3d)? };
    let ease = comp.CreateCubicBezierEasingFunction(Vector2 { X: 1.0 / 3.0, Y: 1.0 }, Vector2 { X: 2.0 / 3.0, Y: 1.0 })?;
    let g = Rc::new(Gfx { dev, comp, surfaces, ease });
    // the old one stays in memory (like the lost device it belongs to, `rebuild_device`): let go of while the
    // compositor still has work of it, Windows ends the program (0xC0000602)
    std::mem::forget(NOW.with(|n| n.borrow_mut().replace(g.clone())));
    Ok(g)
}

fn span(secs: f32) -> TimeSpan {
    TimeSpan { Duration: (secs.max(0.001) as f64 * 1e7) as i64 }
}

/// A number in a formula.
fn num(v: f32) -> String {
    if v < 0.0 { format!("(-{:.5})", -v) } else { format!("{v:.5}") }
}

/// A place or a size: a number, and what the compositor adds to it (empty: nothing moves it).
#[derive(Clone, Debug, Default, PartialEq)]
struct Ex {
    k: f32,
    add: String,
}

impl Ex {
    fn k(k: f32) -> Ex {
        Ex { k, add: String::new() }
    }
    fn plus(k: f32, add: &str) -> Ex {
        Ex { k, add: add.to_string() }
    }
    fn s(&self) -> String {
        if self.add.is_empty() { num(self.k) } else { format!("({} + {})", num(self.k), self.add) }
    }
}

/// The numbers the formulas are over: `e` what moves (see above), `g` each tile's growth in pixels (`g0`, `g1`, ..),
/// `t` the island's whole growth (`x`) and how far its start moves (`b`).
struct Links {
    g: Rc<Gfx>,
    e: CompositionPropertySet,
    grow: CompositionPropertySet,
    total: CompositionPropertySet,
}

impl Links {
    fn run(&self, o: &CompositionObject, name: &HSTRING, formula: &str) -> Result<()> {
        let x = self.g.comp.CreateExpressionAnimationWithExpression(&HSTRING::from(formula))?;
        x.SetReferenceParameter(h!("e"), &self.e)?;
        x.SetReferenceParameter(h!("g"), &self.grow)?;
        x.SetReferenceParameter(h!("t"), &self.total)?;
        o.StartAnimation(name, &x)
    }

    /// One of the five numbers goes to `to` from where it is, eased like `ease_val`.
    fn go(&self, name: &HSTRING, to: f32, secs: f32) -> Result<()> {
        let a = self.g.comp.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1.0, to, &self.g.ease)?;
        a.SetDuration(span(secs))?;
        self.e.StartAnimation(name, &a)
    }

    /// The same on a spring (angular frequency, damping): Liquid Glass passes its place a little and comes back.
    fn sway(&self, name: &HSTRING, to: f32, w: f32, z: f32) -> Result<()> {
        let a = self.g.comp.CreateSpringScalarAnimation()?;
        a.SetDampingRatio(z)?;
        a.SetPeriod(span(1.0 / w))?;
        let to: windows::Foundation::IReference<f32> = windows::Foundation::PropertyValue::CreateSingle(to)?.cast()?;
        a.SetFinalValue(&to)?;
        self.e.StartAnimation(name, &a)
    }
}

/// One property that is only told to the compositor when it changes.
#[derive(Default)]
struct Told {
    last: String,
    /// an animation has held it: a plain value set now can get lost (the compositor does not know where the animation
    /// left it), so from then on it is always a formula
    ran: bool,
}

impl Told {
    /// True: `key` is new, tell it.
    fn new_key(&mut self, key: String) -> bool {
        let new = self.last != key;
        self.last = key;
        new
    }
}

/// A visual and what it was told.
struct Node {
    v: Visual,
    off: Told,
    size: Told,
    scale: Told,
    fade: Told,
}

impl Node {
    fn new(v: &impl Interface) -> Result<Node> {
        Ok(Node { v: v.cast()?, off: Told::default(), size: Told::default(), scale: Told::default(), fade: Told::default() })
    }

    fn place(&mut self, l: &Links, x: &Ex, y: &Ex) -> Result<()> {
        let f = format!("Vector3({}, {}, 0)", x.s(), y.s());
        if !self.off.new_key(f) {
            return Ok(());
        }
        if x.add.is_empty() && y.add.is_empty() && !self.off.ran {
            return self.v.SetOffset(Vector3 { X: x.k, Y: y.k, Z: 0.0 });
        }
        self.off.ran = true;
        l.run(&self.v.cast()?, h!("Offset"), &self.off.last)
    }

    fn at(&mut self, l: &Links, x: f32, y: f32) -> Result<()> {
        self.place(l, &Ex::k(x), &Ex::k(y))
    }

    /// Glide to (x, y) in `secs`, from `from` or from where it is.
    fn glide(&mut self, l: &Links, from: Option<(f32, f32)>, x: f32, y: f32, secs: f32) -> Result<()> {
        if !self.off.new_key(format!("Vector3({}, {}, 0)", num(x), num(y))) && from.is_none() {
            return Ok(());
        }
        self.off.ran = true;
        let a = l.g.comp.CreateVector3KeyFrameAnimation()?;
        if let Some((fx, fy)) = from {
            a.InsertKeyFrame(0.0, Vector3 { X: fx, Y: fy, Z: 0.0 })?;
        }
        a.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: x, Y: y, Z: 0.0 }, &l.g.ease)?;
        a.SetDuration(span(secs))?;
        self.v.cast::<CompositionObject>()?.StartAnimation(h!("Offset"), &a)
    }

    /// Glide there like a drop: it grows long towards its new place and draws together again.
    fn flow(&mut self, l: &Links, was: (f32, f32), x: f32, y: f32, w: f32, hh: f32, secs: f32) -> Result<()> {
        self.off.new_key(format!("Vector3({}, {}, 0)", num(x), num(y)));
        (self.off.ran, self.size.ran) = (true, true);
        let far = (x - was.0, y - was.1);
        let o = self.v.cast::<CompositionObject>()?;
        let (a, b) = (l.g.comp.CreateVector3KeyFrameAnimation()?, l.g.comp.CreateVector2KeyFrameAnimation()?);
        let ease = |a: f32, b: f32, c: f32, d: f32| l.g.comp.CreateCubicBezierEasingFunction(Vector2 { X: a, Y: b }, Vector2 { X: c, Y: d });
        let long = (1.2 * w.max(hh)).min(0.5 * (far.0.abs() + far.1.abs()));
        let (dx, dy) = (if far.0.abs() > 1.0 { long } else { 0.0 }, if far.1.abs() > 1.0 { long } else { 0.0 });
        // half way: long; its back end is still near the old place
        let mid = |from: f32, far: f32, d: f32| if far >= 0.0 { from + far * 0.3 } else { from + far * 0.72 - d * 0.1 };
        a.InsertKeyFrameWithEasingFunction(0.32, Vector3 { X: mid(was.0, far.0, dx), Y: mid(was.1, far.1, dy), Z: 0.0 }, &ease(0.3, 0.2, 0.6, 1.0)?)?;
        a.InsertKeyFrameWithEasingFunction(0.7, Vector3 { X: x + 0.03 * w * far.0.signum(), Y: y + 0.03 * hh * far.1.signum() * (dy > 0.0) as u8 as f32, Z: 0.0 }, &ease(0.4, 0.0, 0.4, 1.0)?)?;
        a.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: x, Y: y, Z: 0.0 }, &l.g.ease)?;
        b.InsertKeyFrameWithEasingFunction(0.32, Vector2 { X: w + dx, Y: hh + dy }, &ease(0.3, 0.2, 0.6, 1.0)?)?;
        b.InsertKeyFrameWithEasingFunction(0.7, Vector2 { X: if dx > 0.0 { w * 0.95 } else { w }, Y: if dy > 0.0 { hh * 0.95 } else { hh } }, &ease(0.4, 0.0, 0.4, 1.0)?)?;
        b.InsertKeyFrameWithEasingFunction(1.0, Vector2 { X: w, Y: hh }, &l.g.ease)?;
        a.SetDuration(span(secs))?;
        b.SetDuration(span(secs))?;
        o.StartAnimation(h!("Offset"), &a)?;
        o.StartAnimation(h!("Size"), &b)
    }

    fn sized(&mut self, l: &Links, w: &Ex, hh: &Ex) -> Result<()> {
        if !self.size.new_key(format!("Vector2({}, {})", w.s(), hh.s())) {
            return Ok(());
        }
        if w.add.is_empty() && hh.add.is_empty() && !self.size.ran {
            return self.v.SetSize(Vector2 { X: w.k, Y: hh.k });
        }
        self.size.ran = true;
        l.run(&self.v.cast()?, h!("Size"), &self.size.last)
    }

    /// Grows by `f` around (cx, cy), a point of its own.
    fn scaled(&mut self, l: &Links, cx: f32, cy: f32, f: &str) -> Result<()> {
        if !self.scale.new_key(format!("Vector3({f}, {f}, 1)")) {
            return Ok(());
        }
        self.v.SetCenterPoint(Vector3 { X: cx, Y: cy, Z: 0.0 })?;
        l.run(&self.v.cast()?, h!("Scale"), &self.scale.last)
    }

    /// Shown while the formula is true (None: always).
    fn shown(&mut self, l: &Links, when: Option<String>) -> Result<()> {
        let f = when.map(|w| format!("({w}) ? 1 : 0")).unwrap_or("1".into());
        if !self.fade.new_key(f) {
            return Ok(());
        }
        if self.fade.last == "1" && !self.fade.ran {
            return self.v.SetOpacity(1.0);
        }
        self.fade.ran = true;
        l.run(&self.v.cast()?, h!("Opacity"), &self.fade.last)
    }
}

/// One picture of the bar: a sprite with a surface that is painted only when its content is new.
struct Piece {
    n: Node,
    sprite: SpriteVisual,
    brush: CompositionSurfaceBrush,
    surf: Option<CompositionDrawingSurface>,
    size: (i32, i32),
    rec: Option<Record>,
    /// its middle stretches along this way (true: down), its ends of this length stay as painted
    nine: Option<(CompositionNineGridBrush, bool, f32)>,
}

impl Piece {
    fn new(l: &Links) -> Result<Piece> {
        let sprite = l.g.comp.CreateSpriteVisual()?;
        let brush = l.g.comp.CreateSurfaceBrush()?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        sprite.SetBrush(&brush)?;
        Ok(Piece { n: Node::new(&sprite)?, sprite, brush, surf: None, size: (0, 0), rec: None, nine: None })
    }

    /// Paint what `draw` draws in `r` (bar coordinates, whole pixels), unless it is the same as last time.
    fn paint(&mut self, l: &Links, cv: &Canvas, r: R, draw: &mut dyn FnMut(&Canvas)) -> Result<()> {
        let size = (r.w.ceil().max(1.0) as i32, r.h.ceil().max(1.0) as i32);
        cv.record(r.x, r.y);
        draw(cv);
        let rec = cv.record_end();
        if self.surf.is_some() && self.size == size && self.rec.as_ref().map(|x| x.sum) == rec.as_ref().map(|x| x.sum) {
            return Ok(());
        }
        // (until it is painted whole its picture is unknown)
        self.rec = None;
        if self.surf.is_none() {
            let s = l.g.surfaces.CreateDrawingSurface(Size { Width: size.0 as f32, Height: size.1 as f32 }, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
            self.brush.SetSurface(&s)?;
            self.surf = Some(s);
            self.size = size;
        }
        let Some(surf) = &self.surf else { return Ok(()) };
        let io: ICompositionDrawingSurfaceInterop = surf.cast()?;
        unsafe {
            if self.size != size {
                io.Resize(SIZE { cx: size.0, cy: size.1 })?;
                self.size = size;
            }
            // the surface may be a part of a bigger one: our picture starts at `at`, nothing beside it may change
            let mut at = POINT::default();
            let target: IDXGISurface = io.BeginDraw(None, &mut at)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let drawn = cv.dc.CreateBitmapFromDxgiSurface(&target, Some(&props)).and_then(|bmp| {
                cv.dc.SetTarget(&bmp);
                cv.dc.BeginDraw();
                cv.offset(at.x as f32 - r.x, at.y as f32 - r.y);
                cv.clip(R::new(r.x, r.y, size.0 as f32, size.1 as f32));
                cv.clear(C(0.0, 0.0, 0.0, 0.0));
                draw(cv);
                cv.unclip();
                cv.offset(0.0, 0.0);
                let done = cv.dc.EndDraw(None, None);
                cv.dc.SetTarget(None);
                done
            });
            io.EndDraw()?;
            drawn?;
        }
        self.rec = rec;
        PIECES.fetch_add(1, Ordering::Relaxed);
        PIXELS.fetch_add((size.0 * size.1) as u32, Ordering::Relaxed);
        Ok(())
    }

    /// As big as it is painted.
    fn plain(&mut self, l: &Links) -> Result<()> {
        if self.nine.take().is_some() {
            self.brush.SetStretch(CompositionStretch::None)?;
            self.sprite.SetBrush(&self.brush)?;
        }
        self.n.sized(l, &Ex::k(self.size.0 as f32), &Ex::k(self.size.1 as f32))
    }

    /// Its middle stretches (down, or to the right), so it can be longer than it is painted; `end`: how much of
    /// both ends stays.
    fn stretch(&mut self, l: &Links, down: bool, end: f32, w: &Ex, hh: &Ex) -> Result<()> {
        if self.nine.as_ref().map(|n| (n.1, n.2)) != Some((down, end)) {
            let n = l.g.comp.CreateNineGridBrush()?;
            self.brush.SetStretch(CompositionStretch::Fill)?;
            n.SetSource(&self.brush)?;
            if down {
                n.SetInsetsWithValues(0.0, end, 0.0, end)?;
            } else {
                n.SetInsetsWithValues(end, 0.0, end, 0.0)?;
            }
            self.sprite.SetBrush(&n)?;
            self.nine = Some((n, down, end));
        }
        self.n.sized(l, w, hh)
    }
}

/// The smallest rectangle of whole pixels around `r`.
fn outer(r: R) -> R {
    let (x, y) = (r.x.floor(), r.y.floor());
    R::new(x, y, r.r().ceil() - x, r.b().ceil() - y)
}

fn both(a: R, b: R) -> R {
    if a.w <= 0.0 {
        return b;
    }
    if b.w <= 0.0 {
        return a;
    }
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    R::new(x, y, a.r().max(b.r()) - x, a.b().max(b.b()) - y)
}

// ---------------------------------------------------------------------------------------------------------------
// one bar

/// What a window shows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Who {
    Isl(usize),
    Act(usize),
}

/// An island's shape for this moment and all moments of its motion: glass, blur and shadow follow it.
struct Shape {
    who: Who,
    /// the plate at rest (or, in the language pop, now) and its corners
    r: R,
    rad: f32,
    /// the magnifier lengthens it
    grows: bool,
    /// where it goes when it slides
    slide: (Ex, Ex),
    /// it is away for good (only the handle is there)
    away: bool,
    /// where it stays when nothing runs
    rests: R,
    /// what is in its window is placed from this corner (the island's own, whole pixels): an island that is carried
    /// along its edge is one window that moves, nothing in it is told anything (the two would reach the screen in
    /// different frames)
    from: (f32, f32),
    /// it slides now: its whole way
    way: Option<R>,
}

/// The light in an island of liquid glass: a soft gleam under the pointer, and the rim that lights up next to it. Both
/// follow the pointer on a spring (`lx`, `ly`, `lo` of the property set); nothing is painted for it.
struct Gleam {
    n: Node,
    geo: [CompositionRoundedRectangleGeometry; 2],
    brush: Vec<CompositionObject>,
    rad: f32,
    at: String,
}

impl Gleam {
    fn new(l: &Links, dark: bool, s: f32) -> Result<Gleam> {
        let c = &l.g.comp;
        let v: ShapeVisual = c.CreateShapeVisual()?;
        let me: CompositionObject = v.cast()?;
        let (g0, g1) = (c.CreateRoundedRectangleGeometry()?, c.CreateRoundedRectangleGeometry()?);
        let line = (1.5 * s).max(1.0);
        g1.SetOffset(Vector2 { X: line / 2.0, Y: line / 2.0 })?;
        for (g, f) in [(&g0, "v.Size".to_string()), (&g1, format!("Vector2(Max(v.Size.X - {line:.2}, 0), Max(v.Size.Y - {line:.2}, 0))"))] {
            let x = c.CreateExpressionAnimationWithExpression(&HSTRING::from(f))?;
            x.SetReferenceParameter(h!("v"), &me)?;
            g.StartAnimation(h!("Size"), &x)?;
        }
        let mut brush = vec![];
        for (g, strong, reach) in [(&g0, if dark { 0.20 } else { 0.50 }, 74.0), (&g1, if dark { 0.85 } else { 1.0 }, 92.0)] {
            let b = c.CreateRadialGradientBrush()?;
            b.SetMappingMode(CompositionMappingMode::Absolute)?;
            b.SetEllipseRadius(Vector2 { X: reach * s, Y: reach * s })?;
            for (at, a) in [(0.0, strong), (0.45, strong * 0.42), (1.0, 0.0)] {
                b.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, windows::UI::Color { A: (a * 255.0f32) as u8, R: 255, G: 255, B: 255 })?)?;
            }
            let sh = c.CreateSpriteShapeWithGeometry(g)?;
            if brush.is_empty() {
                sh.SetFillBrush(&b)?;
            } else {
                sh.SetStrokeBrush(&b)?;
                sh.SetStrokeThickness(line)?;
            }
            v.Shapes()?.Append(&sh)?;
            brush.push(b.cast()?);
        }
        l.run(&me, h!("Opacity"), "e.lo")?;
        Ok(Gleam { n: Node::new(&v)?, geo: [g0, g1], brush, rad: -1.0, at: String::new() })
    }
    /// `x`, `y`: in its window; `off`: from there to the bar's own coordinates.
    fn place(&mut self, l: &Links, x: &Ex, y: &Ex, w: &Ex, hh: &Ex, rad: f32, off: (f32, f32)) -> Result<()> {
        self.n.place(l, x, y)?;
        self.n.sized(l, w, hh)?;
        if self.rad != rad {
            self.rad = rad;
            for g in &self.geo {
                g.SetCornerRadius(Vector2 { X: rad, Y: rad })?;
            }
        }
        let at = format!("Vector2(e.lx - {} - {}, e.ly - {} - {})", num(off.0), x.s(), num(off.1), y.s());
        if self.at != at {
            for b in &self.brush {
                l.run(b, h!("EllipseCenter"), &at)?;
            }
            self.at = at;
        }
        Ok(())
    }
}

struct Win {
    who: Who,
    gleam: Option<(Gleam, bool)>,
    /// everything in the island's coordinates (`Shape::from`)
    base: Node,
    /// the island (slides); its handle stays
    body: Node,
    back: Node,
    back_on: bool,
    clip: RectangleClip,
    clip_r: Told,
    clip_b: Told,
    clip_rad: f32,
    blur: f32,
    glass: Piece,
    mid: Node,
    mid_c: ContainerVisual,
    tiles_c: ContainerVisual,
    over: ContainerVisual,
    handle_c: ContainerVisual,
    items: Vec<(String, Piece)>,
    /// pieces that come and go above the others (by name)
    tops: Vec<(&'static str, Piece)>,
}

struct Tile {
    key: String,
    root_c: ContainerVisual,
    root: Node,
    /// it slides to a new place: from, to (from the island's start), start
    slide_c: ContainerVisual,
    slide: Node,
    run: (f32, f32, Instant),
    icon: Option<Piece>,
    grown: Option<Piece>,
    plate: Option<Piece>,
    marks: Option<Piece>,
    badge: Option<Piece>,
    badge_grown: Option<Piece>,
    labeled: Option<Piece>,
}

struct ShadeStage {
    target: DesktopWindowTarget,
    base: Node,
    base_c: ContainerVisual,
    parts: Vec<(Who, Node, Piece)>,
}

impl Drop for ShadeStage {
    fn drop(&mut self) {
        let _ = self.target.SetRoot(None);
        let _ = self.target.Close();
    }
}

/// A command the compositor was given: the target, and when the bar decided it.
#[derive(Clone, Copy, PartialEq)]
struct Go(f32, Instant);

pub(super) struct Stage {
    l: Links,
    win: Vec<Win>,
    shade: Option<ShadeStage>,
    tiles: Vec<Tile>,
    hover: Option<(Piece, bool)>,
    /// where that plate goes
    hover_at: Option<(f32, f32)>,
    px: f32,
    /// where the light goes (None: it is out)
    light: Option<(f32, f32)>,
    k: Go,
    f: [Go; 3],
    /// the formulas of `g` and `t` as last told
    grow: Vec<String>,
    total: [String; 2],
    /// everything has come to rest then
    end: Instant,
    /// something runs or has just run: the bar's layout is asked again for each pointer message
    loose: bool,
}

impl Win {
    fn new(l: &Links, who: Who, b: &Backdrop) -> Result<Win> {
        let c = &l.g.comp;
        let (base, body, mid, tiles, over, handle) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?, c.CreateContainerVisual()?, c.CreateContainerVisual()?, c.CreateContainerVisual()?, c.CreateContainerVisual()?);
        let glass = Piece::new(l)?;
        // the blur goes under the glass into the island, and moves with it
        b.root.Children()?.Remove(&b.vis)?;
        let kids = body.Children()?;
        kids.InsertAtTop(&b.vis)?;
        kids.InsertAtTop(&glass.sprite)?;
        for v in [&mid, &tiles, &over] {
            kids.InsertAtTop(v)?;
        }
        base.Children()?.InsertAtTop(&body)?;
        base.Children()?.InsertAtTop(&handle)?;
        b.root.Children()?.InsertAtTop(&base)?;
        Ok(Win {
            who,
            gleam: None,
            base: Node::new(&base)?,
            body: Node::new(&body)?,
            back: Node::new(&b.vis)?,
            back_on: false,
            clip: b.clip.clone(),
            clip_r: Told::default(),
            clip_b: Told::default(),
            clip_rad: -1.0,
            blur: -1.0,
            glass,
            mid: Node::new(&mid)?,
            mid_c: mid,
            tiles_c: tiles,
            over,
            handle_c: handle,
            items: vec![],
            tops: vec![],
        })
    }

    /// The blur behind the glass takes the shape `x`, `y`, `w`, `hh` (None: no blur).
    fn blur(&mut self, l: &Links, at: Option<(&Ex, &Ex, &Ex, &Ex, f32)>, strength: f32) -> Result<()> {
        let Some((x, y, w, hh, rad)) = at else {
            if self.back_on {
                self.back_on = false;
                self.back.v.SetIsVisible(false)?;
            }
            return Ok(());
        };
        self.back.place(l, x, y)?;
        self.back.sized(l, w, hh)?;
        let clip: CompositionObject = self.clip.cast()?;
        for (told, name, v) in [(&mut self.clip_r, h!("Right"), w), (&mut self.clip_b, h!("Bottom"), hh)] {
            if told.new_key(v.s()) {
                if v.add.is_empty() && !told.ran {
                    if name == h!("Right") { self.clip.SetRight(v.k)? } else { self.clip.SetBottom(v.k)? }
                } else {
                    told.ran = true;
                    l.run(&clip, name, &told.last)?;
                }
            }
        }
        if self.clip_rad != rad {
            let v = Vector2 { X: rad, Y: rad };
            self.clip.SetTopLeftRadius(v)?;
            self.clip.SetTopRightRadius(v)?;
            self.clip.SetBottomRightRadius(v)?;
            self.clip.SetBottomLeftRadius(v)?;
            self.clip_rad = rad;
        }
        if self.blur != strength {
            self.back.v.SetOpacity(strength)?;
            self.blur = strength;
        }
        if !self.back_on {
            self.back.v.SetIsVisible(true)?;
            self.back_on = true;
        }
        Ok(())
    }

    /// The piece `name` above the others, made when it is first needed; None takes it away.
    fn top(&mut self, l: &Links, name: &'static str, want: bool) -> Result<Option<&mut Piece>> {
        let at = self.tops.iter().position(|p| p.0 == name);
        match (at, want) {
            (Some(i), true) => return Ok(Some(&mut self.tops[i].1)),
            (Some(i), false) => {
                self.over.Children()?.Remove(&self.tops[i].1.sprite)?;
                self.tops.remove(i);
            }
            (None, true) => {
                let p = Piece::new(l)?;
                self.over.Children()?.InsertAtTop(&p.sprite)?;
                self.tops.push((name, p));
                return Ok(self.tops.last_mut().map(|p| &mut p.1));
            }
            (None, false) => {}
        }
        Ok(None)
    }
}

/// `slot` holds a piece in `c` while it is wanted.
fn keep<'a>(l: &Links, c: &ContainerVisual, slot: &'a mut Option<Piece>, want: bool, at_top: bool) -> Result<Option<&'a mut Piece>> {
    if want && slot.is_none() {
        let p = Piece::new(l)?;
        if at_top { c.Children()?.InsertAtTop(&p.sprite)? } else { c.Children()?.InsertAtBottom(&p.sprite)? }
        *slot = Some(p);
    }
    if !want && let Some(p) = slot.take() {
        c.Children()?.Remove(&p.sprite)?;
    }
    Ok(slot.as_mut())
}

impl Tile {
    fn new(l: &Links, key: &str, rel: f32, now: Instant) -> Result<Tile> {
        let (root, slide) = (l.g.comp.CreateContainerVisual()?, l.g.comp.CreateContainerVisual()?);
        root.Children()?.InsertAtTop(&slide)?;
        Ok(Tile { key: key.into(), root: Node::new(&root)?, root_c: root, slide: Node::new(&slide)?, slide_c: slide, run: (rel, rel, now), icon: None, grown: None, plate: None, marks: None, badge: None, badge_grown: None, labeled: None })
    }
}

/// What the pieces of one bar are painted from.
struct Paint<'a> {
    t: &'a Theme,
    m: &'a mut Model,
    dock: &'a [DockItem],
    s: f32,
}

impl Paint<'_> {
    fn part(&mut self, cv: &Canvas, icons: &mut IconCache, lay: &BarLayout, part: Part, hover: Option<Hit>) {
        self.m.part = Some(part);
        draw_bar(cv, self.t, self.m, icons, self.dock, lay, self.s, None, hover);
        self.m.part = None;
    }
    fn grown(&mut self, cv: &Canvas, icons: &mut IconCache, lay: &BarLayout, part: Part) {
        self.m.part = Some(part);
        draw_mag(cv, self.t, self.m, icons, self.dock, lay, self.s);
        self.m.part = None;
    }
}

impl Stage {
    fn new(dev: &'static Dev, b: &Bar) -> Result<Stage> {
        let g = gfx(dev)?;
        let (e, grow, total) = (g.comp.CreatePropertySet()?, g.comp.CreatePropertySet()?, g.comp.CreatePropertySet()?);
        let now = Instant::now();
        // it goes on from where it is (a bar made again in the middle of a slide)
        e.InsertScalar(h!("px"), b.mag_x)?;
        e.InsertScalar(h!("k"), ease_val(&b.mag, MAG_S).0)?;
        for (k, name) in [h!("f0"), h!("f1"), h!("f2")].into_iter().enumerate() {
            e.InsertScalar(name, ease_val(&b.fold[k], FOLD_S).0)?;
        }
        for name in [h!("lx"), h!("ly"), h!("lo")] {
            e.InsertScalar(name, 0.0)?;
        }
        total.InsertScalar(h!("x"), 0.0)?;
        total.InsertScalar(h!("b"), 0.0)?;
        let rest = |a: &(f32, f32, Instant), secs| Go(if ease_val(a, secs).1 { f32::NAN } else { a.1 }, a.2);
        Ok(Stage {
            l: Links { g, e, grow, total },
            win: vec![],
            shade: None,
            tiles: vec![],
            hover: None,
            hover_at: None,
            px: b.mag_x,
            light: None,
            k: rest(&b.mag, MAG_S),
            f: b.fold.map(|f| rest(&f, FOLD_S)),
            grow: vec![],
            total: Default::default(),
            end: now,
            loose: false,
        })
    }

    fn until(&mut self, t: Instant) {
        self.end = self.end.max(t);
        self.loose = true;
    }

    /// The magnifier's strength and the islands' slides go where the bar wants them now.
    fn command(&mut self, mag: (f32, f32, Instant), fold: [(f32, f32, Instant); 3], liquid: bool) -> Result<()> {
        let go = |last: &mut Go, a: (f32, f32, Instant), secs: f32, name: &HSTRING, l: &Links| -> Result<Option<Instant>> {
            if *last == Go(a.1, a.2) {
                return Ok(None);
            }
            *last = Go(a.1, a.2);
            // (liquid: it is at its place well before the time is over, and sways out; away it goes straight)
            if liquid && a.1 > 0.5 {
                l.sway(name, a.1, 6.0 / secs, 0.66)?;
                return Ok(Some(a.2 + std::time::Duration::from_secs_f32(secs * 1.6)));
            }
            l.go(name, a.1, secs - a.2.elapsed().as_secs_f32())?;
            Ok(Some(a.2 + std::time::Duration::from_secs_f32(secs)))
        };
        let mut ends = vec![go(&mut self.k, mag, MAG_S, h!("k"), &self.l)?];
        for (k, name) in [h!("f0"), h!("f1"), h!("f2")].into_iter().enumerate() {
            ends.push(go(&mut self.f[k], fold[k], FOLD_S, name, &self.l)?);
        }
        for t in ends.into_iter().flatten() {
            self.until(t);
        }
        Ok(())
    }

    /// Each tile's growth over the pointer's place and the magnifier's strength: `layout_bar`'s own rule (a cosine
    /// over MAG_SPAN tiles on each side), written for the compositor. False: this bar has no magnifier now.
    fn growth(&mut self, lay: &BarLayout, m: &Model, w: f32, hh: f32, s: f32) -> Result<bool> {
        let av = lay.edge[APPS].vertical();
        let mids: Vec<f32> = lay.hits.iter().filter(|(_, x)| matches!(x, Hit::Dock(_))).map(|(r, _)| if av { r.cy() } else { r.cx() }).collect();
        if !m.cfg.magnify || lay.overflow_start.is_some() || (m.cfg.never_combine && !av) || mids.is_empty() {
            return Ok(false);
        }
        let tile = lay.tile;
        let a = std::f32::consts::FRAC_PI_2 / (MAG_SPAN * tile);
        for (i, c) in mids.iter().enumerate() {
            let f = format!("(e.f1 > 0.999 ? 1 : 0) * e.k * {} * Square(Cos(Min(Abs(e.px - {}) * {:.8}, 1.5707963)))", num((MAG_MAX - 1.0) * tile), num(*c), a);
            if self.grow.get(i) == Some(&f) {
                continue;
            }
            let name = HSTRING::from(format!("g{i}"));
            if i >= self.grow.len() {
                self.l.grow.InsertScalar(&name, 0.0)?;
                self.grow.push(String::new());
            }
            self.l.run(&self.l.grow.cast()?, &name, &f)?;
            self.grow[i] = f;
        }
        let sum = sum_of(mids.len());
        // the island grows both ways, but never past the screen's ends
        let isl = lay.rest[APPS];
        let (a0, len, full) = if av { (isl.y, isl.h, hh) } else { (isl.x, isl.w, w) };
        let lo = (EDGE * s).min(a0);
        let before = if m.cfg.apps_left && (m.cfg.full || m.cfg.isl_pos[APPS].is_none()) { 0.0 } else { 0.5 };
        // (both in whole pixels, like `layout_bar`: Start, Search and the glass stay sharp under a pointer that rests)
        let b = format!("Round(Clamp({} - ({sum}) * {}, {}, Max({} - ({sum}), {}))) - {}", num(a0), num(before), num(lo), num(full - EDGE * s - len), num(lo), num(a0));
        let x = format!("Round({} + {sum}) - {}", num(len), num(len));
        for (n, (name, f)) in [(h!("x"), x), (h!("b"), b)].into_iter().enumerate() {
            if self.total[n] != f {
                self.l.run(&self.l.total.cast()?, name, &f)?;
                self.total[n] = f;
            }
        }
        Ok(true)
    }
}

/// The growth of the first `n` tiles together.
fn sum_of(n: usize) -> String {
    if n == 0 { "0".into() } else { (0..n).map(|i| format!("g.g{i}")).collect::<Vec<_>>().join(" + ") }
}

/// How far tile `i` moves along the island when the magnifier works.
fn shift_of(i: usize) -> String {
    if i == 0 { "t.b".into() } else { format!("(t.b + {})", sum_of(i)) }
}

/// A picture of a plate that may be longer than it is painted. Along a row the glass is the same everywhere between
/// its corners: only the ends and a few pixels between them are painted, whatever its length (a clock that gets wider,
/// a new app: nothing to paint). Standing upright its light runs from top to bottom, so it is painted whole.
#[allow(clippy::too_many_arguments)]
fn paint_plate(l: &Links, p: &mut Piece, cv: &Canvas, r: R, margin: f32, end: f32, down: bool, grows: Option<&str>, draw: &mut dyn FnMut(&Canvas, R)) -> Result<()> {
    let full = outer(r.inset(-margin, -margin));
    let end = (margin + end).ceil() + 1.0;
    let cut = if down { 0.0 } else { (full.w - 2.0 * end - 4.0).floor().max(0.0) };
    // painted from (0, 0): its place on the bar is no part of the picture
    let own = R::new(r.x - full.x, r.y - full.y, r.w - cut, r.h);
    p.paint(l, cv, R::new(0.0, 0.0, full.w - cut, full.h), &mut |cv| draw(cv, own))?;
    let more = grows.unwrap_or("");
    if cut == 0.0 && more.is_empty() {
        return p.plain(l);
    }
    let (w, h) = if down { (Ex::k(full.w), Ex::plus(full.h, more)) } else { (Ex::plus(full.w, more), Ex::k(full.h)) };
    p.stretch(l, down, end, &w, &h)
}

/// `along` moves it along the island (`down`: the island stands upright).
fn xy(x: f32, y: f32, along: &str, down: bool) -> (Ex, Ex) {
    if down { (Ex::k(x), Ex::plus(y, along)) } else { (Ex::plus(x, along), Ex::k(y)) }
}

impl App {
    /// Is bar `i` moved by the compositor (else it paints itself for every frame)?
    pub(super) fn staged(&self, i: usize) -> bool {
        static FORCE_OLD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        // tests: RTB_PAINT_MOTION=1 compares with the painting way
        let old = *FORCE_OLD.get_or_init(|| std::env::var_os("RTB_PAINT_MOTION").is_some());
        !old && HOST_GLASS.load(Ordering::SeqCst) && FAILS.load(Ordering::SeqCst) < 3 && self.bars.get(i).is_some_and(|b| !b.paints)
    }

    /// Bring bar `i` up to date: paint the pieces that changed, tell the compositor where everything goes.
    /// `lay`: where it is at this moment.
    pub(super) fn stage_bar(&mut self, i: usize, lay: BarLayout, moved: bool) {
        // a lost device takes the pictures with it, and nothing may be painted for a long time: ask
        let lost = unsafe { self.dev.d3d.GetDeviceRemovedReason() }.is_err();
        if lost {
            self.device_lost = true;
            self.bar_painted(i, lay, moved);
            return;
        }
        match self.stage_sync(i, &lay) {
            Ok(()) => {
                FAILS.store(0, Ordering::SeqCst);
                self.bar_painted(i, lay, moved);
            }
            Err(e) => {
                self.m.part = None;
                if unsafe { self.dev.d3d.GetDeviceRemovedReason() }.is_err() {
                    self.device_lost = true;
                    self.bar_painted(i, lay, moved);
                    return;
                }
                let n = FAILS.fetch_add(1, Ordering::SeqCst) + 1;
                taskbar::log(&format!("motion: the compositor's way failed ({}), {n} in a row; this bar paints itself", e.message()));
                self.bars[i].paints = true;
                self.stage_leave(i, true);
                self.paint_bar_now(i);
            }
        }
    }

    /// Bar `i` paints itself from now on: its windows go, if they were made for the compositor's way (`broken`: in
    /// any case), and the painting makes its own.
    pub(super) fn stage_leave(&mut self, i: usize, broken: bool) {
        let Some(b) = self.bars.get_mut(i) else { return };
        if b.stage.take().is_none() && !broken {
            return;
        }
        for w in b.shade.take().into_iter().chain(b.isl.drain(..)) {
            dnd::revoke(w.surf.hwnd);
            destroy_surface(w.surf);
        }
    }

    fn stage_sync(&mut self, i: usize, lay: &BarLayout) -> Result<()> {
        let now = Instant::now();
        let t = self.glass_theme(i);
        self.m.hover_glide = None;
        self.m.page_on = page_on(self.panel.as_ref(), self.menu_on, i);
        let App { bars, m, meas, dev, .. } = self;
        let b = &mut bars[i];
        let mut st = match b.stage.take() {
            Some(s) => s,
            None => Box::new(Stage::new(dev, b)?),
        };
        // (on an error the stage is dropped here: its pictures are of no use any more)
        let liquid = m.cfg.liquid && m.cfg.blur && !crate::model::CALM.load(Ordering::Relaxed);
        st.command(b.mag, b.fold, liquid)?;
        if st.px != b.mag_x {
            st.px = b.mag_x;
            st.l.e.InsertScalar(h!("px"), b.mag_x)?;
        }
        let (s, w, hh) = (b.mon.scale(), b.size.0 as f32, b.size.1 as f32);
        let blur = m.cfg.blur;
        let strength = crate::theme::blur_k(m.cfg.clear());

        // ---- where everything is with every island out, and with every island away
        let left_gone = m.cfg.left >= 2 && ease_val(&b.fold[LEFT], FOLD_S).0 <= FOLDED;
        let out = layout_bar(meas, m, &b.dock, w, hh, s, &Motion { mag: None, fold: [if left_gone { 0.0 } else { 1.0 }, 1.0, 1.0] });
        let slides = [LEFT, APPS, STATUS].map(|k| m.cfg.full || m.cfg.isl_pos[k].is_none() || m.cfg.auto_hide);
        let running = |k: usize| slides[k] && ease_val(&b.fold[k], FOLD_S).1;
        let is_away = |k: usize| slides[k] && !running(k) && b.fold[k].1 < FOLDED;
        let away = {
            let pop = m.lang_pop.take();
            let l = layout_bar(meas, m, &b.dock, w, hh, s, &Motion { mag: None, fold: [0.0; 3] });
            m.lang_pop = pop;
            l
        };
        let grows = st.growth(&out, m, w, hh, s)?;
        let pop = lay.lang_pop;
        let no_left = m.cfg.left >= 2;
        let has_handle = |k: usize| slides[k] && !(k == LEFT && no_left);

        // ---- the islands
        let rad = if out.flat { 0.0 } else { RAD * s };
        let fit = |r: R, rad: f32| rad.min(r.w / 2.0).min(r.h / 2.0);
        let mut shapes: Vec<Shape> = vec![];
        // what each window must hold: the island's whole way, and the room its icons grow into
        let mut rooms: Vec<R> = vec![];
        for k in [LEFT, APPS, STATUS] {
            let r = out.isl(k);
            if r.w <= 0.0 {
                continue;
            }
            let (dx, dy) = (out.far[k].0.round(), out.far[k].1.round());
            let mut way = out.on_screen(r);
            if slides[k] {
                way = both(way, out.on_screen(R::new(r.x + dx, r.y + dy, r.w, r.h)));
                if has_handle(k) {
                    way = both(way, out.on_screen(out.wall[k]));
                }
            }
            if liquid && slides[k] {
                // (it passes its place a little)
                way = out.on_screen(way.inset(-5.0 * s, -5.0 * s));
            }
            let popped = k == STATUS && pop;
            let from = (r.x.floor(), r.y.floor());
            let slide = if !slides[k] || popped {
                (Ex::k(0.0), Ex::k(0.0))
            } else {
                (Ex::plus(0.0, &format!("(e.f{k} < {FOLDED} ? {} : {} * (1 - e.f{k}))", num(NOWHERE), num(dx))), Ex::plus(0.0, &format!("{} * (1 - e.f{k})", num(dy))))
            };
            let r = if popped { lay.status_isl } else { r };
            let mut room = way;
            if k == APPS && m.cfg.magnify {
                // never past the screen's sides (the next monitor), whatever edge the island is at
                room = both(room, out.on_screen(out.mag_window(s)));
            }
            rooms.push(outer(room));
            shapes.push(Shape { who: Who::Isl(k), r, rad: fit(r, rad), grows: k == APPS && grows && !out.flat, slide, away: is_away(k) && !popped, rests: r, from, way: running(k).then_some(way) });
        }
        for (n, r) in out.acts.iter().enumerate() {
            // an activity goes along with the status island
            let to = away.acts.get(n).copied().filter(|_| slides[STATUS]).unwrap_or(*r);
            let at = lay.acts.get(n).copied().unwrap_or(*r);
            let slide = if pop {
                (Ex::k(at.x - r.x), Ex::k(at.y - r.y))
            } else if slides[STATUS] {
                (Ex::plus(0.0, &format!("{} * (1 - e.f2)", num(to.x - r.x))), Ex::plus(0.0, &format!("{} * (1 - e.f2)", num(to.y - r.y))))
            } else {
                (Ex::k(0.0), Ex::k(0.0))
            };
            let way = both(out.on_screen(*r), out.on_screen(to));
            rooms.push(outer(way));
            shapes.push(Shape { who: Who::Act(n), r: *r, rad: fit(*r, r.h / 2.0), grows: false, slide, away: false, rests: if is_away(STATUS) { to } else { *r }, from: (r.x.floor(), r.y.floor()), way: (running(STATUS) || pop).then_some(way) });
        }

        // ---- the windows: one per island. Only a new one changes the stacking order
        let show = if b.hidden_for_fullscreen { SWP_HIDEWINDOW } else { SWP_SHOWWINDOW };
        let mut restack = false;
        let fail = |what: &str| Error::new(windows::Win32::Foundation::E_FAIL, what);
        for (n, sh) in shapes.iter().enumerate() {
            match (n..st.win.len()).find(|&j| st.win[j].who == sh.who) {
                Some(j) => {
                    st.win[n..=j].rotate_right(1);
                    b.isl[n..=j].rotate_right(1);
                }
                None => {
                    let Some(hwnd) = create_window(BAR_CLASS, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, 0, 0, 1, 1) else { return Err(fail("no window")) };
                    let made = glass_surface(dev, hwnd, blur, true);
                    let Some(mut surf) = made else {
                        unsafe {
                            let _ = DestroyWindow(hwnd);
                        }
                        return Err(fail("no surface"));
                    };
                    // the pieces take the place of the window's one big picture
                    surf.swap = None;
                    unsafe { surf.cv.dc.SetTarget(None) };
                    let win = match surf.glass.as_ref().map(|g| Win::new(&st.l, sh.who, g)) {
                        Some(Ok(w)) => w,
                        x => {
                            destroy_surface(surf);
                            return Err(x.and_then(|r| r.err()).unwrap_or(fail("no backdrop visual")));
                        }
                    };
                    dnd::register(hwnd);
                    b.isl.insert(n, Island { surf, rect: R::default(), rgn: None });
                    st.win.insert(n, win);
                    restack = true;
                }
            }
        }
        while b.isl.len() > shapes.len() {
            st.win.pop();
            if let Some(x) = b.isl.pop() {
                dnd::revoke(x.surf.hwnd);
                destroy_surface(x.surf);
            }
        }
        let mag_live = grows && (b.mag.1 > 0.0 || ease_val(&b.mag, MAG_S).1) && !running(APPS) && b.fold[APPS].1 >= 1.0;
        for (n, sh) in shapes.iter().enumerate() {
            let (isl, room) = (&mut b.isl[n], rooms[n]);
            if isl.rect != room {
                isl.rect = room;
                unsafe {
                    let _ = SetWindowPos(isl.surf.hwnd, None, b.origin.0 + room.x as i32, b.origin.1 + room.y as i32, room.w as i32, room.h as i32, SWP_NOACTIVATE | SWP_NOZORDER | show);
                }
            }
            st.win[n].base.at(&st.l, sh.from.0 - room.x, sh.from.1 - room.y)?;
            // the part of the window that takes the pointer (and shows anything at all)
            let mut take = match (sh.way, sh.who) {
                (Some(way), _) => way,
                (None, Who::Isl(k)) if sh.away => out.on_screen(out.wall[k]),
                (None, Who::Isl(STATUS)) if pop => both(sh.r, out.on_screen(out.wall[STATUS])),
                (None, Who::Isl(APPS)) if mag_live => out.on_screen(out.mag_window(s)),
                _ => out.on_screen(sh.rests),
            };
            if sh.who == Who::Isl(STATUS) && pop {
                take = both(take, out.on_screen(out.wall[STATUS]));
            }
            let c = outer(take);
            let want = Some(((c.x - room.x) as i32, (c.y - room.y) as i32, (c.r() - room.x) as i32, (c.b() - room.y) as i32));
            if isl.rgn != Some(want) {
                isl.rgn = Some(want);
                if let Some((x0, y0, x1, y1)) = want {
                    unsafe {
                        // the system owns the region after this call, when it took it
                        let g = CreateRectRgn(x0, y0, x1, y1);
                        if SetWindowRgn(isl.surf.hwnd, Some(g), false) == 0 {
                            let _ = DeleteObject(g.into());
                        }
                    }
                }
            }
        }

        // ---- what is in them
        let mut glide = b.glide.take().is_some();
        let hover = b.hover;
        let dock = &b.dock;
        let mut pt = Paint { t: &t, m, dock, s };
        for (n, sh) in shapes.iter().enumerate() {
            let isl = &mut b.isl[n];
            let (cv, icons) = (&isl.surf.cv, &mut isl.surf.icons);
            let l = &st.l;
            let win = &mut st.win[n];
            win.body.place(l, &sh.slide.0, &sh.slide.1)?;
            let (fx, fy) = sh.from;
            // the glass and the blur behind it
            let down = match sh.who {
                Who::Isl(k) => out.edge[k].vertical(),
                Who::Act(_) => false,
            };
            let more = sh.grows.then_some("t.x");
            let start = if sh.grows { "t.b" } else { "" };
            let (x, y) = xy(sh.r.x - fx, sh.r.y - fy, start, down);
            let (gw, gh) = if down { (Ex::k(sh.r.w), Ex::plus(sh.r.h, more.unwrap_or(""))) } else { (Ex::plus(sh.r.w, more.unwrap_or("")), Ex::k(sh.r.h)) };
            win.blur(l, blur.then_some((&x, &y, &gw, &gh, sh.rad)), strength)?;
            // the light in it
            if win.gleam.as_ref().is_some_and(|g| !liquid || g.1 != t.dark)
                && let Some(g) = win.gleam.take()
            {
                win.body.v.cast::<ContainerVisual>()?.Children()?.Remove(&g.0.n.v)?;
            }
            if liquid && win.gleam.is_none() {
                let g = Gleam::new(l, t.dark, s)?;
                win.body.v.cast::<ContainerVisual>()?.Children()?.InsertAbove(&g.n.v, &win.glass.sprite)?;
                win.gleam = Some((g, t.dark));
            }
            if let Some((g, _)) = &mut win.gleam {
                g.place(l, &x, &y, &gw, &gh, sh.rad, (fx, fy))?;
            }
            if let Who::Act(a) = sh.who {
                win.glass.n.at(l, outer(sh.r).x - fx, outer(sh.r).y - fy)?;
                win.glass.paint(l, cv, outer(sh.r), &mut |cv| pt.part(cv, icons, &out, Part::Act(a), hover))?;
                win.glass.plain(l)?;
                let ring = pt.m.bar_focus.is_some_and(|(bi, x)| bi == i && x == Hit::Activity(a));
                if let Some(p) = win.top(l, "focus", ring)? {
                    let r = outer(sh.r);
                    p.paint(l, cv, r, &mut |cv| pt.part(cv, icons, &out, Part::Focus, None))?;
                    p.plain(l)?;
                    p.n.at(l, r.x - fx, r.y - fy)?;
                }
                continue;
            }
            let Who::Isl(k) = sh.who else { continue };
            let (t0, s0) = (pt.t, pt.s);
            paint_plate(l, &mut win.glass, cv, sh.r, 0.0, sh.rad, down, more, &mut |cv, r| bar_glass(cv, t0, &out, r, sh.rad, s0, None, blur))?;
            let g0 = outer(sh.r);
            let (x, y) = xy(g0.x - fx, g0.y - fy, start, down);
            win.glass.n.place(l, &x, &y)?;

            // the handle an island away leaves at its wall
            let hand = has_handle(k) && (b.fold[k].1 < 1.0 || running(k));
            if hand && win.items.iter().all(|p| p.0 != "handle") {
                let p = Piece::new(l)?;
                win.handle_c.Children()?.InsertAtTop(&p.sprite)?;
                win.items.push(("handle".into(), p));
            }
            if let Some((_, p)) = win.items.iter_mut().find(|p| p.0 == "handle") {
                let r = outer(out.on_screen(away.wall[k]));
                if hand {
                    p.paint(l, cv, r, &mut |cv| pt.part(cv, icons, &away, Part::Handle(k), None))?;
                    p.plain(l)?;
                }
                let x = if hand && !(k == STATUS && pop) { Ex::plus(0.0, &format!("(e.f{k} < {FOLDED} ? {} : {})", num(r.x - fx), num(NOWHERE))) } else { Ex::k(NOWHERE) };
                p.n.place(l, &x, &Ex::k(r.y - fy))?;
            }

            // the language pop shows the language alone, cut to its growing shape
            let popped = k == STATUS && pop;
            win.mid.at(l, if popped { NOWHERE } else { 0.0 }, 0.0)?;
            if let Some(p) = win.top(l, "pop", popped)? {
                let r = outer(sh.r);
                p.paint(l, cv, r, &mut |cv| pt.part(cv, icons, lay, Part::Item(Hit::Lang), hover))?;
                p.plain(l)?;
                p.n.at(l, r.x - fx, r.y - fy)?;
            }

            // the items: each a piece, a little wider than its cell (the lines between the cells are theirs)
            let mut live: Vec<String> = vec!["handle".into()];
            let mut parts: Vec<(Part, R, String)> = vec![];
            for (r, x) in &out.hits {
                if hit_island(x) != Some(k) || matches!(x, Hit::Dock(_)) {
                    continue;
                }
                let lead = grows && matches!(x, Hit::Start | Hit::Search);
                parts.push((Part::Item(*x), outer(r.inset(-5.0 * s, -5.0 * s)), if lead { "t.b".into() } else { String::new() }));
            }
            if k == APPS {
                let pinned = dock.iter().filter(|d| d.pinned).count();
                for (n, d) in [out.lead_divider_x, out.divider_x].into_iter().enumerate() {
                    let Some(d) = d else { continue };
                    let a = out.apps_isl;
                    let r = if down { R::new(a.x, d - 2.0, a.w, 4.0) } else { R::new(d - 2.0, a.y, 4.0, a.h) };
                    parts.push((Part::Line(n), outer(r), if !grows { String::new() } else if n == 0 { "t.b".into() } else { shift_of(pinned) }));
                }
            }
            for (part, r, along) in parts {
                let name = format!("{part:?}");
                let at = match win.items.iter().position(|p| p.0 == name) {
                    Some(a) => a,
                    None => {
                        let p = Piece::new(l)?;
                        win.mid_c.Children()?.InsertAtTop(&p.sprite)?;
                        win.items.push((name.clone(), p));
                        win.items.len() - 1
                    }
                };
                live.push(name);
                // (in the language pop the items are out of sight)
                if popped {
                    continue;
                }
                let p = &mut win.items[at].1;
                p.paint(l, cv, r, &mut |cv| pt.part(cv, icons, &out, part, hover))?;
                p.plain(l)?;
                let (x, y) = xy(r.x - fx, r.y - fy, &along, down);
                p.n.place(l, &x, &y)?;
            }
            for (_, p) in win.items.extract_if(.., |p| !live.contains(&p.0)) {
                win.mid_c.Children()?.Remove(&p.sprite)?;
            }

            // the keyboard's focus ring
            let ring = pt.m.bar_focus.is_some_and(|(bi, x)| bi == i && hit_island(&x) == Some(k));
            if let Some(p) = win.top(l, "focus", ring)? {
                let r = outer(sh.r);
                p.paint(l, cv, r, &mut |cv| pt.part(cv, icons, &out, Part::Focus, None))?;
                p.plain(l)?;
                p.n.at(l, r.x - fx, r.y - fy)?;
            }
            if k == APPS {
                let mag = b.mag.1 > 0.0 || ease_val(&b.mag, MAG_S).1;
                let end = sync_apps(&st.l, win, &mut st.tiles, &mut st.hover, &mut st.hover_at, &mut pt, cv, icons, Apps { from: sh.from, out: &out, lay, grows, down, mag, hover, glide: std::mem::take(&mut glide), now })?;
                if let Some(e) = end {
                    st.end = st.end.max(e);
                    st.loose = true;
                }
            }
        }

        // ---- the shadows
        let hidden = b.hidden_for_fullscreen;
        self.stage_shade(i, &mut st, &shapes, &out, &t, s, hidden, restack)?;
        let _ = st.l.g.comp.RequestCommitAsync();
        // everything at rest from `end` on: once more then, for the regions and the layout
        let left = st.end.saturating_duration_since(now).as_millis() as u32;
        if left == 0 {
            st.loose = false;
        } else {
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                SetTimer(Some(main), T_MOTION, left + 4, None);
            }
        }
        self.bars[i].stage = Some(st);
        Ok(())
    }

    /// The islands' shadows, in one window below them all: a picture per island that follows its shape. Every click
    /// goes through that window.
    #[allow(clippy::too_many_arguments)]
    fn stage_shade(&mut self, i: usize, st: &mut Stage, shapes: &[Shape], out: &BarLayout, t: &Theme, s: f32, hidden: bool, mut restack: bool) -> Result<()> {
        let dev = self.dev;
        let b = &mut self.bars[i];
        if hidden || shapes.iter().all(|x| x.away) {
            if let Some(sh) = b.shade.as_mut().filter(|x| x.rect != R::default()) {
                sh.rect = R::default();
                unsafe {
                    let _ = ShowWindow(sh.surf.hwnd, SW_HIDE);
                }
            }
            return Ok(());
        }
        if b.shade.is_none() || st.shade.is_none() {
            let fail = || Error::new(windows::Win32::Foundation::E_FAIL, "no shadow window");
            let hwnd = create_window(SHADE_CLASS, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, 0, 0, 1, 1).ok_or_else(fail)?;
            let Ok(cv) = Canvas::new(dev) else {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(fail());
            };
            // (kept by the bar from here on: an error below lets go of it with the rest)
            b.shade = Some(Island { surf: Surface { hwnd, cv, swap: None, icons: IconCache(HashMap::new()), glass: None }, rect: R::default(), rgn: None });
            let base = st.l.g.comp.CreateContainerVisual()?;
            let target = unsafe { st.l.g.comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
            target.SetRoot(&base)?;
            st.shade = Some(ShadeStage { target, base: Node::new(&base)?, base_c: base, parts: vec![] });
            restack = true;
        }
        let (Some(sh), Some(sg)) = (b.shade.as_mut(), st.shade.as_mut()) else { return Ok(()) };
        // its place: around the island windows, so it stays put whatever moves inside them
        let mg = (crate::ui::ISL_SHADOW * s).ceil();
        let around = b.isl.iter().fold(R::default(), |a, w| both(a, w.rect));
        // (it ends at the screen's sides and bottom; above, the full bar's shadow goes on past the bar's strip)
        let a = around.inset(-mg, -mg);
        let r = outer(R { y: a.y, h: a.b().min(out.bounds.1) - a.y, ..out.on_screen(a) });
        if r != sh.rect {
            // shown again after a full-screen app: back under the islands
            restack |= sh.rect == R::default();
            sh.rect = r;
            unsafe {
                let _ = SetWindowPos(sh.surf.hwnd, None, b.origin.0 + r.x as i32, b.origin.1 + r.y as i32, r.w as i32, r.h as i32, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
            }
        }
        sg.base.at(&st.l, -r.x, -r.y)?;
        for (_, _, p) in sg.parts.extract_if(.., |p| shapes.iter().all(|x| x.who != p.0)) {
            // (its own container goes with it)
            if let Ok(c) = p.sprite.Parent() {
                sg.base_c.Children()?.Remove(&c)?;
            }
        }
        for x in shapes {
            let at = match sg.parts.iter().position(|p| p.0 == x.who) {
                Some(a) => a,
                None => {
                    let c = st.l.g.comp.CreateContainerVisual()?;
                    let p = Piece::new(&st.l)?;
                    c.Children()?.InsertAtTop(&p.sprite)?;
                    sg.base_c.Children()?.InsertAtTop(&c)?;
                    sg.parts.push((x.who, Node::new(&c)?, p));
                    sg.parts.len() - 1
                }
            };
            let (_, body, p) = &mut sg.parts[at];
            body.place(&st.l, &x.slide.0, &x.slide.1)?;
            let down = matches!(x.who, Who::Isl(k) if out.edge[k].vertical());
            let layers = crate::ui::shades(&t.under_isl, s);
            paint_plate(&st.l, p, &sh.surf.cv, x.r, mg, x.rad + layers[1].0, down, x.grows.then_some("t.x"), &mut |cv, r| cv.soft_shadow(r, x.rad, mg, &layers))?;
            let g0 = outer(x.r.inset(-mg, -mg));
            let (px, py) = xy(g0.x, g0.y, if x.grows { "t.b" } else { "" }, down);
            p.n.place(&st.l, &px, &py)?;
        }
        // under every island: the shadow goes to the top, then each island above it again (only when a window is new)
        if restack {
            unsafe {
                for w in std::iter::once(sh.surf.hwnd).chain(b.isl.iter().map(|x| x.surf.hwnd)) {
                    let _ = SetWindowPos(w, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                }
            }
        }
        Ok(())
    }

    /// Where bar `i` is at this moment, without painting anything.
    /// Liquid Glass: the light goes to the pointer (None: it goes out).
    pub(super) fn stage_gleam(&mut self, i: usize, at: Option<(f32, f32)>) {
        if !self.m.cfg.liquid || !self.m.cfg.blur || crate::model::CALM.load(Ordering::Relaxed) {
            return;
        }
        let Some(st) = self.bars.get_mut(i).and_then(|b| b.stage.as_mut()) else { return };
        let was = st.light;
        if let (Some(a), Some(b)) = (was, at)
            && (a.0 - b.0).abs() + (a.1 - b.1).abs() < 2.0
        {
            return;
        }
        st.light = at;
        let l = &st.l;
        let _ = (|| -> Result<()> {
            match at {
                Some((x, y)) if was.is_some() => {
                    l.sway(h!("lx"), x, 26.0, 0.72)?;
                    l.sway(h!("ly"), y, 26.0, 0.72)
                }
                // it comes on where the pointer is
                Some((x, y)) => {
                    l.go(h!("lx"), x, 0.001)?;
                    l.go(h!("ly"), y, 0.001)?;
                    l.go(h!("lo"), 1.0, 0.18)
                }
                None if was.is_some() => l.go(h!("lo"), 0.0, 0.32),
                None => Ok(()),
            }
        })();
    }

    fn relayout(&mut self, i: usize) {
        let b = &mut self.bars[i];
        let mo = Motion { mag: if self.m.cfg.magnify { Some((b.mag_x, ease_val(&b.mag, MAG_S).0)) } else { None }, fold: b.fold.map(|f| ease_val(&f, FOLD_S).0) };
        b.lay = layout_bar(&self.meas, &self.m, &b.dock, b.size.0 as f32, b.size.1 as f32, b.mon.scale(), &mo);
    }

    /// Something of these bars moves without us: the layout for clicks and hover catches up.
    pub(super) fn stage_catch_up(&mut self) {
        for i in 0..self.bars.len() {
            if self.bars[i].stage.as_ref().is_some_and(|s| s.loose) {
                self.relayout(i);
            }
        }
    }

    /// The pointer moved along the magnified apps island: one number goes to the compositor. False: the bar paints
    /// itself.
    pub(super) fn stage_follow(&mut self, i: usize) -> bool {
        let t0 = Instant::now();
        let b = &mut self.bars[i];
        let x = b.mag_x;
        let Some(st) = b.stage.as_mut() else { return false };
        if st.px != x {
            st.px = x;
            if st.l.e.InsertScalar(h!("px"), x).is_err() {
                return false;
            }
            let _ = st.l.g.comp.RequestCommitAsync();
            self.relayout(i);
        }
        if tracing().is_some() {
            trace("follow", t0);
        }
        true
    }

    /// The motion timer: what has come to rest is brought up to date once.
    pub(super) fn stage_settle(&mut self) {
        let now = Instant::now();
        let mut left = None::<u32>;
        for i in 0..self.bars.len() {
            let Some(st) = self.bars[i].stage.as_ref().filter(|s| s.loose) else { continue };
            if st.end > now {
                let ms = (st.end - now).as_millis() as u32 + 4;
                left = Some(left.map_or(ms, |l| l.min(ms)));
            } else {
                self.paint_bar(i);
            }
        }
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            match left {
                Some(ms) => {
                    SetTimer(Some(main), T_MOTION, ms, None);
                }
                None if self.bars.iter().all(|b| b.stage.as_ref().is_none_or(|s| !s.loose)) => {
                    let _ = KillTimer(Some(main), T_MOTION);
                }
                None => {}
            }
        }
    }
}

struct Apps<'a> {
    from: (f32, f32),
    /// the island out and at rest / as it is now
    out: &'a BarLayout,
    lay: &'a BarLayout,
    grows: bool,
    down: bool,
    /// the magnifier works: tiles take new places at once
    mag: bool,
    hover: Option<Hit>,
    glide: bool,
    now: Instant,
}

/// The apps island's tiles, the hover plate under them, a carried app above them. Returns when the last motion begun
/// here ends.
#[allow(clippy::too_many_arguments)]
fn sync_apps(l: &Links, win: &mut Win, tiles: &mut Vec<Tile>, plate: &mut Option<(Piece, bool)>, plate_at: &mut Option<(f32, f32)>, pt: &mut Paint, cv: &Canvas, icons: &mut IconCache, a: Apps) -> Result<Option<Instant>> {
    let Apps { from: (fx, fy), out, lay, grows, down, mag, hover, glide, now } = a;
    let s = pt.s;
    let edge = out.edge[APPS];
    let dock = pt.dock;
    let mut end = None::<Instant>;
    let mut later = |t: Instant| end = Some(end.map_or(t, |e: Instant| e.max(t)));
    let calm = crate::model::CALM.load(Ordering::Relaxed);
    let secs = |t: f32| if calm { 0.0 } else { t * ANIM };
    let start = if down { out.rest[APPS].y } else { out.rest[APPS].x };
    let icon_px = out.icon().round();
    let carried = pt.m.ddrag.clone();
    let is_carried = |d: &DockItem| carried.as_ref().is_some_and(|c| d.app_id.as_deref() == Some(c.0.as_str()) || (!d.pinned && d.key == c.0));
    let mut live: Vec<String> = vec![];
    // the plate under the pointer: (tile rectangle, how it moves, how it grows, it may show)
    let mut under: Option<(R, String, String, bool)> = None;
    let first = tiles.is_empty();
    for (r, x) in &out.hits {
        let Hit::Dock(i) = *x else { continue };
        let Some(d) = dock.get(i) else { continue };
        let mut key = d.key.clone();
        while live.contains(&key) {
            key.push('+');
        }
        live.push(key.clone());
        let rel = if down { r.y } else { r.x } - start;
        let at = match tiles.iter().position(|t| t.key == key) {
            Some(n) => n,
            None => {
                let t = Tile::new(l, &key, rel, now)?;
                win.tiles_c.Children()?.InsertAtTop(&t.root_c)?;
                tiles.push(t);
                tiles.len() - 1
            }
        };
        let tile = &mut tiles[at];
        // everything of the tile in its own coordinates, whole pixels from its corner
        let o = (r.x.floor(), r.y.floor());
        let (shift, g) = if grows { (shift_of(i), format!("g.g{i}")) } else { (String::new(), String::new()) };
        let half = if grows { format!("{g} * 0.5") } else { String::new() };
        // a picture that is shown 1:1 lies on whole pixels, also in a tile that does not
        let whole = if grows { format!("Round({shift} + {half}) - {shift}") } else { String::new() };
        let gone = is_carried(d);
        let (x, y) = xy(if gone { NOWHERE } else { o.0 - fx }, o.1 - fy, &shift, down);
        tile.root.place(l, &x, &y)?;
        // it slides to a new place (a drag, a window that opened or closed), counted from the island's start: an
        // island that moves takes its tiles along at once
        if (tile.run.1 - rel).abs() > 1e-4 {
            let dur = secs(0.16);
            let was = ease_val(&tile.run, dur.max(0.001)).0;
            if mag || dur <= 0.0 || first {
                tile.run = (rel, rel, now);
                tile.slide.at(l, 0.0, 0.0)?;
            } else {
                tile.run = (was, rel, now);
                let from = if down { (0.0, was - rel) } else { (was - rel, 0.0) };
                tile.slide.glide(l, Some(from), 0.0, 0.0, dur)?;
                later(now + std::time::Duration::from_secs_f32(dur));
            }
        }
        let c = &tile.slide_c;
        // a labeled window tile ("never combine") is one picture; it has no magnifier
        let labeled = !down && pt.m.cfg.never_combine && !d.windows.is_empty() && r.w > out.tile * 1.35;
        if let Some(p) = keep(l, c, &mut tile.labeled, labeled, true)? {
            let pr = outer(r.inset(-6.0 * s, -6.0 * s));
            p.paint(l, cv, pr, &mut |cv| pt.part(cv, icons, out, Part::Labeled(i), hover))?;
            p.plain(l)?;
            p.n.at(l, pr.x - o.0, pr.y - o.1)?;
        }
        let badge = !labeled && pt.m.dock_badge(d).is_some();
        // the plate is as wide as the tile
        let full = !labeled && (d.active || d.attention || badge || pt.m.dnd_hover_dock == Some((pt.m.bar_i, i)));
        if let Some(p) = keep(l, c, &mut tile.plate, full, false)? {
            let pr = outer(*r);
            p.paint(l, cv, pr, &mut |cv| pt.part(cv, icons, out, Part::Plate(i), None))?;
            if grows {
                let (w, h) = xy(pr.w, pr.h, &g, down);
                p.stretch(l, down, (13.0 * s).ceil() + 2.0, &w, &h)?;
            } else {
                p.plain(l)?;
            }
            p.n.at(l, pr.x - o.0, pr.y - o.1)?;
        }
        // the open marks and a folder's name stay as big as they are, in the tile's middle
        if let Some(p) = keep(l, c, &mut tile.marks, !labeled && (!d.windows.is_empty() || d.folder), true)? {
            let pr = outer(r.inset(-6.0 * s, -6.0 * s));
            p.paint(l, cv, pr, &mut |cv| pt.part(cv, icons, out, Part::Marks(i), None))?;
            p.plain(l)?;
            let (x, y) = xy(pr.x - o.0, pr.y - o.1, &half, down);
            p.n.place(l, &x, &y)?;
        }
        // the icon with its shadow: its own 1:1 picture, and the sharp big one the magnifier shows smaller
        let rest = icon_rect(*r, edge, icon_px, s);
        let ir = if d.folder { folder_icon(rest, s) } else { rest };
        // grown by less than half a pixel it is still the small one
        let small = grows.then(|| format!("{g} < {}", num(0.5 * out.tile / icon_px)));
        let grown = grows.then(|| format!("{g} >= {}", num(0.5 * out.tile / icon_px)));
        let pad = (8.0 * s).ceil();
        if let Some(p) = keep(l, c, &mut tile.icon, !labeled, true)? {
            let pr = outer(ir.inset(-pad, -pad));
            p.paint(l, cv, pr, &mut |cv| pt.part(cv, icons, out, Part::Icon(i), None))?;
            p.plain(l)?;
            let (x, y) = xy(pr.x - o.0, pr.y - o.1, &whole, down);
            p.n.place(l, &x, &y)?;
            p.n.shown(l, small.clone())?;
        }
        // the tile alone at its greatest, for the big pictures
        let big = BarLayout { hits: vec![(*r, Hit::Dock(i))], mag: vec![MAG_MAX; i + 1], mag_on: true, tile: out.tile, icon_k: out.icon_k, edge: out.edge, ..Default::default() };
        let size = (icon_px * MAG_MAX).round() * if d.folder { 0.78 } else { 1.0 };
        let size = size.round();
        let (ox, oy) = edge.out();
        let bir = R::new((ir.cx() + ox * (size - ir.w) / 2.0 - size / 2.0).round(), (ir.cy() + oy * (size - ir.h) / 2.0 - size / 2.0).round(), size, size);
        // how big the icon is now, as a part of its rest size
        let sc = format!("(1 + {g} / {})", num(out.tile));
        if let Some(p) = keep(l, c, &mut tile.grown, !labeled && grows, true)? {
            let big_pad = (pad * MAG_MAX).ceil();
            let pr = outer(bir.inset(-big_pad, -big_pad));
            p.paint(l, cv, pr, &mut |cv| pt.grown(cv, icons, &big, Part::Icon(i)))?;
            p.plain(l)?;
            // the middle of its side at the island's wall stays where it is
            let hold = (bir.cx() - ox * bir.w / 2.0, bir.cy() - oy * bir.h / 2.0);
            let want = (ir.cx() - ox * ir.w / 2.0, ir.cy() - oy * ir.h / 2.0);
            let (x, y) = xy(pr.x - o.0 + want.0 - hold.0, pr.y - o.1 + want.1 - hold.1, &half, down);
            p.n.scaled(l, hold.0 - pr.x, hold.1 - pr.y, &format!("({} * {sc})", num(ir.w / bir.w)))?;
            p.n.place(l, &x, &y)?;
            p.n.shown(l, grown.clone())?;
        }
        // an app's badge sits at the icon's lower right corner and grows less than the icon
        let room = |ir: R| outer(R::new(ir.x - 14.0 * s, ir.y - 2.0 * s, ir.w + 26.0 * s, ir.h + 10.0 * s));
        if let Some(p) = keep(l, c, &mut tile.badge, badge, true)? {
            let pr = room(ir);
            p.paint(l, cv, pr, &mut |cv| pt.part(cv, icons, out, Part::Badge(i), None))?;
            p.plain(l)?;
            let (x, y) = xy(pr.x - o.0, pr.y - o.1, &whole, down);
            p.n.place(l, &x, &y)?;
            p.n.shown(l, small)?;
        }
        if let Some(p) = keep(l, c, &mut tile.badge_grown, badge && grows, true)? {
            let pr = room(bir);
            p.paint(l, cv, pr, &mut |cv| pt.grown(cv, icons, &big, Part::Badge(i)))?;
            p.plain(l)?;
            // the corner's way: the icon's middle leaves the wall by half of what it grows, the corner goes ahead
            let more = format!("{} * {g}", num(ir.w / out.tile));
            let way = |out_of_wall: f32, along: bool| format!("({more}) * {}{}", num(out_of_wall / 2.0 + 0.5), if along { format!(" + {half}") } else { String::new() });
            p.n.scaled(l, bir.r() - pr.x, bir.b() - pr.y, &format!("(Min({sc}, 1.3) / 1.3)"))?;
            p.n.place(l, &Ex::plus(pr.x - o.0 + ir.r() - bir.r(), &way(ox, !down)), &Ex::plus(pr.y - o.1 + ir.b() - bir.b(), &way(oy, down)))?;
            p.n.shown(l, grown)?;
        }
        if hover == Some(Hit::Dock(i)) && !labeled && !gone {
            under = Some((*r, shift, g, !d.active));
        }
    }
    for t in tiles.extract_if(.., |t| !live.contains(&t.key)) {
        win.tiles_c.Children()?.Remove(&t.root_c)?;
    }

    // the hover plate: it glides from tile to tile; with the magnifier it is where the tile is
    if plate.is_none() && under.is_some() {
        let p = Piece::new(l)?;
        // under the items and the tiles, on the glass
        win.mid.v.Parent()?.Children()?.InsertAbove(&p.sprite, &win.glass.sprite)?;
        *plate = Some((p, true));
    }
    if let Some((p, on)) = plate.as_mut() {
        let mut show = false;
        if let Some((r, shift, g, free)) = under {
            let pr = outer(r);
            let hc = pt.t.hover;
            p.paint(l, cv, R::new(0.0, 0.0, pr.w, pr.h), &mut |cv| cv.fill_round(R::new(r.x - pr.x, r.y - pr.y, r.w, r.h), 13.0 * s, hc))?;
            let (w, h) = xy(pr.w, pr.h, &g, down);
            p.stretch(l, down, (13.0 * s).ceil() + 2.0, &w, &h)?;
            let dur = secs(0.12);
            if glide && *on && dur > 0.0 && shift.is_empty() {
                let to = (pr.x - fx, pr.y - fy);
                match *plate_at {
                    Some(was) if pt.t.liquid && was != to => p.n.flow(l, was, to.0, to.1, pr.w, pr.h, dur * 3.4)?,
                    Some(was) if was == to => {}
                    _ => p.n.glide(l, None, to.0, to.1, dur)?,
                }
                let dur = if pt.t.liquid { dur * 3.4 } else { dur };
                *plate_at = Some(to);
                p.sprite.SetIsVisible(true)?;
                later(now + std::time::Duration::from_secs_f32(dur));
                show = true;
                GLIDES.with(|x| x.set(Some(now + std::time::Duration::from_secs_f32(dur))));
            } else {
                let (x, y) = xy(pr.x - fx, pr.y - fy, &shift, down);
                p.n.place(l, &x, &y)?;
                *plate_at = Some((pr.x - fx, pr.y - fy));
                // an app in front has its own plate: the glide ends under it
                show = free || GLIDES.with(|x| x.get()).is_some_and(|t| t > now);
            }
        }
        if *on != show {
            *on = show;
            p.sprite.SetIsVisible(show)?;
        }
    }

    // the app carried along the bar, at the pointer
    let hold = carried.as_ref().filter(|c| c.1.is_finite()).and_then(|(id, px, _)| {
        let (r, _) = lay.hits.iter().find(|(_, x)| matches!(x, Hit::Dock(i) if dock.get(*i).is_some_and(|d| d.app_id.as_deref() == Some(id.as_str()) || (!d.pinned && d.key == *id))))?;
        let (isl, (ox, oy)) = (lay.apps_isl, edge.out());
        Some(if down {
            R::new(r.x + ox * 2.0 * s, within(*px, isl.y + r.h / 2.0, isl.b() - r.h / 2.0) - r.h / 2.0, r.w, r.h)
        } else {
            R::new(within(*px, isl.x + r.w / 2.0, isl.r() - r.w / 2.0) - r.w / 2.0, r.y + oy * 2.0 * s, r.w, r.h)
        })
    });
    if let Some(p) = win.top(l, "carry", hold.is_some())?
        && let Some(r) = hold
    {
        let pr = outer(r.inset(-8.0 * s, -8.0 * s));
        p.paint(l, cv, pr, &mut |cv| pt.part(cv, icons, lay, Part::Carry, None))?;
        p.plain(l)?;
        p.n.at(l, pr.x - fx, pr.y - fy)?;
    }
    // the mark where an app over the bar lands
    let mark = pt.m.dock_drop;
    let shown = win.tops.iter().any(|p| p.0 == "drop");
    if let Some(p) = win.top(l, "drop", mark.is_some())?
        && let Some(x) = mark
    {
        let isl = out.apps_isl;
        let r = outer(if down { R::new(isl.x, x - 4.0 * s, isl.w, 8.0 * s) } else { R::new(x - 4.0 * s, isl.y, 8.0 * s, isl.h) });
        p.paint(l, cv, r, &mut |cv| pt.part(cv, icons, out, Part::Drop, None))?;
        p.plain(l)?;
        let dur = secs(0.12);
        if shown && dur > 0.0 {
            p.n.glide(l, None, r.x - fx, r.y - fy, dur)?;
        } else {
            p.n.at(l, r.x - fx, r.y - fy)?;
        }
    }
    Ok(end)
}

thread_local! {
    /// the hover plate glides until then
    static GLIDES: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    /// A piece is painted when what it shows changes, not when it moves, and the compositor takes every formula.
    #[test]
    fn a_piece_that_moves_is_not_painted_again() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let dev: &'static Dev = Box::leak(Box::new(Dev::new().expect("graphics device")));
        let g = gfx(dev).expect("compositor (Windows 11)");
        let set = || g.comp.CreatePropertySet().unwrap();
        let l = Links { g: g.clone(), e: set(), grow: set(), total: set() };
        for n in ["px", "k", "f0", "f1", "f2"] {
            l.e.InsertScalar(&HSTRING::from(n), 0.0).unwrap();
        }
        l.total.InsertScalar(h!("x"), 0.0).unwrap();
        l.total.InsertScalar(h!("b"), 0.0).unwrap();
        let cv = Canvas::new(dev).unwrap();
        let mut p = Piece::new(&l).unwrap();
        let mut last = p.rec.as_ref().map(|r| r.sum);
        let mut paint = |x: f32, text: &str, c: C| {
            p.paint(&l, &cv, R::new(x, 10.0, 60.0, 30.0), &mut |cv| {
                cv.fill_round(R::new(x + 2.0, 12.0, 40.0, 20.0), 6.0, c);
                cv.text(text, R::new(x + 2.0, 12.0, 40.0, 20.0), 12.0, 500, Align::Center, c);
            })
            .unwrap();
            let new = p.rec.as_ref().map(|r| r.sum) != last;
            last = p.rec.as_ref().map(|r| r.sum);
            new
        };
        let (red, blue) = (C(1.0, 0.0, 0.0, 1.0), C(0.0, 0.0, 1.0, 1.0));
        assert!(paint(100.0, "a", red));
        assert!(!paint(340.0, "a", red), "it only moved");
        assert!(paint(340.0, "b", red));
        assert!(paint(340.0, "b", blue));
        // every kind of formula, and the way back to a plain place
        let mut st = Stage { l, win: vec![], shade: None, tiles: vec![], hover: None, hover_at: None, light: None, px: 0.0, k: Go(0.0, Instant::now()), f: [Go(1.0, Instant::now()); 3], grow: vec![], total: Default::default(), end: Instant::now(), loose: false };
        let tile = |n: usize| (R::new(100.0 + 44.0 * n as f32, 5.0, 44.0, 44.0), Hit::Dock(n));
        let mut lay = BarLayout { hits: (0..5).map(tile).collect(), tile: 44.0, ..Default::default() };
        lay.rest[APPS] = R::new(50.0, 0.0, 300.0, 54.0);
        let mut m = Model::new(Config::default());
        m.cfg.magnify = true;
        assert!(st.growth(&lay, &m, 1920.0, 1080.0, 1.0).expect("the growth formulas"));
        p.stretch(&st.l, false, 10.0, &Ex::plus(60.0, "t.x"), &Ex::k(30.0)).expect("a size that grows");
        p.n.place(&st.l, &Ex::plus(3.0, &shift_of(3)), &Ex::plus(0.0, "(e.f1 < 0.04 ? (-20000.0) : 64.0 * (1 - e.f1))")).expect("a place that moves");
        p.n.scaled(&st.l, 5.0, 5.0, "(0.6 * (1 + g.g1 / 44.0))").expect("a scale");
        p.n.shown(&st.l, Some("g.g1 < 0.7".into())).expect("shown or not");
        p.n.glide(&st.l, None, 5.0, 5.0, 0.1).expect("a glide");
        p.n.at(&st.l, 5.0, 6.0).expect("a plain place again");
        m.cfg.magnify = false;
        assert!(!st.growth(&lay, &m, 1920.0, 1080.0, 1.0).unwrap(), "no magnifier, no growth");
    }
}
