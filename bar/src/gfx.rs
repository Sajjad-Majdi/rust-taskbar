//! Direct2D / DirectWrite drawing for the bar: one D3D11 + D2D device, a device context per target (a window's
//! DirectComposition swap chain, or an offscreen bitmap for screenshots), cached text formats, Vazirmatn for
//! Persian (bundled, from Win Tools), Segoe Fluent Icons for glyphs. Units are physical pixels (DPI 96 on the
//! context); layout multiplies by the monitor scale itself.
use rtbcore::util::wide;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionBackdropBrush, Compositor, ContainerVisual, RectangleClip, SpriteVisual};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::core::{Interface, PCWSTR};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

static VAZIR: &[u8] = include_bytes!("../assets/Vazirmatn-Regular.ttf");

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct C(pub f32, pub f32, pub f32, pub f32);

impl C {
    pub const fn hex(v: u32) -> C {
        C(((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0, 1.0)
    }
    pub const fn a(self, a: f32) -> C {
        C(self.0, self.1, self.2, a)
    }
    pub fn mix(self, o: C, t: f32) -> C {
        C(self.0 + (o.0 - self.0) * t, self.1 + (o.1 - self.1) * t, self.2 + (o.2 - self.2) * t, self.3 + (o.3 - self.3) * t)
    }
    fn d2(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn r(&self) -> f32 {
        self.x + self.w
    }
    pub fn b(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.r() && y >= self.y && y < self.b()
    }
    pub fn inset(&self, dx: f32, dy: f32) -> R {
        R::new(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
    /// Whole pixels: origin rounded, size rounded (sharp edges, text and icons).
    pub fn snap(&self) -> R {
        R::new(self.x.round(), self.y.round(), self.w.round(), self.h.round())
    }
    pub fn d2(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Font {
    Ui,
    Display,
    Icon,
    Fa,
}

/// The shared device (one per process).
pub struct Dev {
    pub d2: ID2D1Factory1,
    pub dw: IDWriteFactory,
    pub d3d: ID3D11Device,
    pub d2dev: ID2D1Device,
    pub dxgi: IDXGIDevice,
    pub icon_family: String,
    fa: RefCell<Option<IDWriteFontCollection>>,
}

impl Dev {
    pub fn new() -> windows::core::Result<Dev> {
        unsafe {
            let d2: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&D2D1_FACTORY_OPTIONS::default()))?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut dev: Option<ID3D11Device> = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let hw = D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, None);
            if hw.is_err() || dev.is_none() {
                D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)?;
            }
            let d3d = dev.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(0x80004005u32 as i32)))?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let d2dev = d2.CreateDevice(&dxgi)?;
            let has = |name: &str| -> bool {
                let mut coll = None;
                if dw.GetSystemFontCollection(&mut coll, false).is_err() {
                    return false;
                }
                let Some(c) = coll else { return false };
                let w = wide(name);
                let mut idx = 0u32;
                let mut exists = windows::core::BOOL(0);
                c.FindFamilyName(PCWSTR(w.as_ptr()), &mut idx, &mut exists).is_ok() && exists.as_bool()
            };
            let icon_family = if has("Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" }.to_string();
            Ok(Dev { d2, dw, d3d, d2dev, dxgi, icon_family, fa: RefCell::new(None) })
        }
    }

    fn fa_collection(&self) -> Option<IDWriteFontCollection> {
        thread_local! {
            static FA_COLL: RefCell<Option<IDWriteFontCollection>> = const { RefCell::new(None) };
        }
        if let Some(c) = FA_COLL.with(|f| f.borrow().clone()) {
            return Some(c);
        }
        if let Some(c) = self.fa.borrow().as_ref() {
            return Some(c.clone());
        }
        unsafe {
            let f5: IDWriteFactory5 = self.dw.cast().ok()?;
            let loader = f5.CreateInMemoryFontFileLoader().ok()?;
            f5.RegisterFontFileLoader(&loader).ok()?;
            let file = loader.CreateInMemoryFontFileReference(&f5, VAZIR.as_ptr() as *const _, VAZIR.len() as u32, None).ok()?;
            let b: IDWriteFontSetBuilder1 = f5.CreateFontSetBuilder().ok()?.cast().ok()?;
            b.AddFontFile(&file).ok()?;
            let set = b.CreateFontSet().ok()?;
            let coll = f5.CreateFontCollectionFromFontSet(&set).ok()?.cast::<IDWriteFontCollection>().ok()?;
            FA_COLL.with(|f| *f.borrow_mut() = Some(coll.clone()));
            *self.fa.borrow_mut() = Some(coll.clone());
            Some(coll)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FmtKey(Font, u32, u32, Align, bool);

/// A drawing surface: a device context + one brush + text format cache.
pub struct Canvas<'a> {
    pub dev: &'a Dev,
    pub dc: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    formats: RefCell<HashMap<FmtKey, IDWriteTextFormat>>,
    /// text widths already measured (a layout is made per measure; the bar measures the same labels every frame)
    widths: RefCell<HashMap<(String, u32, u32), f32>>,
    /// the icon shadow effect, made once (it was made again for every icon in every frame)
    shadow: RefCell<Option<ID2D1Effect>>,
    /// while this is on nothing is drawn: every call only adds to the sum of what would be drawn
    rec: RefCell<Option<Record>>,
}

/// What a piece of a picture is made of: the sum of its drawing calls, their places counted from the piece's own
/// corner. The same sum means the same picture, wherever the piece lies: it need not be painted again.
pub struct Record {
    from: (f32, f32),
    pub sum: u64,
    /// the pictures drawn: held as long as the sum counts (a new one at the same address would look like the old)
    pub keep: Vec<ID2D1Bitmap>,
}

impl Record {
    fn add(&mut self, v: u64) {
        self.sum = (self.sum.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn num(&mut self, v: f32) {
        // finer than any eye; a not-a-number counts as one value
        self.add((v * 256.0).round() as i64 as u64);
    }
}

/// Round dots along a line (the dotted outlines).
fn dots_style() -> D2D1_STROKE_STYLE_PROPERTIES1 {
    D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, dashStyle: D2D1_DASH_STYLE_DOT, dashOffset: 0.0, transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL }
}

/// `v` between `lo` and `hi`; on a screen too narrow for both, `lo` wins (f32::clamp would end the app there).
pub fn within(v: f32, lo: f32, hi: f32) -> f32 {
    v.min(hi).max(lo)
}

pub fn is_rtl_text(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic()).is_some_and(|c| ('\u{0590}'..='\u{08FF}').contains(&c) || ('\u{FB1D}'..='\u{FEFF}').contains(&c))
}

impl<'a> Canvas<'a> {
    pub fn new(dev: &'a Dev) -> windows::core::Result<Canvas<'a>> {
        unsafe {
            let dc = dev.d2dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetDpi(96.0, 96.0);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            // sharp small text (Sajjad: the Start page looked low resolution): grayscale text on glass cannot use
            // ClearType, so stems are grid-fitted to whole pixels and the grayscale contrast is raised
            if let Ok(f3) = dev.dw.cast::<IDWriteFactory3>() {
                if let Ok(p) = f3.CreateCustomRenderingParams(1.8, 1.0, 1.0, 0.0, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC, DWRITE_GRID_FIT_MODE_ENABLED) {
                    dc.SetTextRenderingParams(&p);
                }
            }
            let brush = dc.CreateSolidColorBrush(&C(0.0, 0.0, 0.0, 1.0).d2(), None)?;
            Ok(Canvas { dev, dc, brush, formats: RefCell::new(HashMap::new()), widths: RefCell::new(HashMap::new()), shadow: RefCell::new(None), rec: RefCell::new(None) })
        }
    }

    /// From here on nothing is drawn, only summed up (see `Record`), until `record_end`. `x`, `y`: the piece's corner.
    pub fn record(&self, x: f32, y: f32) {
        *self.rec.borrow_mut() = Some(Record { from: (x, y), sum: 0, keep: vec![] });
    }

    pub fn record_end(&self) -> Option<Record> {
        self.rec.borrow_mut().take()
    }

    /// Every drawing call comes by here first. True: it is only being summed up, nothing may be drawn. `op` is the
    /// call's own number, `r` its place, `n` its other sizes.
    fn rec(&self, op: u64, r: R, n: &[f32], c: &[C], s: &str) -> bool {
        let mut g = self.rec.borrow_mut();
        let Some(x) = g.as_mut() else { return false };
        x.add(op);
        let from = x.from;
        // no place at all (the end of a clip) stays out: it would only count where the piece lies
        if r != R::default() {
            for v in [r.x - from.0, r.y - from.1, r.w, r.h] {
                x.num(v);
            }
        }
        for v in n {
            x.num(*v);
        }
        for c in c {
            for v in [c.0, c.1, c.2, c.3] {
                x.add((v * 255.0).round() as i64 as u64);
            }
        }
        for b in s.bytes() {
            x.add(b as u64);
        }
        true
    }

    fn rec_bmp(&self, op: u64, bmp: &ID2D1Bitmap, r: R, n: &[f32]) -> bool {
        if !self.rec(op, r, n, &[], "") {
            return false;
        }
        if let Some(x) = self.rec.borrow_mut().as_mut() {
            x.add(bmp.as_raw() as usize as u64);
            x.keep.push(bmp.clone());
        }
        true
    }

    fn b(&self, c: C) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.d2()) };
        &self.brush
    }

    /// Draw everything shifted by (dx, dy): panels keep monitor coordinates in a window of their own size.
    pub fn offset(&self, dx: f32, dy: f32) {
        unsafe { self.dc.SetTransform(&Matrix3x2::translation(dx, dy)) };
    }

    /// Like `offset`, then everything made `k` times as big around (cx, cy) in window pixels (a page growing out of
    /// the button it came from).
    pub fn offset_scaled(&self, dx: f32, dy: f32, k: f32, cx: f32, cy: f32) {
        let m = Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: k * dx + cx * (1.0 - k), M32: k * dy + cy * (1.0 - k) };
        unsafe { self.dc.SetTransform(&m) };
    }

    /// Move what follows by (dx, dy) on top of the current offset; give the returned value to `set_transform` after.
    pub fn push_shift(&self, dx: f32, dy: f32) -> Matrix3x2 {
        self.rec(49, R::default(), &[dx, dy], &[], "");
        let mut old = Matrix3x2::default();
        unsafe {
            self.dc.GetTransform(&mut old);
            self.dc.SetTransform(&(Matrix3x2::translation(dx, dy) * old));
        }
        old
    }

    /// What is drawn at (fx, fy) and beside it goes to (x, y), `kx` / `ky` times as big (a card that grows out of a
    /// tile takes its content along); give the returned value to `set_transform` after.
    pub fn push_scale(&self, x: f32, y: f32, kx: f32, ky: f32, fx: f32, fy: f32) -> Matrix3x2 {
        self.rec(50, R::new(x, y, 0.0, 0.0), &[kx, ky, fx, fy], &[], "");
        let mut old = Matrix3x2::default();
        let m = Matrix3x2 { M11: kx, M12: 0.0, M21: 0.0, M22: ky, M31: x - fx * kx, M32: y - fy * ky };
        unsafe {
            self.dc.GetTransform(&mut old);
            self.dc.SetTransform(&(m * old));
        }
        old
    }

    /// The arc of one corner of a rounded shape (sx, sy: -1 left / upper, 1 right / lower).
    pub fn corner(&self, r: R, rad: f32, sx: i8, sy: i8, c: C, w: f32) {
        let cx = if sx < 0 { r.x + rad } else { r.r() - rad };
        let cy = if sy < 0 { r.y + rad } else { r.b() - rad };
        let a0: f32 = match (sx < 0, sy < 0) {
            (true, true) => 180.0,
            (false, true) => 270.0,
            (false, false) => 0.0,
            (true, false) => 90.0,
        };
        let pts: Vec<(f32, f32)> = (0..=12).map(|i| {
            let a = (a0 + 7.5 * i as f32).to_radians();
            (cx + rad * a.cos(), cy + rad * a.sin())
        }).collect();
        self.polyline(&pts, c, w);
    }

    pub fn set_transform(&self, m: Matrix3x2) {
        unsafe { self.dc.SetTransform(&m) };
    }

    pub fn clear(&self, c: C) {
        unsafe { self.dc.Clear(Some(&c.d2())) };
    }

    pub fn fill(&self, r: R, c: C) {
        if self.rec(1, r, &[], &[c], "") {
            return;
        }
        if c.3 > 0.0 {
            unsafe { self.dc.FillRectangle(&r.d2(), self.b(c)) };
        }
    }

    pub fn fill_round(&self, r: R, rad: f32, c: C) {
        if self.rec(2, r, &[rad], &[c], "") {
            return;
        }
        if c.3 <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let rad = rad.min(r.h / 2.0).min(r.w / 2.0);
        unsafe { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad }, self.b(c)) };
    }

    pub fn stroke_round(&self, r: R, rad: f32, c: C, w: f32) {
        if self.rec(3, r, &[rad, w], &[c], "") {
            return;
        }
        if c.3 <= 0.0 {
            return;
        }
        let r = r.inset(w / 2.0, w / 2.0);
        let rad = (rad - w / 2.0).max(0.0).min(r.h / 2.0).min(r.w / 2.0);
        unsafe { self.dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad }, self.b(c), w, None) };
    }

    /// A dotted rounded outline (round dots `w` wide, two widths apart): a place where something is, but hidden.
    pub fn stroke_round_dots(&self, r: R, rad: f32, c: C, w: f32) {
        if self.rec(4, r, &[rad, w], &[c], "") {
            return;
        }
        if c.3 <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let r = r.inset(w / 2.0, w / 2.0);
        let rad = (rad - w / 2.0).max(0.0).min(r.h / 2.0).min(r.w / 2.0);
        unsafe {
            let Ok(st) = self.dev.d2.CreateStrokeStyle(&dots_style(), None) else { return };
            self.dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad }, self.b(c), w, &st);
        }
    }

    /// An eye `w` wide: open (a filled pupil) or dotted (a hollow pupil, the outline in dots: hidden until
    /// pointed at).
    pub fn eye(&self, cx: f32, cy: f32, w: f32, c: C, sw: f32, dotted: bool) {
        if self.rec(5, R::new(cx, cy, w, sw), &[dotted as u8 as f32], &[c], "") {
            return;
        }
        unsafe {
            let Ok(path) = self.dev.d2.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            let (hw, hh) = (w / 2.0, w * 0.36);
            sink.BeginFigure(Vector2 { X: cx - hw, Y: cy }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: Vector2 { X: cx, Y: cy - hh * 2.0 }, point2: Vector2 { X: cx + hw, Y: cy } });
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: Vector2 { X: cx, Y: cy + hh * 2.0 }, point2: Vector2 { X: cx - hw, Y: cy } });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            if dotted {
                // round dots a little apart, so the almond still reads as an eye
                let mut st = dots_style();
                st.dashStyle = D2D1_DASH_STYLE_CUSTOM;
                if let Ok(st) = self.dev.d2.CreateStrokeStyle(&st, Some(&[0.0, 2.1])) {
                    self.dc.DrawGeometry(&path, self.b(c), sw * 1.15, &st);
                }
                self.circle(cx, cy, w * 0.15, c, true, 0.0);
            } else {
                self.dc.DrawGeometry(&path, self.b(c), sw, None);
                self.circle(cx, cy, w * 0.17, c, true, 0.0);
            }
        }
    }

    /// Vertical gradient brush fill of a rounded rect (top colour -> bottom colour, ending at `stop` of the height).
    pub fn fill_round_vgrad(&self, r: R, rad: f32, top: C, bottom: C, stop: f32) {
        self.fill_round_vgrad_stops(r, rad, &[(0.0, top), (stop.clamp(0.01, 1.0), bottom)]);
    }

    /// Multi-stop vertical gradient fill of a rounded rect (gives physical convex top sheen + grounded bottom depth).
    pub fn fill_round_vgrad_stops(&self, r: R, rad: f32, stops: &[(f32, C)]) {
        if self.rec(40, r, &[rad], &stops.iter().map(|x| x.1).collect::<Vec<_>>(), "") {
            self.rec(41, R::default(), &stops.iter().map(|x| x.0).collect::<Vec<_>>(), &[], "");
            return;
        }
        if r.w <= 0.0 || r.h <= 0.0 || stops.len() < 2 {
            return;
        }
        unsafe {
            let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: c.d2() }).collect();
            let Ok(coll) = self.dc.CreateGradientStopCollection(&st, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT) else { return };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: r.x, Y: r.y }, endPoint: Vector2 { X: r.x, Y: r.b() } };
            let Ok(br) = self.dc.CreateLinearGradientBrush(&props, None, &coll) else { return };
            let rad = rad.min(r.h / 2.0).min(r.w / 2.0);
            self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad }, &br);
        }
    }

    /// A soft round light: `c` in the middle fading to nothing at the ellipse's edge (the AI page's aurora).
    pub fn glow(&self, cx: f32, cy: f32, rx: f32, ry: f32, c: C) {
        if self.rec(6, R::new(cx, cy, rx, ry), &[], &[c], "") {
            return;
        }
        if c.3 <= 0.0 || rx <= 0.0 || ry <= 0.0 {
            return;
        }
        unsafe {
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: c.d2() },
                D2D1_GRADIENT_STOP { position: 0.45, color: c.a(c.3 * 0.55).d2() },
                D2D1_GRADIENT_STOP { position: 1.0, color: c.a(0.0).d2() },
            ];
            let Ok(coll) = self.dc.CreateGradientStopCollection(&stops, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT) else { return };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { X: cx, Y: cy }, gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 }, radiusX: rx, radiusY: ry };
            let Ok(br) = self.dc.CreateRadialGradientBrush(&props, None, &coll) else { return };
            self.dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: rx, radiusY: ry }, &br);
        }
    }

    /// Fill `r` with a straight gradient from `p0` to `p1` through `stops` (position 0..1, colour): a band of light.
    pub fn fill_band(&self, r: R, p0: (f32, f32), p1: (f32, f32), stops: &[(f32, C)]) {
        if self.rec(44, r, &[p0.0, p0.1, p1.0, p1.1], &stops.iter().map(|x| x.1).collect::<Vec<_>>(), "") {
            self.rec(45, R::default(), &stops.iter().map(|x| x.0).collect::<Vec<_>>(), &[], "");
            return;
        }
        unsafe {
            let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: c.d2() }).collect();
            let Ok(coll) = self.dc.CreateGradientStopCollection(&st, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT) else { return };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: p0.0, Y: p0.1 }, endPoint: Vector2 { X: p1.0, Y: p1.1 } };
            let Ok(br) = self.dc.CreateLinearGradientBrush(&props, None, &coll) else { return };
            self.dc.FillRectangle(&r.d2(), &br);
        }
    }

    /// A rounded outline whose colour runs from `top` to `bottom` (the light edge of liquid glass).
    pub fn stroke_round_vgrad(&self, r: R, rad: f32, top: C, bottom: C, w: f32) {
        self.stroke_round_vgrad_stops(r, rad, &[(0.0, top), (1.0, bottom)], w);
    }

    /// Multi-stop vertical gradient rounded outline (for physical top-lit specular bevels and dark undercuts).
    pub fn stroke_round_vgrad_stops(&self, r: R, rad: f32, stops: &[(f32, C)], w: f32) {
        if self.rec(42, r, &[rad, w], &stops.iter().map(|x| x.1).collect::<Vec<_>>(), "") {
            self.rec(43, R::default(), &stops.iter().map(|x| x.0).collect::<Vec<_>>(), &[], "");
            return;
        }
        if r.w <= 0.0 || r.h <= 0.0 || stops.len() < 2 {
            return;
        }
        unsafe {
            let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: c.d2() }).collect();
            let Ok(coll) = self.dc.CreateGradientStopCollection(&st, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT) else { return };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: r.x, Y: r.y }, endPoint: Vector2 { X: r.x, Y: r.b() } };
            let Ok(br) = self.dc.CreateLinearGradientBrush(&props, None, &coll) else { return };
            let r = r.inset(w / 2.0, w / 2.0);
            let rad = (rad - w / 2.0).max(0.0).min(r.h / 2.0).min(r.w / 2.0);
            self.dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad }, &br, w, None);
        }
    }

    /// Two-stage physically-grounded drop shadow under a rounded shape:
    /// 1) Wide soft ambient penumbra for floating lift off the wallpaper/desktop.
    /// 2) Tight crisp contact umbra hugging the lower edge for unmistakable physical elevation.
    pub fn shadow(&self, r: R, rad: f32, dy: f32, spread: f32, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        // Stage 1: wide soft ambient shadow
        let n = 16;
        for i in (0..n).rev() {
            let t = (i + 1) as f32 / n as f32;
            let e = spread * t;
            let rr = R::new(r.x - e * 0.92, r.y - e * 0.32 + dy, r.w + e * 1.84, r.h + e * 1.15);
            let falloff = (1.0 - t) * (1.0 - t);
            self.fill_round(rr, rad + e * 0.85, C(0.01, 0.02, 0.05, alpha * 0.36 * 2.8 / n as f32 * falloff));
        }
        // Stage 2: tight crisp contact shadow hugging the bottom edge
        let cn = 8;
        let cspread = (spread * 0.28).clamp(3.0, 8.0);
        let cdy = (dy * 0.45).max(1.5);
        for i in (0..cn).rev() {
            let t = (i + 1) as f32 / cn as f32;
            let e = cspread * t;
            let rr = R::new(r.x - e * 0.55, r.y + cdy, r.w + e * 1.10, r.h + e * 0.65);
            let falloff = (1.0 - t) * (1.0 - t);
            self.fill_round(rr, rad + e * 0.5, C(0.0, 0.01, 0.03, alpha * 0.46 * 2.4 / cn as f32 * falloff));
        }
    }

    /// The shadow of a rounded shape, drawn only outside it: under see-through glass nothing of it shows (a shadow
    /// drawn under the glass made a dark middle and a light rim, Sajjad 2026-11-28).
    pub fn shadow_outside(&self, r: R, rad: f32, dy: f32, spread: f32, alpha: f32) {
        if self.rec(10, r, &[rad, dy, spread, alpha], &[], "") {
            return;
        }
        // no shadow asked for (a live window draws its glass only; the shade window draws the shadows)
        if alpha <= 0.0 {
            return;
        }
        unsafe {
            let big = R::new(r.x - spread * 3.0, r.y - spread * 3.0, r.w + spread * 6.0, r.h + spread * 6.0);
            let Ok(outer) = self.dev.d2.CreateRectangleGeometry(&big.d2()) else { return };
            let Ok(inner) = self.dev.d2.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad }) else { return };
            let Ok(path) = self.dev.d2.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            if outer.CombineWithGeometry(&inner, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink).is_err() || sink.Close().is_err() {
                return;
            }
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: big.d2(),
                geometricMask: std::mem::ManuallyDrop::new(Some(path.cast().unwrap())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            let rt: &ID2D1RenderTarget = &self.dc;
            rt.PushLayer(&params, None);
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            self.shadow(r, rad, dy, spread, alpha);
            rt.PopLayer();
        }
    }

    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, c: C, w: f32) {
        if self.rec(7, R::new(x0, y0, x1 - x0, y1 - y0), &[w], &[c], "") {
            return;
        }
        unsafe { self.dc.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, self.b(c), w, None) };
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: C, fill: bool, w: f32) {
        if self.rec(8, R::new(cx, cy, r, w), &[fill as u8 as f32], &[c], "") {
            return;
        }
        let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
        unsafe {
            if fill {
                self.dc.FillEllipse(&e, self.b(c));
            } else {
                self.dc.DrawEllipse(&e, self.b(c), w, None);
            }
        }
    }

    /// An arc ring from angle 0 (top) clockwise to `t` (0..1) of the circle.
    pub fn ring(&self, cx: f32, cy: f32, r: f32, t: f32, c: C, w: f32) {
        if self.rec(9, R::new(cx, cy, r, w), &[t], &[c], "") {
            return;
        }
        let t = t.clamp(0.0, 1.0);
        if t >= 0.999 {
            self.circle(cx, cy, r, c, false, w);
            return;
        }
        if t <= 0.0 {
            return;
        }
        unsafe {
            let Ok(path) = self.dev.d2.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            let a = t * std::f32::consts::TAU;
            sink.BeginFigure(Vector2 { X: cx, Y: cy - r }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 { X: cx + r * a.sin(), Y: cy - r * a.cos() },
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if t > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.dc.DrawGeometry(&path, self.b(c), w, None);
        }
    }

    /// Polyline (meter graph).
    pub fn polyline(&self, pts: &[(f32, f32)], c: C, w: f32) {
        if self.rec(46, R::default(), &[w], &[c], "") {
            for p in pts {
                self.rec(47, R::new(p.0, p.1, 0.0, 0.0), &[], &[], "");
            }
            return;
        }
        if pts.len() < 2 {
            return;
        }
        unsafe {
            let Ok(path) = self.dev.d2.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            sink.BeginFigure(Vector2 { X: pts[0].0, Y: pts[0].1 }, D2D1_FIGURE_BEGIN_HOLLOW);
            for p in &pts[1..] {
                sink.AddLine(Vector2 { X: p.0, Y: p.1 });
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.dc.DrawGeometry(&path, self.b(c), w, None);
        }
    }

    pub fn clip_round(&self, r: R, rad: f32) -> bool {
        if self.rec(11, r, &[rad], &[], "") {
            return true;
        }
        unsafe {
            let Ok(g) = self.dev.d2.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: r.d2(), radiusX: rad, radiusY: rad }) else { return false };
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: r.d2(),
                geometricMask: std::mem::ManuallyDrop::new(Some(g.cast().unwrap())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            let rt: &ID2D1RenderTarget = &self.dc;
            rt.PushLayer(&params, None);
            // the layer holds its own reference: ours goes now (one geometry leaked per call before)
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            true
        }
    }

    /// Draw what follows at `opacity` (fade in); undo with pop_layer.
    pub fn push_opacity(&self, r: R, opacity: f32) -> bool {
        if self.rec(12, r, &[opacity], &[], "") {
            return true;
        }
        unsafe {
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: r.d2(),
                geometricMask: std::mem::ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: opacity.clamp(0.0, 1.0),
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            let rt: &ID2D1RenderTarget = &self.dc;
            rt.PushLayer(&params, None);
        }
        true
    }

    /// Draw what follows only in `r`, melting away over `top` pixels at its upper edge and `bottom` at its lower one
    /// (a scrolled list that goes on); undo with pop_layer. False: nothing to undo.
    pub fn push_fade(&self, r: R, top: f32, bottom: f32) -> bool {
        if self.rec(13, r, &[top, bottom], &[], "") {
            return true;
        }
        if r.w <= 0.0 || r.h <= 0.0 {
            return false;
        }
        unsafe {
            let a = |v: f32| D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: v };
            let st = [
                D2D1_GRADIENT_STOP { position: 0.0, color: a(if top > 0.0 { 0.0 } else { 1.0 }) },
                D2D1_GRADIENT_STOP { position: (top / r.h).clamp(0.0, 0.5), color: a(1.0) },
                D2D1_GRADIENT_STOP { position: 1.0 - (bottom / r.h).clamp(0.0, 0.5), color: a(1.0) },
                D2D1_GRADIENT_STOP { position: 1.0, color: a(if bottom > 0.0 { 0.0 } else { 1.0 }) },
            ];
            let Ok(coll) = self.dc.CreateGradientStopCollection(&st, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT) else { return false };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: 0.0, Y: r.y }, endPoint: Vector2 { X: 0.0, Y: r.b() } };
            let Ok(br) = self.dc.CreateLinearGradientBrush(&props, None, &coll) else { return false };
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: r.d2(),
                geometricMask: std::mem::ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_ALIASED,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(Some(br.cast().unwrap())),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            let rt: &ID2D1RenderTarget = &self.dc;
            rt.PushLayer(&params, None);
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
        true
    }

    pub fn pop_layer(&self) {
        if self.rec(14, R::default(), &[], &[], "") {
            return;
        }
        unsafe { self.dc.PopLayer() };
    }

    pub fn clip(&self, r: R) {
        if self.rec(15, r, &[], &[], "") {
            return;
        }
        unsafe { self.dc.PushAxisAlignedClip(&r.d2(), D2D1_ANTIALIAS_MODE_ALIASED) };
    }

    pub fn unclip(&self) {
        if self.rec(16, R::default(), &[], &[], "") {
            return;
        }
        unsafe { self.dc.PopAxisAlignedClip() };
    }

    fn format(&self, font: Font, size: f32, weight: u32, align: Align, rtl: bool) -> Option<IDWriteTextFormat> {
        let key = FmtKey(font, (size * 10.0) as u32, weight, align, rtl);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        let coll = if font == Font::Fa { self.dev.fa_collection() } else { None };
        let family = match font {
            // the "Small" optical size is drawn for small text: wider, crisper letters at 100% scale
            Font::Ui => if size < 13.6 { "Segoe UI Variable Small" } else { "Segoe UI Variable Text" }.to_string(),
            Font::Display => "Segoe UI Variable Display".to_string(),
            Font::Icon => self.dev.icon_family.clone(),
            Font::Fa => if coll.is_some() { "Vazirmatn" } else { "Segoe UI" }.to_string(),
        };
        let fam = wide(&family);
        let loc = wide(if font == Font::Fa { "fa-IR" } else { "en-us" });
        unsafe {
            let f = self.dev.dw.CreateTextFormat(PCWSTR(fam.as_ptr()), coll.as_ref(), DWRITE_FONT_WEIGHT(weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, PCWSTR(loc.as_ptr())).ok()?;
            if rtl {
                let _ = f.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
            }
            let _ = f.SetTextAlignment(match (align, rtl) {
                (Align::Left, false) | (Align::Right, true) => DWRITE_TEXT_ALIGNMENT_LEADING,
                (Align::Center, _) => DWRITE_TEXT_ALIGNMENT_CENTER,
                _ => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            if let Ok(sign) = self.dev.dw.CreateEllipsisTrimmingSign(&f) {
                let _ = f.SetTrimming(&trim, &sign);
            }
            self.formats.borrow_mut().insert(key, f.clone());
            Some(f)
        }
    }

    /// One line of text, centred vertically in `r`, trimmed with an ellipsis. Persian text gets Vazirmatn, RTL
    /// reading order and a taller box so dots never clip.
    pub fn text(&self, s: &str, r: R, size: f32, weight: u32, align: Align, c: C) {
        if s.is_empty() || r.w <= 1.0 || c.3 <= 0.0 {
            return;
        }
        let rtl = is_rtl_text(s);
        let font = if rtl { Font::Fa } else { Font::Ui };
        self.text_font(s, r, font, size, weight, align, c, rtl);
    }

    /// Text that may mix Persian and Latin but keeps left-to-right reading (dates, numbers): Vazirmatn when it
    /// holds Persian letters or digits.
    pub fn text_mixed(&self, s: &str, r: R, size: f32, weight: u32, align: Align, c: C) {
        let fa = s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
        self.text_font(s, r, if fa { Font::Fa } else { Font::Ui }, size, weight, align, c, false);
    }

    pub fn text_font(&self, s: &str, r: R, font: Font, size: f32, weight: u32, align: Align, c: C, rtl: bool) {
        if self.rec(17, r, &[font as u8 as f32, size, weight as f32, align as u8 as f32, rtl as u8 as f32], &[c], s) {
            return;
        }
        let Some(f) = self.format(font, size, weight, align, rtl) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        // a little room above and below so Persian dots and descenders are never cut
        let rr = R::new(r.x, r.y - size * 0.3, r.w, r.h + size * 0.6);
        unsafe { self.dc.DrawText(&w, &f, &rr.d2(), self.b(c), D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL) };
    }

    /// Text that may wrap to `lines` lines inside `r` (from its top), centred; the last line ends with an ellipsis.
    pub fn text_wrap(&self, s: &str, r: R, size: f32, weight: u32, c: C, lines: u32) {
        if self.rec(18, r, &[size, weight as f32, lines as f32], &[c], s) {
            return;
        }
        if s.is_empty() || r.w <= 1.0 {
            return;
        }
        let rtl = is_rtl_text(s);
        let Some(f) = self.format(if rtl { Font::Fa } else { Font::Ui }, size, weight, Align::Center, rtl) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        let line_h = (size * if rtl { 1.6 } else { 1.34 }).round();
        unsafe {
            let Ok(l) = self.dev.dw.CreateTextLayout(&w, &f, r.w, line_h * lines as f32) else { return };
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK);
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_h, line_h * 0.78);
            self.dc.DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &l, self.b(c), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    /// Like `text_wrap`, with its own alignment (Persian lists: right).
    #[allow(clippy::too_many_arguments)]
    pub fn text_wrap_at(&self, s: &str, r: R, size: f32, weight: u32, c: C, lines: u32, align: Align) {
        if self.rec(19, r, &[size, weight as f32, lines as f32, align as u8 as f32], &[c], s) {
            return;
        }
        if s.is_empty() || r.w <= 1.0 {
            return;
        }
        let rtl = is_rtl_text(s);
        let Some(f) = self.format(if rtl { Font::Fa } else { Font::Ui }, size, weight, align, rtl) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        let line_h = (size * if rtl { 1.6 } else { 1.34 }).round();
        unsafe {
            let Ok(l) = self.dev.dw.CreateTextLayout(&w, &f, r.w, line_h * lines as f32) else { return };
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK);
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_h, line_h * 0.78);
            self.dc.DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &l, self.b(c), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    /// An editable line laid out at its own width (no trimming): Persian text reads right to left inside it.
    fn field_layout(&self, s: &str, size: f32, weight: u32, h: f32) -> Option<IDWriteTextLayout> {
        let rtl = is_rtl_text(s);
        let fa = s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
        let f = self.format(if fa { Font::Fa } else { Font::Ui }, size, weight, Align::Left, rtl)?;
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let l = self.dev.dw.CreateTextLayout(&w, &f, 10000.0, h).ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m).ok()?;
            let _ = l.SetMaxWidth(m.widthIncludingTrailingWhitespace + 1.0);
            Some(l)
        }
    }

    /// Width of an editable line and the x (from its start) of the caret before UTF-16 unit `i` (`lead`: at the
    /// near edge of the character after it).
    pub fn field_caret(&self, s: &str, size: f32, weight: u32, i: usize, lead: bool) -> (f32, f32) {
        if s.is_empty() {
            return (0.0, 0.0);
        }
        let Some(l) = self.field_layout(s, size, weight, size * 2.0) else { return (0.0, 0.0) };
        let n = s.encode_utf16().count();
        unsafe {
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            let (mut x, mut y) = (0.0f32, 0.0f32);
            let mut hm = DWRITE_HIT_TEST_METRICS::default();
            // the caret after the last unit is the trailing edge of that unit
            let _ = if i >= n || (i > 0 && !lead) {
                l.HitTestTextPosition(i.min(n).saturating_sub(1) as u32, true, &mut x, &mut y, &mut hm)
            } else {
                l.HitTestTextPosition(i as u32, false, &mut x, &mut y, &mut hm)
            };
            (m.widthIncludingTrailingWhitespace, x)
        }
    }

    /// The UTF-16 caret place nearest to `dx` (from the start of an editable line) and whether the pointer is on
    /// the near half of the character there.
    pub fn field_index(&self, s: &str, size: f32, weight: u32, dx: f32) -> (usize, bool) {
        let Some(l) = self.field_layout(s, size, weight, size * 2.0) else { return (0, false) };
        unsafe {
            let (mut trailing, mut inside) = (windows::core::BOOL(0), windows::core::BOOL(0));
            let mut hm = DWRITE_HIT_TEST_METRICS::default();
            if l.HitTestPoint(dx, size, &mut trailing, &mut inside, &mut hm).is_err() {
                return (0, false);
            }
            let i = hm.textPosition as usize + if trailing.as_bool() { hm.length as usize } else { 0 };
            (i, !trailing.as_bool())
        }
    }

    /// An editable line drawn from `x` inside `clip` (centred on its height): the selection `sel` behind it.
    #[allow(clippy::too_many_arguments)]
    pub fn field_text(&self, s: &str, x: f32, clip: R, size: f32, weight: u32, c: C, sel: (usize, usize), sel_c: C) {
        if self.rec(20, clip, &[x, size, weight as f32, sel.0 as f32, sel.1 as f32], &[c, sel_c], s) {
            return;
        }
        if s.is_empty() {
            return;
        }
        let h = clip.h + size * 0.6;
        let Some(l) = self.field_layout(s, size, weight, h) else { return };
        let y = clip.y - size * 0.3;
        self.clip(clip);
        unsafe {
            if sel.1 > sel.0 {
                let mut cnt = 0u32;
                let _ = l.HitTestTextRange(sel.0 as u32, (sel.1 - sel.0) as u32, 0.0, 0.0, None, &mut cnt);
                let mut v = vec![DWRITE_HIT_TEST_METRICS::default(); cnt as usize];
                if l.HitTestTextRange(sel.0 as u32, (sel.1 - sel.0) as u32, 0.0, 0.0, Some(&mut v), &mut cnt).is_ok() {
                    for hm in v.iter().take(cnt as usize) {
                        self.fill(R::new(x + hm.left, clip.y + clip.h * 0.18, hm.width, clip.h * 0.64), sel_c);
                    }
                }
            }
            self.dc.DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.b(c), D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        self.unclip();
    }

    /// Width of a text run.
    pub fn measure(&self, s: &str, size: f32, weight: u32) -> f32 {
        let key = (s.to_string(), size.to_bits(), weight);
        if let Some(w) = self.widths.borrow().get(&key) {
            return *w;
        }
        let w = self.measure_now(s, size, weight);
        let mut c = self.widths.borrow_mut();
        // typed text and changing numbers keep adding new strings: start over now and then
        if c.len() > 4000 {
            c.clear();
        }
        c.insert(key, w);
        w
    }

    fn measure_now(&self, s: &str, size: f32, weight: u32) -> f32 {
        let rtl = is_rtl_text(s);
        let fa = s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
        let Some(f) = self.format(if fa { Font::Fa } else { Font::Ui }, size, weight, Align::Left, rtl) else { return 0.0 };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(l) = self.dev.dw.CreateTextLayout(&w, &f, 10000.0, 1000.0) else { return 0.0 };
            let mut m = DWRITE_TEXT_METRICS::default();
            if l.GetMetrics(&mut m).is_ok() { m.widthIncludingTrailingWhitespace } else { 0.0 }
        }
    }

    /// Text with some characters coloured (search matches), left aligned.
    pub fn text_marked(&self, s: &str, r: R, size: f32, weight: u32, c: C, mark: C, marked: &[usize]) {
        if self.rec(48, r, &marked.iter().map(|i| *i as f32).chain([size, weight as f32]).collect::<Vec<_>>(), &[c, mark], s) {
            return;
        }
        let rtl = is_rtl_text(s);
        let font = if rtl { Font::Fa } else { Font::Ui };
        let Some(f) = self.format(font, size, weight, Align::Left, rtl) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(l) = self.dev.dw.CreateTextLayout(&w, &f, r.w.max(1.0), r.h + size * 0.6) else { return };
            if !marked.is_empty() {
                // char index -> UTF-16 range
                let mut starts = vec![];
                let mut u = 0u32;
                for ch in s.chars() {
                    starts.push((u, ch.len_utf16() as u32));
                    u += ch.len_utf16() as u32;
                }
                let Ok(mb) = self.dc.CreateSolidColorBrush(&mark.d2(), None) else { return };
                for &i in marked {
                    if let Some((st, n)) = starts.get(i) {
                        let range = DWRITE_TEXT_RANGE { startPosition: *st, length: *n };
                        let _ = l.SetDrawingEffect(&mb, range);
                        let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT((weight + 100).min(900) as i32), range);
                    }
                }
            }
            self.dc.DrawTextLayout(Vector2 { X: r.x, Y: r.y - size * 0.3 }, &l, self.b(c), D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
    }

    /// A Segoe Fluent Icons glyph centred in `r`.
    pub fn glyph(&self, code: u32, r: R, size: f32, c: C) {
        if self.rec(21, r, &[code as f32, size], &[c], "") {
            return;
        }
        let s: String = char::from_u32(code).map(|c| c.to_string()).unwrap_or_default();
        let Some(f) = self.format(Font::Icon, size, 400, Align::Center, false) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe { self.dc.DrawText(&w, &f, &r.d2(), self.b(c), D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL) };
    }

    /// A glyph of the bar at rest, in the middle of `r`: whole size, whole place. Segoe Fluent Icons is drawn for 16,
    /// 20 and 24 pixels; at 14 or on half a pixel its thin lines spread over two rows and look blurred.
    pub fn glyph_px(&self, code: u32, r: R, size: f32, c: C) {
        let q = size.round();
        self.glyph(code, R::new((r.cx() - q / 2.0).round(), (r.cy() - q / 2.0).round(), q, q), q, c);
    }

    /// A straight-alpha BGRA image as a premultiplied D2D bitmap.
    pub fn make_bitmap(&self, w: u32, h: u32, bgra: &[u8]) -> Option<ID2D1Bitmap> {
        let mut px = bgra.to_vec();
        for p in px.chunks_exact_mut(4) {
            let a = p[3] as u32;
            for c in 0..3 {
                p[c] = ((p[c] as u32 * a + 127) / 255) as u8;
            }
        }
        let props = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
        let rt: &ID2D1RenderTarget = &self.dc;
        unsafe { rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr() as *const _), w * 4, &props).ok() }
    }

    /// Draw a bitmap into `r`, snapped to whole pixels: 1:1 when the sizes match (crisp icons), else a
    /// high-quality resample (the shell often hands back a bigger icon than asked for).
    pub fn bitmap(&self, bmp: &ID2D1Bitmap, r: R, opacity: f32) {
        if self.rec_bmp(51, bmp, r, &[opacity]) {
            return;
        }
        let r = r.snap();
        unsafe {
            let px = bmp.GetPixelSize();
            let same = px.width as f32 == r.w && px.height as f32 == r.h;
            let mode = if same { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
            self.dc.DrawBitmap(bmp, Some(&r.d2()), opacity, mode, None, None);
        }
    }

    /// The soft shadow of an icon's own shape (its alpha), `dy` below it: the bar's app icons sit on the glass.
    pub fn bitmap_shadow(&self, bmp: &ID2D1Bitmap, r: R, blur: f32, dy: f32, alpha: f32) {
        if self.rec_bmp(52, bmp, r, &[blur, dy, alpha]) {
            return;
        }
        let r = r.snap();
        unsafe {
            let cached = self.shadow.borrow().clone();
            let fx = match cached {
                Some(f) => f,
                None => {
                    let Ok(f) = self.dc.CreateEffect(&CLSID_D2D1Shadow) else { return };
                    *self.shadow.borrow_mut() = Some(f.clone());
                    f
                }
            };
            fx.SetInput(0, bmp, true);
            let px = bmp.GetPixelSize();
            let (sx, sy) = (r.w / px.width.max(1) as f32, r.h / px.height.max(1) as f32);
            // the blur is in the bitmap's pixels: keep it the same on screen whatever the scale
            let sigma = blur / sx.max(0.01);
            let col: [f32; 4] = [0.0, 0.02, 0.06, alpha];
            let colb: Vec<u8> = col.iter().flat_map(|v| v.to_le_bytes()).collect();
            if fx.SetValue(0, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes()).is_err() || fx.SetValue(1, D2D1_PROPERTY_TYPE_VECTOR4, &colb).is_err() {
                return;
            }
            let Ok(img) = fx.GetOutput() else { return };
            let mut old = windows_numerics::Matrix3x2::default();
            self.dc.GetTransform(&mut old);
            let m = windows_numerics::Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: r.x, M32: r.y + dy };
            self.dc.SetTransform(&(m * old));
            self.dc.DrawImage(&img, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            self.dc.SetTransform(&old);
        }
    }

    /// Cover `r` with the bitmap (crop to fill, like CSS background-size: cover).
    pub fn bitmap_cover(&self, bmp: &ID2D1Bitmap, r: R) {
        if self.rec_bmp(53, bmp, r, &[]) {
            return;
        }
        unsafe {
            let s = bmp.GetSize();
            let k = (r.w / s.width).max(r.h / s.height);
            let (sw, sh) = (r.w / k, r.h / k);
            let src = D2D_RECT_F { left: (s.width - sw) / 2.0, top: (s.height - sh) / 2.0, right: (s.width + sw) / 2.0, bottom: (s.height + sh) / 2.0 };
            let rt: &ID2D1RenderTarget = &self.dc;
            rt.DrawBitmap(bmp, Some(&r.d2()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&src));
        }
    }

    /// Gaussian blur of a bitmap drawn at (0,0) (screenshot glass: the backdrop under the islands).
    pub fn blurred(&self, img: &ID2D1Bitmap, sigma: f32) -> Option<ID2D1Image> {
        unsafe {
            let fx = self.dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok()?;
            fx.SetInput(0, img, true);
            fx.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes()).ok()?;
            let border = 1u32; // D2D1_BORDER_MODE_HARD: no dark fringe at the edges
            fx.SetValue(1, D2D1_PROPERTY_TYPE_ENUM, &border.to_le_bytes()).ok()?;
            fx.GetOutput().ok()
        }
    }

    pub fn draw_image(&self, img: &ID2D1Image) {
        unsafe { self.dc.DrawImage(img, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER) };
    }
}

// ---------------------------------------------------------------------------------------------------------------
// targets

/// An offscreen target for screenshots: draw, then `read()` the pixels.
pub struct Offscreen {
    pub target: ID2D1Bitmap1,
    pub w: u32,
    pub h: u32,
}

impl Offscreen {
    pub fn new(cv: &Canvas, w: u32, h: u32) -> windows::core::Result<Offscreen> {
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let target = cv.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &props)?;
            cv.dc.SetTarget(&target);
            Ok(Offscreen { target, w, h })
        }
    }

    /// Straight-alpha BGRA pixels.
    pub fn read(&self, cv: &Canvas) -> windows::core::Result<Vec<u8>> {
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let cpu = cv.dc.CreateBitmap(D2D_SIZE_U { width: self.w, height: self.h }, None, 0, &props)?;
            cpu.CopyFromBitmap(None, &self.target, None)?;
            let m = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut out = vec![0u8; (self.w * self.h * 4) as usize];
            for y in 0..self.h as usize {
                let src = std::slice::from_raw_parts(m.bits.add(y * m.pitch as usize), self.w as usize * 4);
                out[y * self.w as usize * 4..(y + 1) * self.w as usize * 4].copy_from_slice(src);
            }
            cpu.Unmap()?;
            for p in out.chunks_exact_mut(4) {
                let a = p[3] as u32;
                if a > 0 && a < 255 {
                    for c in 0..3 {
                        p[c] = ((p[c] as u32 * 255 + a / 2) / a).min(255) as u8;
                    }
                }
            }
            Ok(out)
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the blurred backdrop of glass

struct Comp {
    comp: Option<Compositor>,
    _queue: Option<DispatcherQueueController>,
}

thread_local! {
    static COMP: RefCell<Option<Comp>> = const { RefCell::new(None) };
}

/// The thread's compositor (made once, or again after device loss). It needs a dispatcher queue on its thread;
/// the message loop feeds it.
pub fn compositor() -> windows::core::Result<Compositor> {
    COMP.with(|c| {
        let mut slot = c.borrow_mut();
        if let Some(existing) = slot.as_ref().and_then(|x| x.comp.as_ref()) {
            return Ok(existing.clone());
        }
        if slot.is_none() {
            let queue = if DispatcherQueue::GetForCurrentThread().is_ok() {
                None
            } else {
                let o = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
                Some(unsafe { CreateDispatcherQueueController(o) }?)
            };
            *slot = Some(Comp { comp: None, _queue: queue });
        }
        let comp = Compositor::new()?;
        if let Some(x) = slot.as_mut() {
            x.comp = Some(comp.clone());
        }
        Ok(comp)
    })
}

/// The graphics device was lost: drop the old compositor so the next backdrop makes a new one (even if the GPU
/// is still resetting right now). The dispatcher queue stays (its thread has one for good).
pub fn forget_compositor() {
    COMP.with(|c| {
        if let Some(c) = c.borrow_mut().as_mut() {
            c.comp = None;
        }
    });
}

/// The blurred screen behind a window, shown only inside one rounded shape: the body of liquid glass.
///
/// DWM's own acrylic (SetWindowCompositionAttribute) cannot do this: it fills the whole window rectangle, and a
/// window region does not clip it. Round islands then showed raw blur in their four corners, a pale outline
/// (Sajjad, 2026-11-28). Here a Windows.UI.Composition visual holds the host backdrop brush (Windows 11 blurs
/// it already) under the window's own picture, clipped to the shape with smooth edges. The shape moves and
/// grows without any window call.
pub struct Backdrop {
    hwnd: HWND,
    comp: Compositor,
    target: DesktopWindowTarget,
    pub root: ContainerVisual,
    pub vis: SpriteVisual,
    brush: CompositionBackdropBrush,
    pub clip: RectangleClip,
    last: Option<(R, f32, f32)>,
}

impl Backdrop {
    /// Fails on Windows 10 (no host backdrop for desktop windows): the caller then uses DWM's acrylic.
    pub fn new(hwnd: HWND) -> windows::core::Result<Backdrop> {
        let comp = compositor()?;
        unsafe {
            let on = windows::core::BOOL(1);
            DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as *const _, 4)?;
            // the window's own picture is the topmost target; this one lies under it
            let target = comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)?;
            let root = comp.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            let brush = comp.CreateHostBackdropBrush()?;
            let vis = comp.CreateSpriteVisual()?;
            // tests: RTB_GLASS_TEST=RRGGBB paints the shape in one colour instead of the screen behind, so a
            // capture of the window alone (which never holds the screen behind it) shows where the blur goes
            match std::env::var("RTB_GLASS_TEST").ok().and_then(|s| u32::from_str_radix(&s, 16).ok()) {
                Some(c) => vis.SetBrush(&comp.CreateColorBrushWithColor(windows::UI::Color { A: 255, R: (c >> 16) as u8, G: (c >> 8) as u8, B: c as u8 })?)?,
                None => vis.SetBrush(&brush)?,
            }
            vis.SetIsVisible(false)?;
            let z = Vector2 { X: 0.0, Y: 0.0 };
            let clip = comp.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, 0.0, 0.0, z, z, z, z)?;
            vis.SetClip(&clip)?;
            root.Children()?.InsertAtTop(&vis)?;
            Ok(Backdrop { hwnd, comp, target, root, vis, brush, clip, last: None })
        }
    }

    /// The glass shape in window coordinates with its corner radius (None: no blur), and how strongly it shows
    /// (a page fading in). True when something changed: `commit` then sends it.
    pub fn set(&mut self, shape: Option<(R, f32)>, opacity: f32) -> bool {
        let want = shape.filter(|(r, _)| r.w > 0.0 && r.h > 0.0).map(|(r, rad)| (r, rad.min(r.w / 2.0).min(r.h / 2.0).max(0.0), opacity.clamp(0.0, 1.0)));
        if want == self.last {
            return false;
        }
        let ok = (|| -> windows::core::Result<()> {
            let Some((r, rad, op)) = want else { return self.vis.SetIsVisible(false) };
            self.vis.SetOffset(Vector3 { X: r.x, Y: r.y, Z: 0.0 })?;
            self.vis.SetSize(Vector2 { X: r.w, Y: r.h })?;
            self.clip.SetRight(r.w)?;
            self.clip.SetBottom(r.h)?;
            let v = Vector2 { X: rad, Y: rad };
            self.clip.SetTopLeftRadius(v)?;
            self.clip.SetTopRightRadius(v)?;
            self.clip.SetBottomRightRadius(v)?;
            self.clip.SetBottomLeftRadius(v)?;
            self.vis.SetOpacity(op)?;
            self.vis.SetIsVisible(true)
        })();
        if ok.is_ok() {
            self.last = want;
            true
        } else {
            false
        }
    }

    /// Send the changes to DWM now. Call it right after the window's `present`, so the shape and the picture
    /// drawn for it reach the screen in the same frame.
    pub fn commit(&self) {
        let _ = self.comp.RequestCommitAsync();
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        // the window may be gone already: every step is best effort
        let _ = self.target.SetRoot(None);
        let _ = self.vis.Close();
        let _ = self.clip.Close();
        let _ = self.brush.Close();
        let _ = self.root.Close();
        let _ = self.target.Close();
        unsafe {
            let off = windows::core::BOOL(0);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &off as *const _ as *const _, 4);
        }
    }
}

/// False while Windows shows no transparency at all: the user turned Transparency effects off, energy saver is
/// on, high contrast is on, or this is a remote session. DWM then paints the host backdrop solid black, so glass
/// must draw its solid surface instead.
pub fn blur_allowed() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    #[repr(C)]
    struct HighContrast {
        size: u32,
        flags: u32,
        scheme: *mut u16,
    }
    unsafe {
        // one UISettings for the thread (a new WinRT object every second was wasted work)
        thread_local! {
            static UIS: Option<windows::UI::ViewManagement::UISettings> = windows::UI::ViewManagement::UISettings::new().ok();
        }
        if UIS.with(|u| u.as_ref().map(|s| s.AdvancedEffectsEnabled())) == Some(Ok(false)) {
            return false;
        }
        let mut p = SYSTEM_POWER_STATUS::default();
        // SystemStatusFlag 1 = battery saver / energy saver on
        if GetSystemPowerStatus(&mut p).is_ok() && p.SystemStatusFlag == 1 {
            return false;
        }
        let mut hc = HighContrast { size: size_of::<HighContrast>() as u32, flags: 0, scheme: std::ptr::null_mut() };
        if SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.size, Some(&mut hc as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() && hc.flags & 1 != 0 {
            return false;
        }
        GetSystemMetrics(SM_REMOTESESSION) == 0
    }
}

/// A window's DirectComposition swap chain (premultiplied alpha: transparent where nothing is drawn).
pub struct Swap {
    swap: IDXGISwapChain1,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    pub size: (u32, u32),
}

impl Swap {
    pub fn new(dev: &Dev, cv: &Canvas, hwnd: HWND, w: u32, h: u32) -> windows::core::Result<Swap> {
        unsafe {
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1),
                Height: h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&dev.d3d, &desc, None)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dev.dxgi)?;
            let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dcomp.Commit()?;
            let s = Swap { swap, _dcomp: dcomp, _target: target, _visual: visual, size: (w.max(1), h.max(1)) };
            s.bind(cv)?;
            Ok(s)
        }
    }

    fn bind(&self, cv: &Canvas) -> windows::core::Result<()> {
        unsafe {
            let surf: IDXGISurface = self.swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let bmp = cv.dc.CreateBitmapFromDxgiSurface(&surf, Some(&props))?;
            cv.dc.SetTarget(&bmp);
            Ok(())
        }
    }

    /// Make room for a `w` x `h` frame. The buffer only grows (in 64 px steps) and shrinks only when far too big:
    /// a new buffer is empty until the next present, and a window that changes size every frame (the magnifier,
    /// the folding status island) blinked with each one. A window shows only its own size of the buffer.
    pub fn resize(&mut self, cv: &Canvas, w: u32, h: u32) -> windows::core::Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        let fits = w <= self.size.0 && h <= self.size.1;
        let far_too_big = self.size.0 > w * 2 + 256 || self.size.1 > h * 2 + 256;
        if fits && !far_too_big {
            return Ok(());
        }
        let step = |v: u32| v.div_ceil(64) * 64;
        let (nw, nh) = (step(w), step(h));
        unsafe {
            cv.dc.SetTarget(None);
            self.swap.ResizeBuffers(0, nw, nh, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.size = (nw, nh);
        self.bind(cv)
    }

    /// Show the frame (D3D11 keeps buffer 0 pointing at the current back buffer, so the binding stays valid).
    /// Show the frame. False when the graphics device is gone (driver update, GPU reset): everything must be
    /// made again on a new device.
    pub fn present(&self) -> bool {
        unsafe {
            // no wait for the vertical blank: DWM composes at its own pace, and the UI thread never stalls on a
            // present (a hidden or idle desktop can hold a vsync wait for 250 ms)
            let hr = self.swap.Present(0, DXGI_PRESENT(0));
            !(hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// The backdrop visual's whole call chain, on a window that is never shown (nothing appears on the screen).
    /// It needs Windows 11: there every call must succeed.
    #[test]
    fn backdrop_visual_is_made_and_shaped() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE, windows::core::w!("STATIC"), windows::core::w!(""), WS_POPUP, 0, 0, 200, 80, None, None, None, None).unwrap();
            let mut b = Backdrop::new(h).expect("backdrop visual (Windows 11)");
            let pill = Some((R::new(0.0, 0.0, 200.0, 54.0), 18.0));
            assert!(b.set(pill, 1.0));
            // the same shape again is no change: nothing is sent
            assert!(!b.set(pill, 1.0));
            // a radius wider than the shape is cut to a full pill
            assert!(b.set(Some((R::new(0.0, 0.0, 200.0, 20.0), 18.0)), 1.0));
            assert_eq!(b.last, Some((R::new(0.0, 0.0, 200.0, 20.0), 10.0, 1.0)));
            assert!(b.set(None, 1.0));
            b.commit();
            drop(b);
            let _ = DestroyWindow(h);
        }
        // only that it answers (the answer depends on the PC's settings)
        let _ = blur_allowed();
    }
}
