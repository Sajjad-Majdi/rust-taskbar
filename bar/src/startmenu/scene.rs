//! The pieces the menu is built of, all of them visuals of Windows' compositor: things that move (`Node`), colours that
//! change (`Ink`), pictures that are painted only when their content is new (`Pic`), rounded shapes that stay sharp at
//! every size (`Shape`) and lists that scroll with soft ends (`Scroll`).
//!
//! Every motion is handed to the compositor and never painted. What it does there is worked out here too (`Num`), so
//! that a motion that is changed half way goes on from its place and with its speed.
use super::effect;
use crate::gfx::{C, Canvas, Dev};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Foundation::{IReference, PropertyValue, Size, TimeSpan};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::Effects::{IGraphicsEffectSource};
use windows::UI::Composition::*;
use windows::Win32::Foundation::{POINT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::System::WinRT::Composition::{ICompositionDrawingSurfaceInterop, ICompositorInterop};
use windows::core::{HSTRING, Interface, Result, h};
use windows_numerics::{Vector2, Vector3};

// ---------------------------------------------------------------------------------------------------------------
// how something moves

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    Now,
    /// milliseconds, the curve (as in CSS), a wait before
    Bez(f32, [f32; 4], f32),
    /// angular frequency (rad/s), damping ratio
    Spring(f32, f32),
}

pub const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.0];

/// CSS `transition: .. <ms> cubic-bezier(..)`
pub const fn bez(ms: f32, a: f32, b: f32, c: f32, d: f32) -> How {
    How::Bez(ms, [a, b, c, d], 0.0)
}
/// CSS `transition: .. <ms>` (its own curve, "ease")
pub const fn ease(ms: f32) -> How {
    How::Bez(ms, EASE, 0.0)
}
impl How {
    pub fn after(self, wait: f32) -> How {
        match self {
            How::Bez(ms, c, _) => How::Bez(ms, c, wait),
            x => x,
        }
    }
    /// The same motion of something that is a little liquid: a curve that passes its end becomes a spring that comes back
    /// more than once, the further it passed the softer.
    pub fn liquid(self) -> How {
        match self {
            How::Bez(ms, c, d) if d <= 0.0 && c[1].max(c[3]) > 1.001 => How::Spring(6400.0 / ms.max(120.0), if c[1].max(c[3]) > 1.3 { 0.42 } else { 0.62 }),
            x => x,
        }
    }
    /// All of it is over after this (seconds).
    pub fn secs(self) -> f32 {
        match self {
            How::Now => 0.0,
            How::Bez(ms, _, d) => (ms + d) / 1000.0,
            How::Spring(w, z) => 7.0 / (w * z.min(1.0)),
        }
    }
}

/// y of the curve at `x`.
fn curve(c: [f32; 4], x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let f = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..22 {
        let m = (lo + hi) / 2.0;
        if f(c[0], c[2], m) < x { lo = m } else { hi = m }
    }
    f(c[1], c[3], (lo + hi) / 2.0)
}

/// A spring's place and speed `t` seconds after it left `x` with speed `v` for 0.
fn spring(w: f32, z: f32, x: f32, v: f32, t: f32) -> (f32, f32) {
    if z >= 0.999 {
        let (c, e) = (v + w * x, (-w * t).exp());
        return ((x + c * t) * e, (c - w * (x + c * t)) * e);
    }
    let wd = w * (1.0 - z * z).sqrt();
    let (e, b) = ((-z * w * t).exp(), (v + z * w * x) / wd);
    let (s, c) = (wd * t).sin_cos();
    let p = e * (x * c + b * s);
    (p, -z * w * p + e * wd * (b * c - x * s))
}

/// One number that the compositor moves, followed here.
#[derive(Clone, Copy, Debug)]
pub struct Num {
    pub to: f32,
    from: f32,
    v0: f32,
    start: Option<Instant>,
    how: How,
    /// an animation has held it: a plain value set from now on could get lost
    ran: bool,
    /// it was put somewhere at once, by such an animation
    set: Option<Instant>,
}

impl Num {
    pub fn new(v: f32) -> Num {
        Num { to: v, from: v, v0: 0.0, start: None, how: How::Now, ran: false, set: None }
    }
    pub fn at(&self, now: Instant) -> (f32, f32) {
        let Some(s) = self.start else { return (self.to, 0.0) };
        let t = now.saturating_duration_since(s).as_secs_f32();
        if t >= self.how.secs() {
            return (self.to, 0.0);
        }
        match self.how {
            How::Now => (self.to, 0.0),
            How::Bez(ms, c, d) => {
                let (d, ms) = (d / 1000.0, ms.max(1.0) / 1000.0);
                let f = |t: f32| self.from + (self.to - self.from) * curve(c, (t - d) / ms);
                (f(t), if t <= d { 0.0 } else { (f(t + 0.002) - f(t - 0.002)) / 0.004 })
            }
            How::Spring(w, z) => {
                let (p, v) = spring(w, z, self.from - self.to, self.v0, t);
                (self.to + p, v)
            }
        }
    }
    pub fn now(&self) -> f32 {
        self.at(Instant::now()).0
    }
    pub fn moving(&self) -> bool {
        self.start.is_some_and(|s| s.elapsed().as_secs_f32() < self.how.secs())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the kit

/// What was painted (tests): pictures, pixels.
pub static PAINTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static PIXELS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub type Job = Box<dyn FnOnce()>;

pub struct Kit {
    pub dev: &'static Dev,
    pub comp: Compositor,
    surfaces: CompositionGraphicsDevice,
    pub cv: Canvas<'static>,
    curves: RefCell<HashMap<[u32; 4], CubicBezierEasingFunction>>,
    /// false: everything arrives at once (Windows' animations are off, or nobody sees the menu)
    pub motion: Cell<bool>,
    /// Liquid Glass: what used to pass its place on a curve does it on a soft spring
    pub liquid: Cell<bool>,
    /// a picture could not be painted: the graphics device is gone
    pub lost: Cell<bool>,
    /// one byte per pixel for pictures of one colour
    thin: Cell<bool>,
    jobs: RefCell<Vec<(Instant, Job)>>,
}

pub fn span(secs: f32) -> TimeSpan {
    TimeSpan { Duration: (secs.max(0.0005) as f64 * 1e7) as i64 }
}
fn single(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}
pub fn color(c: C) -> windows::UI::Color {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    windows::UI::Color { A: q(c.3), R: q(c.0), G: q(c.1), B: q(c.2) }
}
pub fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
pub fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

impl Kit {
    pub fn new(dev: &'static Dev) -> Result<Rc<Kit>> {
        let comp = crate::gfx::compositor()?;
        let surfaces = unsafe { comp.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&dev.d3d)? };
        Ok(Rc::new(Kit { dev, comp, surfaces, cv: Canvas::new(dev)?, curves: RefCell::default(), motion: Cell::new(false), liquid: Cell::new(false), lost: Cell::new(false), thin: Cell::new(true), jobs: RefCell::default() }))
    }

    fn easing(&self, c: [f32; 4]) -> Result<CubicBezierEasingFunction> {
        let key = c.map(f32::to_bits);
        if let Some(e) = self.curves.borrow().get(&key) {
            return Ok(e.clone());
        }
        let e = self.comp.CreateCubicBezierEasingFunction(v2(c[0], c[1]), v2(c[2], c[3]))?;
        self.curves.borrow_mut().insert(key, e.clone());
        Ok(e)
    }

    /// Do this in `secs` (the window's one timer runs it).
    pub fn later(&self, secs: f32, f: impl FnOnce() + 'static) {
        self.jobs.borrow_mut().push((Instant::now() + Duration::from_secs_f32(secs), Box::new(f)));
    }
    /// The jobs that are due, and when the next one is.
    pub fn due(&self) -> (Vec<Job>, Option<Instant>) {
        let now = Instant::now();
        let mut q = self.jobs.borrow_mut();
        let mut out = vec![];
        let mut i = 0;
        while i < q.len() {
            if q[i].0 <= now { out.push(q.remove(i).1) } else { i += 1 }
        }
        (out, q.iter().map(|j| j.0).min())
    }
    pub fn next_job(&self) -> Option<Instant> {
        self.jobs.borrow().iter().map(|j| j.0).min()
    }

    /// Move one number of `o` (`names`: the properties it stands for) to `to`; `from`: not from where it is.
    pub fn go(&self, o: &CompositionObject, names: &[&HSTRING], n: &mut Num, from: Option<f32>, to: f32, how: How) -> Result<()> {
        let now = Instant::now();
        let (at, speed) = n.at(now);
        // put there only just now: the compositor may not have it yet, so it is told where to start
        let from = from.or_else(|| n.set.is_some_and(|s| s.elapsed() < Duration::from_millis(60)).then_some(at));
        let (at, speed) = from.map(|f| (f, 0.0)).unwrap_or((at, speed));
        let how = if !self.motion.get() || (at - to).abs() < 1e-4 && speed.abs() < 1e-2 { How::Now } else { how };
        let how = if self.liquid.get() { how.liquid() } else { how };
        // changed half way: no curve knows where it came from, a spring takes the speed along
        let how = match how {
            How::Bez(ms, _, d) if d <= 0.0 && speed.abs() * 0.02 > (at - to).abs() * 0.02 + 1e-3 && n.moving() => How::Spring(6200.0 / ms.max(80.0), 0.86),
            h => h,
        };
        *n = Num { to, from: at, v0: speed, start: (how != How::Now).then_some(now), how, ran: true, set: (how == How::Now).then_some(now) };
        match how {
            How::Now => {
                // (a value set after an animation can get lost, a very short animation cannot)
                let a = self.comp.CreateScalarKeyFrameAnimation()?;
                a.InsertKeyFrame(0.0, to)?;
                a.InsertKeyFrame(1.0, to)?;
                a.SetDuration(span(0.001))?;
                names.iter().try_for_each(|p| o.StartAnimation(p, &a))
            }
            How::Bez(ms, c, d) => {
                let a = self.comp.CreateScalarKeyFrameAnimation()?;
                if let Some(f) = from {
                    a.InsertKeyFrame(0.0, f)?;
                }
                a.InsertKeyFrameWithEasingFunction(1.0, to, &self.easing(c)?)?;
                a.SetDuration(span(ms / 1000.0))?;
                if d > 0.0 {
                    a.SetDelayTime(span(d / 1000.0))?;
                    if from.is_some() {
                        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
                    }
                }
                names.iter().try_for_each(|p| o.StartAnimation(p, &a))
            }
            How::Spring(w, z) => {
                let a = self.comp.CreateSpringScalarAnimation()?;
                a.SetDampingRatio(z)?;
                // (Windows calls the inverse of the angular frequency the period)
                a.SetPeriod(span(1.0 / w))?;
                if let Some(f) = from {
                    a.SetInitialValue(&single(f)?)?;
                }
                a.SetInitialVelocity(speed)?;
                a.SetFinalValue(&single(to)?)?;
                names.iter().try_for_each(|p| o.StartAnimation(p, &a))
            }
        }
    }

    pub fn formula(&self, f: &str, with: &[(&HSTRING, &CompositionObject)]) -> Result<ExpressionAnimation> {
        let x = self.comp.CreateExpressionAnimationWithExpression(&HSTRING::from(f))?;
        for (n, o) in with {
            x.SetReferenceParameter(n, *o)?;
        }
        Ok(x)
    }

    pub fn group(&self) -> Result<ContainerVisual> {
        self.comp.CreateContainerVisual()
    }

    fn make_surface(&self, w: i32, h: i32, thin: bool) -> Result<CompositionDrawingSurface> {
        let size = Size { Width: w as f32, Height: h as f32 };
        if thin && self.thin.get() {
            if let Ok(s) = self.surfaces.CreateDrawingSurface(size, DirectXPixelFormat::A8UIntNormalized, DirectXAlphaMode::Premultiplied) {
                return Ok(s);
            }
            self.thin.set(false);
        }
        self.surfaces.CreateDrawingSurface(size, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)
    }

    /// A picture `w` x `h`, painted by `draw` from its own corner. `thin`: only its shape counts (one byte per pixel).
    pub fn picture(&self, w: i32, h: i32, thin: bool, draw: &dyn Fn(&Canvas)) -> Result<CompositionDrawingSurface> {
        let s = self.make_surface(w.max(1), h.max(1), thin)?;
        self.repaint(&s, w.max(1), h.max(1), draw)?;
        Ok(s)
    }

    pub fn repaint(&self, s: &CompositionDrawingSurface, w: i32, h: i32, draw: &dyn Fn(&Canvas)) -> Result<()> {
        let io: ICompositionDrawingSurfaceInterop = s.cast()?;
        let cv = &self.cv;
        let r = (|| unsafe {
            io.Resize(SIZE { cx: w, cy: h })?;
            // (the surface may be a part of a bigger one: ours starts at `at`)
            let mut at = POINT::default();
            let target: IDXGISurface = io.BeginDraw(None, &mut at)?;
            let format = if s.PixelFormat()? == DirectXPixelFormat::A8UIntNormalized { DXGI_FORMAT_A8_UNORM } else { DXGI_FORMAT_B8G8R8A8_UNORM };
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let drawn = cv.dc.CreateBitmapFromDxgiSurface(&target, Some(&props)).and_then(|b| {
                cv.dc.SetTarget(&b);
                cv.dc.BeginDraw();
                cv.offset(at.x as f32, at.y as f32);
                cv.clip(crate::gfx::R::new(0.0, 0.0, w as f32, h as f32));
                cv.clear(C(0.0, 0.0, 0.0, 0.0));
                draw(cv);
                cv.unclip();
                cv.offset(0.0, 0.0);
                let done = cv.dc.EndDraw(None, None);
                cv.dc.SetTarget(None);
                done
            });
            io.EndDraw()?;
            drawn
        })();
        if r.is_err() {
            self.lost.set(true);
        }
        PAINTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        PIXELS.fetch_add((w * h) as u32, std::sync::atomic::Ordering::Relaxed);
        r
    }

    pub fn surface_brush(&self) -> Result<CompositionSurfaceBrush> {
        let b = self.comp.CreateSurfaceBrush()?;
        b.SetStretch(CompositionStretch::None)?;
        b.SetHorizontalAlignmentRatio(0.0)?;
        b.SetVerticalAlignmentRatio(0.0)?;
        Ok(b)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// something that moves

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum P {
    X = 0,
    Y,
    W,
    H,
    /// size around its own middle (`pivot`)
    S,
    /// seen: 0 to 1
    O,
    /// degrees
    R,
}

pub struct Node {
    pub v: Visual,
    o: CompositionObject,
    n: [Num; 7],
}

impl Node {
    pub fn new(v: &impl Interface) -> Result<Node> {
        let z = Num::new(0.0);
        let one = Num::new(1.0);
        Ok(Node { v: v.cast()?, o: v.cast()?, n: [z, z, z, z, one, one, z] })
    }
    pub fn group(k: &Kit) -> Result<(Node, VisualCollection)> {
        let g = k.group()?;
        let c = g.Children()?;
        Ok((Node::new(&g)?, c))
    }
    pub fn to(&self, p: P) -> f32 {
        self.n[p as usize].to
    }
    pub fn now(&self, p: P) -> f32 {
        self.n[p as usize].now()
    }
    pub fn moving(&self, p: P) -> bool {
        self.n[p as usize].moving()
    }

    pub fn go(&mut self, k: &Kit, p: P, to: f32, how: How) {
        if self.n[p as usize].to == to && (how != How::Now || !self.n[p as usize].moving()) {
            return;
        }
        self.start(k, p, None, to, how);
    }

    pub fn start(&mut self, k: &Kit, p: P, from: Option<f32>, to: f32, how: How) {
        let still = how == How::Now || !k.motion.get();
        let i = p as usize;
        let ran = |a: P, b: P, n: &[Num; 7]| n[a as usize].ran || n[b as usize].ran;
        let plain = match p {
            P::X | P::Y => !ran(P::X, P::Y, &self.n),
            P::W | P::H => !ran(P::W, P::H, &self.n),
            _ => !self.n[i].ran,
        };
        if still && plain {
            self.n[i] = Num::new(to);
            let n = &self.n;
            let _ = match p {
                P::X | P::Y => self.v.SetOffset(v3(n[0].to, n[1].to)),
                P::W | P::H => self.v.SetSize(v2(n[2].to, n[3].to)),
                P::S => self.v.SetScale(Vector3 { X: to, Y: to, Z: 1.0 }),
                P::O => self.v.SetOpacity(to),
                P::R => self.v.SetRotationAngleInDegrees(to),
            };
            return;
        }
        let names: &[&HSTRING] = match p {
            P::X => &[h!("Offset.X")],
            P::Y => &[h!("Offset.Y")],
            P::W => &[h!("Size.X")],
            P::H => &[h!("Size.Y")],
            P::S => &[h!("Scale.X"), h!("Scale.Y")],
            P::O => &[h!("Opacity")],
            P::R => &[h!("RotationAngleInDegrees")],
        };
        let _ = k.go(&self.o, names, &mut self.n[i], from, to, if still { How::Now } else { how });
    }

    pub fn at(&mut self, k: &Kit, x: f32, y: f32) {
        self.to_xy(k, x, y, How::Now);
    }
    pub fn to_xy(&mut self, k: &Kit, x: f32, y: f32, how: How) {
        self.go(k, P::X, x, how);
        self.go(k, P::Y, y, how);
    }
    pub fn to_wh(&mut self, k: &Kit, w: f32, h: f32, how: How) {
        self.go(k, P::W, w, how);
        self.go(k, P::H, h, how);
    }
    /// To `x` and `w` wide. In Liquid Glass it goes there like a drop: its front runs ahead, its back follows.
    pub fn flow(&mut self, k: &Kit, x: f32, w: f32, how: How) {
        let far = (x - self.now(P::X)).abs();
        let same = self.to(P::X) == x && self.to(P::W) == w;
        if same || !k.liquid.get() || !k.motion.get() || how == How::Now || far < 1.0 {
            self.go(k, P::X, x, how);
            self.go(k, P::W, w, how);
            return;
        }
        let ahead = x > self.now(P::X);
        let mut go = || -> Result<()> {
            let a = k.comp.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(0.3, w + (0.42 * far).min(1.6 * w), &k.easing([0.2, 0.7, 0.4, 1.0])?)?;
            a.InsertKeyFrameWithEasingFunction(0.68, 0.94 * w, &k.easing([0.4, 0.0, 0.4, 1.0])?)?;
            a.InsertKeyFrameWithEasingFunction(1.0, w, &k.easing(EASE)?)?;
            a.SetDuration(span(0.46))?;
            self.n[P::W as usize] = Num { ran: true, ..Num::new(w) };
            self.o.StartAnimation(h!("Size.X"), &a)
        };
        if go().is_err() {
            self.go(k, P::W, w, how);
        }
        self.go(k, P::X, x, if ahead { How::Spring(17.0, 0.86) } else { How::Spring(30.0, 0.8) });
    }
    /// The point it grows and turns around.
    pub fn pivot(&self, x: f32, y: f32) {
        let _ = self.v.SetCenterPoint(v3(x, y));
    }
    pub fn show(&self, on: bool) {
        let _ = self.v.SetIsVisible(on);
    }
    pub fn off(&self) {
        if let Ok(p) = self.v.Parent() {
            let _ = p.Children().and_then(|c| c.Remove(&self.v));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// colours

pub struct Ink {
    pub b: CompositionColorBrush,
    pub to: C,
    ran: bool,
}

impl Ink {
    pub fn new(k: &Kit, c: C) -> Result<Ink> {
        Ok(Ink { b: k.comp.CreateColorBrushWithColor(color(c))?, to: c, ran: false })
    }
    pub fn go(&mut self, k: &Kit, c: C, ms: f32) {
        if self.to == c {
            return;
        }
        self.to = c;
        let ms = if k.motion.get() { ms } else { 0.0 };
        if ms <= 0.0 && !self.ran {
            let _ = self.b.SetColor(color(c));
            return;
        }
        self.ran = true;
        let _ = fade_color(k, &self.b, c, ms);
    }
}

pub fn fade_color(k: &Kit, o: &impl Interface, c: C, ms: f32) -> Result<()> {
    let a = k.comp.CreateColorKeyFrameAnimation()?;
    if ms <= 0.0 {
        a.InsertKeyFrame(0.0, color(c))?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, color(c), &k.easing(EASE)?)?;
    a.SetDuration(span(ms.max(1.0) / 1000.0))?;
    o.cast::<CompositionObject>()?.StartAnimation(h!("Color"), &a)
}

// ---------------------------------------------------------------------------------------------------------------
// pictures

/// A picture of its own. With an `ink` only its shape is painted and the colour is the compositor's: it can change
/// without painting anything.
pub struct Pic {
    pub n: Node,
    pub sprite: SpriteVisual,
    brush: CompositionSurfaceBrush,
    surf: Option<CompositionDrawingSurface>,
    pub ink: Option<Ink>,
    pub size: (i32, i32),
    key: u64,
    /// text: how far the picture reaches above its line
    pub up: f32,
}

/// The content a picture shows, as one number.
pub fn key_of(v: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut s = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut s);
    s.finish() | 1
}

impl Pic {
    pub fn new(k: &Kit, ink: Option<C>) -> Result<Pic> {
        let sprite = k.comp.CreateSpriteVisual()?;
        let brush = k.surface_brush()?;
        let ink = match ink {
            Some(c) => {
                let i = Ink::new(k, c)?;
                let m = k.comp.CreateMaskBrush()?;
                m.SetSource(&i.b)?;
                m.SetMask(&brush)?;
                sprite.SetBrush(&m)?;
                Some(i)
            }
            None => {
                sprite.SetBrush(&brush)?;
                None
            }
        };
        Ok(Pic { n: Node::new(&sprite)?, sprite, brush, surf: None, ink, size: (0, 0), key: 0, up: 0.0 })
    }

    /// Paints when `key` (what it shows) or its size is new. True: it was painted.
    pub fn paint(&mut self, k: &Kit, w: i32, h: i32, key: u64, draw: &dyn Fn(&Canvas)) -> bool {
        let (w, h) = (w.max(1), h.max(1));
        if self.key == key && self.size == (w, h) {
            return false;
        }
        let ok = match &self.surf {
            Some(s) => k.repaint(s, w, h, draw).is_ok(),
            None => match k.picture(w, h, self.ink.is_some(), draw) {
                Ok(s) => {
                    let _ = self.brush.SetSurface(&s);
                    self.surf = Some(s);
                    true
                }
                Err(_) => {
                    k.lost.set(true);
                    false
                }
            },
        };
        self.size = (w, h);
        self.key = if ok { key } else { 0 };
        self.n.to_wh(k, w as f32, h as f32, How::Now);
        true
    }
    /// Its picture for a brush that stretches it.
    pub fn stretched(&self) -> Result<CompositionSurfaceBrush> {
        self.brush.SetStretch(CompositionStretch::Fill)?;
        Ok(self.brush.clone())
    }
    /// It shows this already.
    pub fn is(&self, key: u64) -> bool {
        self.key == key && self.surf.is_some()
    }
    pub fn color(&mut self, k: &Kit, c: C, ms: f32) {
        if let Some(i) = &mut self.ink {
            i.go(k, c, ms);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// rounded shapes

/// A rounded rectangle with a thin line inside its edge. It has its node's size, also while that changes, and is drawn
/// by the compositor: sharp at every size, nothing is painted for it.
pub struct Shape {
    pub n: Node,
    geo: CompositionRoundedRectangleGeometry,
    pub fill: Ink,
    ring: Option<(CompositionRoundedRectangleGeometry, Ink, f32)>,
    rad: f32,
}

impl Shape {
    pub fn new(k: &Kit, rad: f32, fill: C, ring: Option<(f32, C)>) -> Result<Shape> {
        let c = &k.comp;
        let sv = c.CreateShapeVisual()?;
        let fill = Ink::new(k, fill)?;
        let geo = c.CreateRoundedRectangleGeometry()?;
        geo.SetCornerRadius(v2(rad, rad))?;
        let me: CompositionObject = sv.cast()?;
        geo.StartAnimation(h!("Size"), &k.formula("v.Size", &[(h!("v"), &me)])?)?;
        let s = c.CreateSpriteShapeWithGeometry(&geo)?;
        s.SetFillBrush(&fill.b)?;
        sv.Shapes()?.Append(&s)?;
        let ring = match ring {
            None => None,
            Some((w, col)) => {
                let ink = Ink::new(k, col)?;
                let g = c.CreateRoundedRectangleGeometry()?;
                g.SetOffset(v2(w / 2.0, w / 2.0))?;
                g.SetCornerRadius(v2(rad - w / 2.0, rad - w / 2.0))?;
                g.StartAnimation(h!("Size"), &k.formula(&format!("Vector2(Max(v.Size.X - {w:.2}, 0), Max(v.Size.Y - {w:.2}, 0))"), &[(h!("v"), &me)])?)?;
                let s = c.CreateSpriteShapeWithGeometry(&g)?;
                s.SetStrokeBrush(&ink.b)?;
                s.SetStrokeThickness(w)?;
                sv.Shapes()?.Append(&s)?;
                Some((g, ink, w))
            }
        };
        Ok(Shape { n: Node::new(&sv)?, geo, fill, ring, rad })
    }
    pub fn line(&mut self, k: &Kit, c: C, ms: f32) {
        if let Some((_, i, _)) = &mut self.ring {
            i.go(k, c, ms);
        }
    }
    pub fn radius(&mut self, k: &Kit, rad: f32, ms: f32) {
        if self.rad == rad {
            return;
        }
        self.rad = rad;
        let go = |g: &CompositionRoundedRectangleGeometry, r: f32| -> Result<()> {
            let a = k.comp.CreateVector2KeyFrameAnimation()?;
            let ms = if k.motion.get() { ms } else { 0.0 };
            if ms <= 0.0 {
                a.InsertKeyFrame(0.0, v2(r, r))?;
            }
            a.InsertKeyFrameWithEasingFunction(1.0, v2(r, r), &k.easing(EASE)?)?;
            a.SetDuration(span(ms.max(1.0) / 1000.0))?;
            g.StartAnimation(h!("CornerRadius"), &a)
        };
        let _ = go(&self.geo, rad);
        if let Some((g, _, w)) = &self.ring {
            let _ = go(g, rad - w / 2.0);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// lists

/// A part of the menu that scrolls: what is in `body` moves under a window with soft ends.
pub struct Scroll {
    /// stands at its place in the page; size: what is seen of the list
    pub n: Node,
    pub body: ContainerVisual,
    /// `y`: how far it is scrolled, `m`: how far it can be
    pub set: CompositionPropertySet,
    pub y: Num,
    m: Num,
    pub max: f32,
    pub h: f32,
}

impl Scroll {
    pub fn new(k: &Kit, w: f32, hh: f32, soft: f32) -> Result<Scroll> {
        let set = k.comp.CreatePropertySet()?;
        set.InsertScalar(h!("y"), 0.0)?;
        set.InsertScalar(h!("m"), 0.0)?;
        let body = k.group()?;
        let so: CompositionObject = set.cast()?;
        body.StartAnimation(h!("Offset"), &k.formula("Vector3(0, -s.y, 0)", &[(h!("s"), &so)])?)?;
        let view: Visual = Self::soft(k, w, hh, soft, &so).or_else(|_| -> Result<Visual> {
            // (a Windows without layer effects: the list simply ends at its edges)
            let g = k.group()?;
            g.SetClip(&k.comp.CreateInsetClip()?)?;
            g.cast()
        })?;
        view.cast::<ContainerVisual>()?.Children()?.InsertAtTop(&body)?;
        let mut n = Node::new(&view)?;
        n.to_wh(k, w, hh, How::Now);
        Ok(Scroll { n, body, set, y: Num::new(0.0), m: Num::new(0.0), max: 0.0, h: hh })
    }

    /// The first `soft` pixels at both ends melt away, as far as the list goes on there.
    fn soft(k: &Kit, w: f32, hh: f32, soft: f32, so: &CompositionObject) -> Result<Visual> {
        let v = k.comp.CreateLayerVisual()?;
        let src = |n: &HSTRING| -> Result<IGraphicsEffectSource> { CompositionEffectSourceParameter::Create(n)?.cast() };
        let fx = effect::within(effect::within(src(h!("list"))?, src(h!("top"))?).cast()?, src(h!("end"))?);
        let b = k.comp.CreateEffectFactory(&fx)?.CreateBrush()?;
        let black = |a: f32| C(0.0, 0.0, 0.0, a);
        for (name, top) in [(h!("top"), true), (h!("end"), false)] {
            let all = hh + soft;
            let pic = k.picture(8, all as i32, true, &|cv| {
                use crate::gfx::R;
                if top {
                    cv.fill_band(R::new(0.0, 0.0, 8.0, soft), (0.0, 0.0), (0.0, soft), &[(0.0, black(0.0)), (1.0, black(1.0))]);
                    cv.fill(R::new(0.0, soft, 8.0, hh), black(1.0));
                } else {
                    cv.fill(R::new(0.0, 0.0, 8.0, hh), black(1.0));
                    cv.fill_band(R::new(0.0, hh, 8.0, soft), (0.0, hh), (0.0, all), &[(0.0, black(1.0)), (1.0, black(0.0))]);
                }
            })?;
            let m = k.surface_brush()?;
            m.SetSurface(&pic)?;
            m.SetBitmapInterpolationMode(CompositionBitmapInterpolationMode::NearestNeighbor)?;
            m.SetScale(v2(w / 8.0, 1.0))?;
            let f = if top { format!("Min(0, s.y - {soft:.1})") } else { format!("-Clamp(s.m - s.y, 0, {soft:.1})") };
            m.StartAnimation(h!("Offset.Y"), &k.formula(&f, &[(h!("s"), so)])?)?;
            b.SetSourceParameter(name, &m)?;
        }
        v.SetEffect(&b)?;
        v.cast()
    }

    /// How long the list is.
    pub fn len(&mut self, k: &Kit, len: f32) {
        self.max = (len - self.h).max(0.0).round();
        if self.m.to != self.max {
            let _ = k.go(&self.set.cast().unwrap(), &[h!("m")], &mut self.m, None, self.max, How::Now);
        }
        if self.y.to > self.max {
            self.to(k, self.max, How::Now);
        }
    }
    pub fn to(&mut self, k: &Kit, y: f32, how: How) {
        let y = y.clamp(0.0, self.max).round();
        if self.y.to == y && (how != How::Now || !self.y.moving()) {
            return;
        }
        let _ = k.go(&self.set.cast().unwrap(), &[h!("y")], &mut self.y, None, y, how);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the one moving light

/// A soft light under what the mouse or the keyboard stands on. Its four sides are on springs; in a list it moves with
/// what it lies under and never leaves the list's window.
pub struct Light {
    pub sv: ShapeVisual,
    pub o: Node,
    set: CompositionPropertySet,
    n: [Num; 4],
    geo: [CompositionRoundedRectangleGeometry; 2],
    stops: Vec<CompositionColorGradientStop>,
    plain: Option<Ink>,
    ring: Ink,
    line: f32,
    /// the list it moves with
    list: Option<CompositionPropertySet>,
    pub colors: [C; 3],
}

/// The page's: stiffness 780, damping 46.
const GLIDE: How = How::Spring(27.93, 0.8235);

impl Light {
    pub fn new(k: &Kit, w: f32, h: f32, rad: f32, line: f32) -> Result<Light> {
        let c = &k.comp;
        let sv = c.CreateShapeVisual()?;
        sv.SetSize(v2(w, h))?;
        let set = c.CreatePropertySet()?;
        for n in [h!("x"), h!("y"), h!("w"), h!("h")] {
            set.InsertScalar(n, 0.0)?;
        }
        let none = C(0.0, 0.0, 0.0, 0.0);
        let geo = [c.CreateRoundedRectangleGeometry()?, c.CreateRoundedRectangleGeometry()?];
        geo[0].SetCornerRadius(v2(rad, rad))?;
        geo[1].SetCornerRadius(v2(rad - line / 2.0, rad - line / 2.0))?;
        let body = c.CreateSpriteShapeWithGeometry(&geo[0])?;
        let ring = Ink::new(k, none)?;
        let mut stops = vec![];
        let mut plain = None;
        // (round gradients came with Windows 10 1903; before, the light is even)
        if let Ok(g) = c.CreateRadialGradientBrush() {
            g.SetMappingMode(CompositionMappingMode::Relative)?;
            g.SetEllipseCenter(v2(0.5, 1.08))?;
            g.SetEllipseRadius(v2(1.1, 1.3))?;
            for at in [0.0, 1.0] {
                let s = c.CreateColorGradientStopWithOffsetAndColor(at, color(none))?;
                g.ColorStops()?.Append(&s)?;
                stops.push(s);
            }
            body.SetFillBrush(&g)?;
        } else {
            let i = Ink::new(k, none)?;
            body.SetFillBrush(&i.b)?;
            plain = Some(i);
        }
        sv.Shapes()?.Append(&body)?;
        let s = c.CreateSpriteShapeWithGeometry(&geo[1])?;
        s.SetStrokeBrush(&ring.b)?;
        s.SetStrokeThickness(line)?;
        sv.Shapes()?.Append(&s)?;
        let mut o = Node::new(&sv)?;
        o.go(k, P::O, 0.0, How::Now);
        let z = Num::new(0.0);
        let mut l = Light { sv, o, set, n: [z; 4], geo, stops, plain, ring, line, list: None, colors: [none; 3] };
        l.bind(k, None)?;
        Ok(l)
    }

    /// Its shape follows the four numbers, and the list's scrolling between `top` and `end`.
    fn bind(&mut self, k: &Kit, list: Option<(&Scroll, f32, f32)>) -> Result<()> {
        let l: CompositionObject = self.set.cast()?;
        self.list = list.map(|x| x.0.set.clone());
        for (g, d) in [(&self.geo[0], 0.0), (&self.geo[1], self.line / 2.0)] {
            let (off, size, with) = match list {
                None => (format!("Vector2(l.x + {d:.2}, l.y + {d:.2})"), format!("Vector2(Max(l.w - l.x - {0:.2}, 0), Max(l.h - l.y - {0:.2}, 0))", 2.0 * d), l.clone()),
                Some((s, top, end)) => {
                    let y = format!("Max(l.y - s.y, {top:.1})");
                    (format!("Vector2(l.x + {d:.2}, {y} + {d:.2})"), format!("Vector2(Max(l.w - l.x - {0:.2}, 0), Max(Min(l.h - s.y, {end:.1}) - {y} - {0:.2}, 0))", 2.0 * d), s.set.cast()?)
                }
            };
            let both = [(h!("l"), &l), (h!("s"), &with)];
            g.StartAnimation(h!("Offset"), &k.formula(&off, &both[..if list.is_some() { 2 } else { 1 }])?)?;
            g.StartAnimation(h!("Size"), &k.formula(&size, &both[..if list.is_some() { 2 } else { 1 }])?)?;
        }
        Ok(())
    }

    /// Under (x, y, w, h), in the coordinates of the unscrolled list. `jump`: it does not come from where it was.
    pub fn to(&mut self, k: &Kit, r: crate::gfx::R, list: Option<(&Scroll, f32, f32)>, jump: bool) {
        let other = match (&self.list, &list) {
            (None, None) => false,
            (Some(a), Some(b)) => *a != b.0.set,
            _ => true,
        };
        if other {
            let _ = self.bind(k, list);
        }
        let Ok(o) = self.set.cast::<CompositionObject>() else { return };
        // its left, top, right and bottom side: in Liquid Glass the side it goes to runs ahead, the one behind follows
        let was = [0, 1].map(|i| (self.n[i].now() + self.n[i + 2].now()) / 2.0);
        let ahead = [r.x + r.w / 2.0 - was[0], r.y + r.h / 2.0 - was[1]];
        for (i, (n, v)) in [(h!("x"), r.x), (h!("y"), r.y), (h!("w"), r.r()), (h!("h"), r.b())].into_iter().enumerate() {
            let glide = if !k.liquid.get() || ahead[i % 2].abs() < 1.0 {
                GLIDE
            } else if (ahead[i % 2] > 0.0) == (i >= 2) {
                How::Spring(36.0, 0.72)
            } else {
                How::Spring(20.0, 0.8)
            };
            if self.n[i].to != v || (jump || other) && self.n[i].moving() {
                let _ = k.go(&o, &[n], &mut self.n[i], None, v, if jump || other { How::Now } else { glide });
            }
        }
    }
    pub fn color(&mut self, k: &Kit, c: [C; 3], ms: f32) {
        if self.colors == c {
            return;
        }
        self.colors = c;
        let ms = if k.motion.get() { ms } else { 0.0 };
        for (s, c) in self.stops.iter().zip(c) {
            let _ = fade_color(k, s, c, ms);
        }
        if let Some(p) = &mut self.plain {
            p.go(k, c[0].mix(c[1], 0.5), ms);
        }
        self.ring.go(k, c[2], ms);
    }
}
