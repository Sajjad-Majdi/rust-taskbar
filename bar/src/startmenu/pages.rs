//! The panel and its pages as they stand on the screen: every visual the menu has, made once and kept. What the pages
//! show and what a click does is in `menu.rs`.
use super::edit::Edit;
use super::icons::{Icon, Pict, sign_icon};
use super::parts::*;
use super::popup::{shade_around, shade_picture};
use super::scene::*;
use super::text::{self, Label, Sty};
use rtbcore::startmenu::favs;
use crate::gfx::{C, R};
use rtbcore::startmenu::{CATS, Cat, Fav, Snapshot};
use windows::Graphics::Effects::IGraphicsEffectSource;
use windows::UI::Composition::*;
use windows::core::{HSTRING, Interface, Result, h};

pub const BACK: BtnLook = BtnLook { h: 30.0, pad: (11.0, 11.0), gap: 7.0, sign: 17.0, weight: 600, rad: 9.0, ink: |t| (t.tx, t.tx) };
const UNDO: BtnLook = BtnLook { h: 30.0, pad: (11.0, 11.0), gap: 7.0, sign: 17.0, weight: 600, rad: 9.0, ink: |t| (t.acc, t.acc) };
const SHOWALL: BtnLook = BtnLook { h: 30.0, pad: (11.0, 11.0), gap: 7.0, sign: 17.0, weight: 500, rad: 9.0, ink: |t| (t.tx2, t.tx2) };
const DONE: BtnLook = BtnLook { h: 30.0, pad: (16.0, 16.0), gap: 7.0, sign: 17.0, weight: 600, rad: 9.0, ink: |t| (t.acc_ink, t.acc_ink) };
const ALLB: BtnLook = BtnLook { h: 36.0, pad: (12.0, 13.0), gap: 9.0, sign: 17.0, weight: 600, rad: 11.0, ink: |t| (t.acc, t.tx) };

/// A button that is only a sign.
pub struct Sign {
    pub root: Node,
    pub back: Shape,
    pub icon: Icon,
    pub x: f32,
    pub y: f32,
    pub side: f32,
    pub size: f32,
}

impl Sign {
    pub fn new(cx: &Cx, name: &'static str, side: f32, size: f32, rad: f32, into: &VisualCollection) -> Result<Sign> {
        let k = &cx.k;
        let (root, c) = Node::group(k)?;
        into.InsertAtTop(&root.v)?;
        root.pivot(side / 2.0, side / 2.0);
        let mut back = Shape::new(k, rad, C(0.0, 0.0, 0.0, 0.0), None)?;
        back.n.to_wh(k, side, side, How::Now);
        c.InsertAtTop(&back.n.v)?;
        let icon = sign_icon(k, &cx.ic, name, cx.t.tx2)?;
        icon.place(side / 2.0, side / 2.0, size, How::Now);
        c.InsertAtTop(&icon.visual())?;
        Ok(Sign { root, back, icon, x: 0.0, y: 0.0, side, size })
    }
    pub fn at(&mut self, cx: &Cx, x: f32, y: f32) {
        (self.x, self.y) = (x, y);
        self.root.at(&cx.k, x, y);
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        self.root.go(&cx.k, P::S, if on { 0.955 } else { 1.0 }, if on { PRESS } else { LETGO });
    }
}

/// A list's own scroll bar.
pub struct Bar {
    root: ContainerVisual,
    shape: Shape,
    /// the list's right end, its top and height in the page
    pub x: f32,
    pub top: f32,
    h: f32,
    pub th: f32,
    pub on: bool,
    hot: bool,
}

impl Bar {
    fn new(cx: &Cx, s: &Scroll, x: f32, top: f32, into: &VisualCollection) -> Result<Bar> {
        let (k, z) = (&cx.k, &cx.z);
        let root = k.group()?;
        let mut shape = Shape::new(k, z.p(3.0), cx.t.tx2, None)?;
        shape.n.to_wh(k, z.p(5.0), 1.0, How::Now);
        shape.n.go(k, P::O, 0.0, How::Now);
        shape.n.at(k, z.p(6.0), 0.0);
        root.Children()?.InsertAtTop(&shape.n.v)?;
        into.InsertAtTop(&root)?;
        Ok(Bar { root, shape, x, top, h: s.h, th: 0.0, on: false, hot: false })
    }
    /// It stands somewhere else (the next `sync` puts it there).
    fn over(&mut self, x: f32) {
        if self.x != x {
            (self.x, self.th) = (x, 0.0);
        }
    }
    pub fn sync(&mut self, cx: &Cx, s: &Scroll) {
        let k = &cx.k;
        self.on = s.max > 2.0;
        if self.on {
            let th = (self.h * self.h / (self.h + s.max)).max(cx.z.p(34.0)).round();
            if th != self.th {
                self.th = th;
                self.shape.n.go(k, P::H, th, How::Now);
                let ok = || -> Result<()> {
                    let o: CompositionObject = s.set.cast()?;
                    let f = format!("Vector3({:.1}, {:.1} + {:.1} * s.y / Max(s.m, 1), 0)", self.x, self.top, self.h - th);
                    self.root.StartAnimation(h!("Offset"), &k.formula(&f, &[(h!("s"), &o)])?)
                };
                let _ = ok();
            }
        }
        self.look(cx);
    }
    fn look(&mut self, cx: &Cx) {
        let (k, z) = (&cx.k, &cx.z);
        self.shape.n.go(k, P::O, if !self.on { 0.0 } else if self.hot { 0.8 } else { 0.42 }, ease(250.0));
        self.shape.n.go(k, P::W, z.p(if self.hot { 8.0 } else { 5.0 }), ease(150.0));
        self.shape.n.go(k, P::X, z.p(if self.hot { 5.0 } else { 6.0 }), ease(150.0));
    }
    pub fn hot(&mut self, cx: &Cx, on: bool) {
        if self.hot != on {
            self.hot = on;
            self.look(cx);
        }
    }
    /// The thumb when the list is scrolled by `part` of its way, in the page.
    pub fn thumb(&self, cx: &Cx, part: f32) -> R {
        let y = self.top + (self.h - self.th) * part;
        R::new(self.x + cx.z.p(3.0), y, cx.z.p(12.0), self.th)
    }
    /// How far the list goes for one pixel of the thumb.
    pub fn ratio(&self, max: f32) -> f32 {
        max / (self.h - self.th).max(1.0)
    }
}

/// A heading's plain words.
fn heading(cx: &Cx, s: &str, x: f32, into: &VisualCollection) -> Result<Label> {
    let z = &cx.z;
    let mut l = Label::new(&cx.k, cx.t.tx)?;
    let lh = (1.33 * z.fs).round();
    l.set(&cx.k, s, &Sty::new(z.fs, 600, lh), 1e4);
    l.place(&cx.k, x, ((z.hd - lh) / 2.0).round(), How::Now);
    into.InsertAtTop(&l.pic.sprite)?;
    Ok(l)
}

// ---------------------------------------------------------------------------------------------------------------

/// The glass, its light, its shadow.
pub struct Panel {
    pub root: Node,
    shade: Pic,
    shade_o: Node,
    pub glass: Option<Node>,
    skin: Node,
    surf: Shape,
    glow: Option<(ShapeVisual, CompositionRadialGradientBrush, Vec<CompositionColorGradientStop>)>,
    edge: Option<(CompositionRadialGradientBrush, Vec<CompositionColorGradientStop>, Ink)>,
    pub cont: Node,
    pub cont_kids: VisualCollection,
    pub light: Light,
}

impl Panel {
    /// `behind`: the brush of the screen behind, blurred (None: opaque).
    pub fn new(cx: &Cx, behind: Option<&CompositionBrush>, into: &VisualCollection) -> Result<Panel> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let c = &k.comp;
        let rad = z.p(22.0);
        let (mut root, kids) = Node::group(k)?;
        into.InsertAtTop(&root.v)?;
        root.to_wh(k, z.w, z.h, How::Now);
        let mut shade = Pic::new(k, Some(t.shade[0].2.a(1.0)))?;
        let reach = shade_picture(cx, rad, &t.shade, &mut shade);
        let sprite = shade.sprite.clone();
        shade_around(cx, &sprite, &mut shade, reach, R::new(0.0, 0.0, z.w, z.h), How::Now);
        let (shade_o, sc) = Node::group(k)?;
        sc.InsertAtTop(&shade.sprite)?;
        kids.InsertAtTop(&shade_o.v)?;
        // (no opacity may stand above it: Windows then stops blurring)
        let glass = match behind {
            Some(b) => {
                let v = c.CreateSpriteVisual()?;
                v.SetBrush(b)?;
                v.SetSize(v2(z.w, z.h))?;
                let r = v2(rad, rad);
                v.SetClip(&c.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, z.w, z.h, r, r, r, r)?)?;
                kids.InsertAtTop(&v)?;
                Some(Node::new(&v)?)
            }
            None => None,
        };
        let (skin, sk) = Node::group(k)?;
        kids.InsertAtTop(&skin.v)?;
        let mut surf = Shape::new(k, rad, t.surf, None)?;
        surf.n.to_wh(k, z.w, z.h, How::Now);
        sk.InsertAtTop(&surf.n.v)?;
        // the accent shines up from the Start button; the edge is brightest above it
        let radial = |far: (f32, f32)| -> Result<(CompositionRadialGradientBrush, Vec<CompositionColorGradientStop>)> {
            let g = c.CreateRadialGradientBrush()?;
            g.SetMappingMode(CompositionMappingMode::Absolute)?;
            g.SetEllipseRadius(v2(far.0 * z.w, far.1 * z.h))?;
            let mut stops = vec![];
            for at in [0.0, 1.0] {
                let s = c.CreateColorGradientStopWithOffsetAndColor(at, color(t.acc(0.0)))?;
                g.ColorStops()?.Append(&s)?;
                stops.push(s);
            }
            Ok((g, stops))
        };
        let layer = |inset: f32| -> Result<(ShapeVisual, CompositionSpriteShape)> {
            let sv = c.CreateShapeVisual()?;
            sv.SetSize(v2(z.w, z.h))?;
            let g = c.CreateRoundedRectangleGeometry()?;
            g.SetOffset(v2(inset, inset))?;
            g.SetSize(v2(z.w - 2.0 * inset, z.h - 2.0 * inset))?;
            g.SetCornerRadius(v2(rad - inset, rad - inset))?;
            let s = c.CreateSpriteShapeWithGeometry(&g)?;
            sv.Shapes()?.Append(&s)?;
            sk.InsertAtTop(&sv)?;
            Ok((sv, s))
        };
        let glow = radial((0.46, 0.62)).ok();
        let glow = match glow {
            Some((g, st)) => {
                let (sv, s) = layer(0.0)?;
                s.SetFillBrush(&g)?;
                Some((sv, g, st))
            }
            None => None,
        };
        let line = z.hair();
        let (_, es) = layer(line / 2.0)?;
        es.SetStrokeThickness(line)?;
        let ink = Ink::new(k, t.edge2)?;
        let edge = match radial((0.7, 0.9)) {
            Ok((g, st)) => {
                es.SetStrokeBrush(&g)?;
                Some((g, st, ink))
            }
            Err(_) => {
                es.SetStrokeBrush(&ink.b)?;
                None
            }
        };
        let (cont, cont_kids) = Node::group(k)?;
        kids.InsertAtTop(&cont.v)?;
        let light = Light::new(k, z.w, z.h, z.p(13.0), line)?;
        cont_kids.InsertAtTop(&light.sv)?;
        let mut p = Panel { root, shade, shade_o, glass, skin, surf, glow, edge, cont, cont_kids, light };
        p.tint(cx, 0.0);
        p.low(cx);
        Ok(p)
    }
    /// The point of the panel's edge that is nearest to the Start button: it grows from there, and the light comes
    /// from a little beyond it.
    pub fn grow_from(&self, cx: &Cx, x: f32, y: f32) {
        let (w, h) = (cx.z.w, cx.z.h);
        self.root.pivot(x, y);
        let out = |v: f32, all: f32| if v <= 0.0 { -0.04 * all } else if v >= all { 1.04 * all } else { v };
        if let Some((_, g, _)) = &self.glow {
            let _ = g.SetEllipseCenter(v2(out(x, w), out(y, h)));
        }
        if let Some((g, ..)) = &self.edge {
            let _ = g.SetEllipseCenter(v2(x, y));
        }
    }
    fn fade(&mut self, cx: &Cx, o: f32, a: How, b: How) {
        let k = &cx.k;
        if let Some(g) = &mut self.glass {
            g.go(k, P::O, o, a);
        }
        self.skin.go(k, P::O, o, a);
        self.shade_o.go(k, P::O, o, a);
        self.cont.go(k, P::O, o, b);
    }
    pub fn low(&mut self, cx: &Cx) {
        self.fade(cx, 0.0, How::Now, How::Now);
        self.root.go(&cx.k, P::S, 0.965, How::Now);
    }
    pub fn up(&mut self, cx: &Cx, x: f32, y: f32) {
        let how = bez(300.0, 0.16, 1.18, 0.36, 1.0);
        self.fade(cx, 1.0, ease(90.0), ease(80.0));
        self.root.go(&cx.k, P::S, 1.0, how);
        self.root.to_xy(&cx.k, x, y, how);
    }
    /// Back to (x, y), a little nearer to the bar.
    pub fn down(&mut self, cx: &Cx, x: f32, y: f32) {
        let how = bez(130.0, 0.4, 0.0, 1.0, 1.0);
        self.fade(cx, 0.0, ease(130.0), ease(100.0));
        self.root.go(&cx.k, P::S, 0.965, how);
        self.root.to_xy(&cx.k, x, y, how);
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.surf.fill.go(k, t.surf, ms);
        self.shade.color(k, t.shade[0].2.a(1.0), 0.0);
        // (`ms` is 0 only when the panel is made: then nothing has moved yet and the colour is simply set)
        let to = |s: &CompositionColorGradientStop, c: C| {
            let _ = if ms <= 0.0 { s.SetColor(color(c)) } else { fade_color(k, s, c, if k.motion.get() { ms } else { 0.0 }) };
        };
        if let Some((_, _, s)) = &self.glow {
            s.iter().zip([t.acc(0.24), t.acc(0.0)]).for_each(|(s, c)| to(s, c));
        }
        if let Some((_, s, ink)) = &mut self.edge {
            s.iter().zip([t.edge1, t.edge2]).for_each(|(s, c)| to(s, c));
            ink.go(k, t.edge2, ms);
        }
    }
}

/// The screen behind, blurred by Windows, with its colours made stronger as on the page.
pub fn behind(cx: &Cx, hwnd: windows::Win32::Foundation::HWND, test: Option<C>) -> Result<CompositionBrush> {
    let c = &cx.k.comp;
    if let Some(t) = test {
        // CSS saturate(1.6)
        let s = 1.6;
        let m = |a: f32, b: f32, d: f32| (a * t.0 + b * t.1 + d * t.2).clamp(0.0, 1.0);
        let q = C(m(0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s), m(0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s), m(0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s), 1.0);
        return c.CreateColorBrushWithColor(color(q))?.cast();
    }
    unsafe {
        let on = windows::core::BOOL(1);
        windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd, windows::Win32::Graphics::Dwm::DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as *const _, 4)?;
    }
    let host = c.CreateHostBackdropBrush()?;
    let strong = || -> Result<CompositionBrush> {
        let src: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(h!("screen"))?.cast()?;
        let b = c.CreateEffectFactory(&super::effect::saturation(src, 1.6))?.CreateBrush()?;
        b.SetSourceParameter(h!("screen"), &host)?;
        b.cast()
    };
    strong().or_else(|_| host.cast())
}

// ---------------------------------------------------------------------------------------------------------------

pub struct Search {
    pub rise: Rise,
    plate: Shape,
    ring: Shape,
    icon: Icon,
    pub edit: Edit,
    ph: Label,
    pub clear: Sign,
    load: (ContainerVisual, Shape),
    pub loading: bool,
    has: bool,
    foc: bool,
    pub r: R,
}

impl Search {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<Search> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let (rise, c) = Rise::new(cx, 6.0)?;
        into.InsertAtTop(&rise.n.v)?;
        let r = R::new(z.pad, z.pad, z.w - 2.0 * z.pad, z.sh);
        let mut plate = Shape::new(k, z.p(15.0), t.fill, Some((z.hair(), t.line)))?;
        let mut ring = Shape::new(k, z.p(15.0), C(0.0, 0.0, 0.0, 0.0), Some(((1.5 * z.s).max(1.0), t.acc(0.62))))?;
        for s in [&mut plate, &mut ring] {
            s.n.at(k, r.x, r.y);
            s.n.to_wh(k, r.w, r.h, How::Now);
            c.InsertAtTop(&s.n.v)?;
        }
        ring.n.go(k, P::O, 0.0, How::Now);
        let icon = sign_icon(k, &cx.ic, "find", t.tx2)?;
        icon.place(r.x + z.p(18.0) + z.p(21.0) / 2.0, r.y + r.h / 2.0, z.p(21.0), How::Now);
        c.InsertAtTop(&icon.visual())?;
        let lh = z.sh;
        let left = z.p(52.0);
        let mut ph = Label::new(k, t.tx2)?;
        ph.set(k, "Search apps, files and settings", &Sty::new(z.sfs, 400, lh), r.w);
        ph.place(k, r.x + z.p(57.0), r.y, How::Now);
        c.InsertAtTop(&ph.pic.sprite)?;
        let st = Sty::new(z.sfs, 400, lh);
        let edit = Edit::new(cx, st, R::new(r.x + left, r.y, r.w - left - z.p(50.0), r.h), z.p(3.0), true, &c)?;
        let mut clear = Sign::new(cx, "x", z.p(38.0), z.p(16.0), z.p(11.0), &c)?;
        clear.at(cx, r.r() - z.p(46.0), r.y + ((r.h - z.p(38.0)) / 2.0).round());
        clear.root.go(k, P::O, 0.0, How::Now);
        clear.root.go(k, P::S, 0.5, How::Now);
        let line = k.group()?;
        line.SetSize(v2(r.w - 2.0 * z.p(18.0), z.p(2.0)))?;
        line.SetOffset(v3(r.x + z.p(18.0), r.b() - z.p(2.0)))?;
        line.SetClip(&k.comp.CreateInsetClip()?)?;
        line.SetOpacity(0.0)?;
        let mut bit = Shape::new(k, 1.0, t.acc, None)?;
        bit.n.to_wh(k, ((r.w - 2.0 * z.p(18.0)) * 0.3).round(), z.p(2.0), How::Now);
        line.Children()?.InsertAtTop(&bit.n.v)?;
        c.InsertAtTop(&line)?;
        Ok(Search { rise, plate, ring, icon, edit, ph, clear, load: (line, bit), loading: false, has: false, foc: false, r })
    }
    /// `foc`: letters go here (the ring); `has`: there is text.
    pub fn look(&mut self, cx: &Cx, foc: bool, has: bool) {
        let (k, z) = (&cx.k, &cx.z);
        if self.foc != foc {
            self.foc = foc;
            self.ring.n.go(k, P::O, foc as u8 as f32, ease(200.0));
            self.icon.ink(if foc { cx.t.acc } else { cx.t.tx2 }, 200.0);
        }
        if self.has != has {
            self.has = has;
            let how = bez(300.0, 0.3, 1.6, 0.5, 1.0);
            self.icon.place(self.r.x + z.p(18.0) + z.p(21.0) / 2.0, self.r.y + self.r.h / 2.0, z.p(21.0) * if has { 1.08 } else { 1.0 }, how);
            self.icon.turn(if has { -8.0 } else { 0.0 }, how);
            self.ph.pic.n.go(k, P::O, !has as u8 as f32, ease(if has { 40.0 } else { 140.0 }));
            let x = self.r.x + z.p(57.0);
            let y = self.ph.y;
            self.ph.place(k, x + if has { z.p(10.0) } else { 0.0 }, y, ease(200.0));
            self.clear.root.go(k, P::S, if has { 1.0 } else { 0.5 }, LETGO);
            self.clear.root.go(k, P::O, has as u8 as f32, ease(120.0));
        }
    }
    pub fn hover(&mut self, cx: &Cx, on: bool) {
        self.plate.fill.go(&cx.k, if on { cx.t.fill2 } else { cx.t.fill }, 160.0);
    }
    /// The thin line that runs while files are looked for.
    pub fn busy(&mut self, cx: &Cx, on: bool) {
        if self.loading == on {
            return;
        }
        self.loading = on;
        let k = &cx.k;
        let go = || -> Result<()> {
            let v = &self.load.1.n.v;
            let o: CompositionObject = v.cast()?;
            let f = k.comp.CreateScalarKeyFrameAnimation()?;
            f.InsertKeyFrame(1.0, on as u8 as f32)?;
            f.SetDuration(span(if k.motion.get() { 0.15 } else { 0.001 }))?;
            self.load.0.StartAnimation(h!("Opacity"), &f)?;
            if on && k.motion.get() {
                let w = self.load.0.Size()?.X;
                let a = k.comp.CreateScalarKeyFrameAnimation()?;
                let e = k.comp.CreateCubicBezierEasingFunction(v2(0.42, 0.0), v2(0.58, 1.0))?;
                a.InsertKeyFrame(0.0, -0.3 * w)?;
                a.InsertKeyFrameWithEasingFunction(1.0, w, &e)?;
                a.SetDuration(span(0.9))?;
                a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
                o.StartAnimation(h!("Offset.X"), &a)
            } else {
                o.StopAnimation(h!("Offset.X"))
            }
        };
        let _ = go();
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.plate.fill.go(k, t.fill, ms);
        self.plate.line(k, t.line, ms);
        self.ring.line(k, t.acc(0.62), ms);
        self.icon.ink(if self.foc { t.acc } else { t.tx2 }, ms);
        self.ph.pic.color(k, t.tx2, ms);
        self.clear.icon.ink(t.tx2, ms);
        self.load.1.fill.go(k, t.acc, ms);
        self.edit.tint(cx, ms);
    }
}

// ---------------------------------------------------------------------------------------------------------------

pub struct Foot {
    bg: Shape,
    top: Shape,
    pub allb: Btn,
    parts: [Node; 3],
    pub letters: Vec<(String, Icon, f32)>,
    letters_c: VisualCollection,
    pub lx: f32,
    pub lw: f32,
    dot: Shape,
    sep: Shape,
    pub gear: Sign,
    pub power: Sign,
    drop: Node,
    drop_plate: Shape,
    drop_sign: Icon,
    drop_label: Label,
    hot: bool,
    pub y: f32,
    /// which letter the list stands at, and which one is under the hand
    now: Option<usize>,
    on: Option<usize>,
    az: bool,
}

impl Foot {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<Foot> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let (mut root, c) = Node::group(k)?;
        into.InsertAtTop(&root.v)?;
        let y = z.h - z.ft;
        root.at(k, 0.0, y);
        // round only at the lower corners: it starts higher and is cut
        let cut = k.group()?;
        cut.SetSize(v2(z.w, z.ft))?;
        cut.SetClip(&k.comp.CreateInsetClip()?)?;
        let r = z.p(22.0);
        let mut bg = Shape::new(k, r, t.foot, None)?;
        bg.n.at(k, 0.0, -r);
        bg.n.to_wh(k, z.w, z.ft + r, How::Now);
        cut.Children()?.InsertAtTop(&bg.n.v)?;
        let mut top = Shape::new(k, 0.0, t.line, None)?;
        top.n.to_wh(k, z.w, z.hair(), How::Now);
        cut.Children()?.InsertAtTop(&top.n.v)?;
        c.InsertAtTop(&cut)?;
        let mut parts = vec![];
        let mut kids = vec![];
        for _ in 0..3 {
            let (n, k) = Node::group(k)?;
            c.InsertAtTop(&n.v)?;
            parts.push(n);
            kids.push(k);
        }
        let mid = |h: f32| z.hair() + ((z.ft - z.hair() - h) / 2.0).round();
        let mut allb = Btn::new(cx, Some("grid"), Some("All apps"), &ALLB, Some(t.fill), &kids[0])?;
        allb.at(cx, z.p(14.0), mid(allb.h));
        let icons = z.p(12.0) + 2.0 * z.ib + z.p(4.0);
        let ix = z.w - z.p(14.0) - icons;
        let lx = allb.x + allb.w + z.p(8.0);
        let lw = ix - z.p(12.0) - lx;
        let mut dot = Shape::new(k, z.p(2.0), t.acc, None)?;
        dot.n.to_wh(k, z.p(12.0), z.p(3.0), How::Now);
        dot.n.at(k, lx, z.ft - z.p(9.0) - z.p(3.0));
        dot.n.go(k, P::O, 0.0, How::Now);
        kids[1].InsertAtTop(&dot.n.v)?;
        let mut sep = Shape::new(k, 0.0, t.line, None)?;
        sep.n.at(k, ix, mid(z.ib) + z.p(9.0));
        sep.n.to_wh(k, z.hair(), z.ib - 2.0 * z.p(9.0), How::Now);
        kids[2].InsertAtTop(&sep.n.v)?;
        let mut gear = Sign::new(cx, "gear", z.ib, z.p(20.0), z.p(12.0), &kids[2])?;
        gear.at(cx, ix + z.p(12.0), mid(z.ib));
        let mut power = Sign::new(cx, "power", z.ib, z.p(20.0), z.p(12.0), &kids[2])?;
        power.at(cx, ix + z.p(12.0) + z.ib + z.p(4.0), mid(z.ib));
        // the remove area
        let (mut drop, dc) = Node::group(k)?;
        c.InsertAtTop(&drop.v)?;
        let (dw, dh) = (z.w - 2.0 * z.p(12.0), z.ft - z.hair() - 2.0 * z.p(8.0));
        let mut drop_plate = Shape::new(k, z.p(14.0), t.danger_on_pop(0.13), Some((1.6 * z.s, t.danger.a(0.55))))?;
        drop_plate.n.to_wh(k, dw, dh, How::Now);
        dc.InsertAtTop(&drop_plate.n.v)?;
        let drop_sign = sign_icon(k, &cx.ic, "x", t.danger)?;
        dc.InsertAtTop(&drop_sign.visual())?;
        let drop_label = Label::new(k, t.tx)?;
        dc.InsertAtTop(&drop_label.pic.sprite)?;
        drop.at(k, z.p(12.0), z.hair() + z.p(8.0) + z.p(10.0));
        drop.go(k, P::O, 0.0, How::Now);
        let [a, b, d]: [Node; 3] = parts.try_into().map_err(|_| windows::core::Error::empty())?;
        let mut f = Foot { bg, top, allb, parts: [a, b, d], letters: vec![], letters_c: kids[1].clone(), lx, lw, dot, sep, gear, power, drop, drop_plate, drop_sign, drop_label, hot: false, y, now: None, on: None, az: false };
        f.say(cx, "Remove from favourites");
        Ok(f)
    }
    fn say(&mut self, cx: &Cx, s: &str) {
        let (k, z) = (&cx.k, &cx.z);
        let lh = (1.33 * z.fs).round();
        self.drop_label.set(k, s, &Sty::new(z.fs, 400, lh), 1e4);
        let (dw, dh) = (z.w - 2.0 * z.p(12.0), z.ft - z.hair() - 2.0 * z.p(8.0));
        let i = z.p(19.0);
        let x = ((dw - i - z.p(10.0) - self.drop_label.w) / 2.0).round();
        self.drop_sign.place(x + i / 2.0, dh / 2.0, i * if self.hot { 1.25 } else { 1.0 }, bez(250.0, 0.3, 1.7, 0.5, 1.0));
        self.drop_label.place(k, x + i + z.p(10.0), ((dh - lh) / 2.0).round(), How::Now);
    }
    /// The letters that some app starts with.
    pub fn set_letters(&mut self, cx: &Cx, l: &[String]) -> Result<()> {
        if self.letters.iter().map(|x| &x.0).eq(l.iter()) {
            return Ok(());
        }
        for (_, i, _) in self.letters.drain(..) {
            let _ = self.letters_c.Remove(&i.visual());
        }
        let w = self.lw / l.len().max(1) as f32;
        for (i, s) in l.iter().enumerate() {
            let ic = Icon::new(&cx.k, &cx.ic, Pict::Letter(s.clone()), false, Some(cx.t.tx2))?;
            self.letters_c.InsertAtTop(&ic.visual())?;
            self.letters.push((s.clone(), ic, w * i as f32));
        }
        (self.now, self.on) = (None, None);
        for i in 0..self.letters.len() {
            self.letter(cx, i);
        }
        Ok(())
    }
    pub fn letter_w(&self) -> f32 {
        self.lw / self.letters.len().max(1) as f32
    }
    fn letter(&self, cx: &Cx, i: usize) {
        let z = &cx.z;
        let Some((_, ic, x)) = self.letters.get(i) else { return };
        let on = self.on == Some(i);
        let near = self.on.is_some_and(|o| o.abs_diff(i) == 1);
        let grow = if on { 1.28 } else if near { 1.12 } else { 1.0 };
        // (the picture's box is twice the type's size)
        ic.place(self.lx + x + self.letter_w() / 2.0, z.hair() + (z.ft - z.hair()) / 2.0, 2.0 * 1.02 * z.fs * grow, bez(200.0, 0.3, 1.6, 0.5, 1.0));
        let now = self.az && self.now == Some(i);
        ic.ink(if on { cx.t.tx } else if now { cx.t.acc } else { cx.t.tx2 }, 150.0);
    }
    pub fn touch_letter(&mut self, cx: &Cx, on: Option<usize>) {
        let old = std::mem::replace(&mut self.on, on);
        let (a, b) = (old.unwrap_or(usize::MAX - 9), on.unwrap_or(usize::MAX - 9));
        for i in 0..self.letters.len() {
            if i.abs_diff(a) <= 1 || i.abs_diff(b) <= 1 {
                self.letter(cx, i);
            }
        }
    }
    /// The list stands at this letter; the mark under it is seen only in the A to Z list.
    pub fn stand(&mut self, cx: &Cx, now: Option<usize>, az: bool) {
        if self.now == now && self.az == az {
            return;
        }
        let first = !self.az;
        let old = self.now;
        (self.now, self.az) = (now, az);
        for i in [old, now].into_iter().flatten() {
            self.letter(cx, i);
        }
        if let Some((_, _, x)) = now.and_then(|i| self.letters.get(i)) {
            let x = (self.lx + x + self.letter_w() / 2.0 - cx.z.p(12.0) / 2.0).round();
            self.dot.n.go(&cx.k, P::X, x, if first { How::Now } else { bez(280.0, 0.2, 1.2, 0.35, 1.0) });
        }
        self.dot.n.go(&cx.k, P::O, (az && now.is_some()) as u8 as f32, ease(150.0));
    }
    pub fn buttons(&mut self, cx: &Cx, all: bool, set: bool, power: bool) {
        let t = &cx.t;
        if let Some(b) = &mut self.allb.back {
            b.fill.go(&cx.k, if all { t.acc(0.22) } else { t.fill }, 200.0);
        }
        self.gear.back.fill.go(&cx.k, t.acc(if set { 0.24 } else { 0.0 }), 200.0);
        self.power.back.fill.go(&cx.k, t.acc(if power { 0.24 } else { 0.0 }), 200.0);
    }
    /// Something is carried: the row becomes the place to drop what shall go.
    pub fn carry(&mut self, cx: &Cx, words: Option<&str>) {
        let (k, z) = (&cx.k, &cx.z);
        let on = words.is_some();
        if let Some(w) = words {
            self.say(cx, w);
        }
        for p in &mut self.parts {
            p.go(k, P::O, !on as u8 as f32, ease(130.0));
            p.go(k, P::Y, if on { -z.p(8.0) } else { 0.0 }, bez(260.0, 0.2, 1.1, 0.35, 1.0));
        }
        self.drop.go(k, P::O, on as u8 as f32, ease(150.0));
        self.drop.go(k, P::Y, z.hair() + z.p(8.0) + if on { 0.0 } else { z.p(10.0) }, bez(260.0, 0.2, 1.1, 0.35, 1.0));
        self.heat(cx, false);
    }
    pub fn heat(&mut self, cx: &Cx, hot: bool) {
        if self.hot != hot {
            self.hot = hot;
            self.drop_plate.fill.go(&cx.k, cx.t.danger_on_pop(if hot { 0.34 } else { 0.13 }), 150.0);
            let s = self.drop_label.text.clone();
            self.say(cx, &s);
        }
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.bg.fill.go(k, t.foot, ms);
        self.top.fill.go(k, t.line, ms);
        self.sep.fill.go(k, t.line, ms);
        self.dot.fill.go(k, t.acc, ms);
        self.allb.tint(cx, ms);
        self.gear.icon.ink(t.tx2, ms);
        self.power.icon.ink(t.tx2, ms);
        self.drop_plate.fill.go(k, t.danger_on_pop(0.13), ms);
        self.drop_plate.line(k, t.danger.a(0.55), ms);
        self.drop_sign.ink(t.danger, ms);
        self.drop_label.pic.color(k, t.tx, ms);
        for i in 0..self.letters.len() {
            self.letter(cx, i);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the pages

/// A page (or a part of one) that comes and goes.
pub struct Page {
    pub n: Node,
    pub c: VisualCollection,
    fy: f32,
    pub on: bool,
}

impl Page {
    fn new(cx: &Cx, fy: f32, into: &VisualCollection) -> Result<Page> {
        let (mut n, c) = Node::group(&cx.k)?;
        into.InsertAtTop(&n.v)?;
        n.go(&cx.k, P::O, 0.0, How::Now);
        n.go(&cx.k, P::Y, fy, How::Now);
        n.show(false);
        Ok(Page { n, c, fy, on: false })
    }
    pub fn show(&mut self, cx: &Cx, on: bool) {
        if self.on == on {
            return;
        }
        self.on = on;
        let k = &cx.k;
        if on {
            self.n.show(true);
            self.n.go(k, P::O, 1.0, ease(160.0).after(30.0));
            self.n.go(k, P::Y, 0.0, PAGE);
        } else {
            self.n.go(k, P::O, 0.0, ease(60.0));
            self.n.go(k, P::Y, self.fy, ease(120.0));
        }
    }
}

pub struct Home {
    pub p: Page,
    pub fav: Scroll,
    pub grp: Scroll,
    lfav: Node,
    lgrp: Node,
    gfav: Node,
    ggrp: Node,
    pub tiles: Vec<Tile>,
    pub inside: Vec<Tile>,
    heads: [Rise; 2],
    words: [Label; 2],
    pub back: Btn,
    pub name: Edit,
    name_plate: Shape,
    name_ring: Shape,
    pub add: Sign,
    pub undo: [Btn; 2],
    pub showall: Btn,
    pub rows: Vec<RecRow>,
    rows_c: VisualCollection,
    none: (Node, Icon, Label),
    pub bars: [Bar; 2],
    /// the line between Recent and the favourites, and its grip
    line: Shape,
    grip: Shape,
}

impl Home {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<Home> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let p = Page::new(cx, -z.p(10.0), into)?;
        let (gw, gh, fx, fw) = (z.gw(), z.gh, z.fx, z.rw);
        // the groups' layer over the favourites': a group opens out of its tile
        let mut lists = vec![];
        for _ in 0..2 {
            let (mut n, c) = Node::group(k)?;
            n.at(k, fx, z.hd);
            // (as wide as it can get)
            let s = Scroll::new(k, z.bw + z.p(8.0), gh, z.p(18.0))?;
            c.InsertAtTop(&s.n.v)?;
            p.c.InsertAtTop(&n.v)?;
            lists.push((n, s, c));
        }
        let (ggrp, grp, gc) = lists.pop().unwrap();
        let (gfav, fav, fc) = lists.pop().unwrap();
        let bars = [Bar::new(cx, &fav, gw, 0.0, &fc)?, Bar::new(cx, &grp, gw, 0.0, &gc)?];
        let (h1, c1) = Rise::new(cx, 5.0)?;
        let (h2, c2) = Rise::new(cx, 5.0)?;
        p.c.InsertAtTop(&h1.n.v)?;
        p.c.InsertAtTop(&h2.n.v)?;
        let (lfav, lc) = Node::group(k)?;
        let (mut lgrp, gc) = Node::group(k)?;
        c1.InsertAtTop(&lfav.v)?;
        c1.InsertAtTop(&lgrp.v)?;
        lgrp.go(k, P::O, 0.0, How::Now);
        lgrp.go(k, P::X, z.p(12.0), How::Now);
        lgrp.show(false);
        let w1 = heading(cx, "Favourites", z.p(12.0), &lc)?;
        let w2 = heading(cx, "Recent", z.p(12.0), &c2)?;
        let mut back = Btn::new(cx, Some("back"), None, &BtnLook { pad: (7.0, 7.0), ..BACK }, None, &gc)?;
        back.at(cx, 0.0, ((z.hd - back.h) / 2.0).round());
        let nr = R::new(back.w, ((z.hd - z.p(32.0)) / 2.0).round(), z.p(260.0), z.p(32.0));
        let mut name_plate = Shape::new(k, z.p(9.0), t.fill.a(0.0), None)?;
        let mut name_ring = Shape::new(k, z.p(9.0), C(0.0, 0.0, 0.0, 0.0), Some(((1.6 * z.s).max(1.0), t.acc(0.7))))?;
        for s in [&mut name_plate, &mut name_ring] {
            s.n.at(k, nr.x, nr.y);
            s.n.to_wh(k, nr.w, nr.h, How::Now);
            gc.InsertAtTop(&s.n.v)?;
        }
        name_ring.n.go(k, P::O, 0.0, How::Now);
        let name = Edit::new(cx, Sty::new(z.fs, 600, nr.h), nr, z.p(7.0), false, &gc)?;
        let mut add = Sign::new(cx, "plus", z.p(32.0), z.p(18.0), z.p(10.0), &c1)?;
        add.at(cx, fx + gw - z.p(4.0) - z.p(32.0), ((z.hd - z.p(32.0)) / 2.0).round());
        let hy = ((z.hd - z.p(30.0)) / 2.0).round();
        let mut u1 = Btn::new(cx, Some("undo"), Some("Undo"), &UNDO, None, &c1)?;
        u1.at(cx, fx + gw - z.p(42.0) - u1.w, hy);
        let mut u2 = Btn::new(cx, Some("undo"), Some("Undo"), &UNDO, None, &c2)?;
        u2.at(cx, fw - z.p(4.0) - u2.w, hy);
        for u in [&mut u1, &mut u2] {
            undo_look(cx, u, false);
        }
        let mut showall = Btn::new(cx, None, Some("Show all"), &SHOWALL, None, &c2)?;
        showall.at(cx, fw - showall.w, hy);
        let (mut rn, rows_c) = Node::group(k)?;
        rn.at(k, 0.0, z.hd);
        p.c.InsertAtTop(&rn.v)?;
        // "Nothing recent"
        let (mut nn, nc) = Node::group(k)?;
        let i = sign_icon(k, &cx.ic, "clock", t.tx2)?;
        let mut l = Label::new(k, t.tx2)?;
        let lh = (1.33 * z.fs).round();
        l.set(k, "Nothing recent", &Sty::new(z.fs, 400, lh).center(), fw);
        let all = z.p(34.0) + z.p(12.0) + lh;
        let y = ((z.bh - all) / 2.0).round();
        i.place(fw / 2.0, y + z.p(34.0) / 2.0, z.p(34.0), How::Now);
        i.fade(0.7, How::Now);
        l.place(k, 0.0, y + z.p(46.0), How::Now);
        nc.InsertAtTop(&i.visual())?;
        nc.InsertAtTop(&l.pic.sprite)?;
        nn.go(k, P::O, 0.0, How::Now);
        p.c.InsertAtTop(&nn.v)?;
        let line = Shape::new(k, z.hair() / 2.0, t.line, None)?;
        let grip = Shape::new(k, z.p(2.0), t.tx2, None)?;
        p.c.InsertAtTop(&line.n.v)?;
        p.c.InsertAtTop(&grip.n.v)?;
        let mut h = Home { p, fav, grp, lfav, lgrp, gfav, ggrp, tiles: vec![], inside: vec![], heads: [h1, h2], words: [w1, w2], back, name, name_plate, name_ring, add, undo: [u1, u2], showall, rows: vec![], rows_c, none: (nn, i, l), bars, line, grip };
        h.stand(cx);
        h.hold_line(cx, 0);
        h.opened(cx, false, None);
        Ok(h)
    }

    /// Everything beside the tiles where the line between Recent and the favourites puts it.
    pub fn stand(&mut self, cx: &Cx) {
        let (k, z) = (&cx.k, &cx.z);
        let (gw, fx, rw) = (z.gw(), z.fx, z.rw);
        self.gfav.to_xy(k, fx, z.hd, How::Now);
        self.ggrp.to_xy(k, fx, z.hd, How::Now);
        let on = self.lgrp.to(P::O) > 0.0;
        self.lfav.go(k, P::X, fx - if on { z.p(12.0) } else { 0.0 }, How::Now);
        self.lgrp.go(k, P::X, fx + if on { 0.0 } else { z.p(12.0) }, How::Now);
        let y = self.add.y;
        self.add.at(cx, fx + gw - z.p(4.0) - z.p(32.0), y);
        let [u1, u2] = &mut self.undo;
        for (u, x) in [(u1, fx + gw - z.p(42.0)), (u2, rw - z.p(4.0))] {
            let (x, y) = (x - u.w, u.y);
            u.at(cx, x, y);
        }
        let (x, y) = (rw - self.showall.w, self.showall.y);
        self.showall.at(cx, x, y);
        self.rows.iter_mut().for_each(|r| r.wide(cx, rw));
        let (_, i, l) = &mut self.none;
        let lh = (1.33 * z.fs).round();
        let y = ((z.bh - z.p(46.0) - lh) / 2.0).round();
        i.place(rw / 2.0, y + z.p(34.0) / 2.0, z.p(34.0), How::Now);
        l.set(k, "Nothing recent", &Sty::new(z.fs, 400, lh).center(), (rw / 8.0).floor() * 8.0);
        l.place(k, 0.0, y + z.p(46.0), How::Now);
        self.bars.iter_mut().for_each(|b| b.over(gw));
        self.bars[0].sync(cx, &self.fav);
        self.bars[1].sync(cx, &self.grp);
        let x = rw + (z.gap / 2.0).round();
        self.line.n.to_xy(k, x, z.hd + z.p(6.0), How::Now);
        self.line.n.to_wh(k, z.hair(), z.gh - z.p(12.0), How::Now);
        self.grip.n.to_wh(k, z.p(4.0), z.p(44.0), How::Now);
        self.grip.n.pivot(z.p(4.0) / 2.0, z.p(44.0) / 2.0);
        self.grip.n.to_xy(k, x - z.p(2.0) + (z.hair() / 2.0).floor(), z.hd + ((z.gh - z.p(44.0)) / 2.0).round(), How::Now);
    }
    /// The grip of the line: 0 at rest, 1 the pointer is on it, 2 held.
    pub fn hold_line(&mut self, cx: &Cx, how: u8) {
        let (k, t) = (&cx.k, &cx.t);
        self.grip.n.go(k, P::O, [0.4, 1.0, 1.0][how as usize], ease(150.0));
        self.grip.n.go(k, P::S, [1.0, 1.15, 1.3][how as usize], LETGO);
        self.grip.fill.go(k, if how > 0 { t.acc } else { t.tx2 }, 150.0);
        self.line.fill.go(k, if how > 0 { t.acc(0.5) } else { t.line }, 150.0);
    }

    /// The page of a group is open, or not. `out_of`: the middle of its tile.
    pub fn opened(&mut self, cx: &Cx, on: bool, out_of: Option<(f32, f32)>) {
        let (k, z) = (&cx.k, &cx.z);
        if let Some((x, y)) = out_of {
            self.ggrp.pivot(x, y);
            self.gfav.pivot(x, y);
        }
        let how = bez(300.0, 0.16, 1.1, 0.36, 1.0);
        self.gfav.go(k, P::O, !on as u8 as f32, ease(130.0));
        self.gfav.go(k, P::S, if on { 1.12 } else { 1.0 }, how);
        self.ggrp.go(k, P::O, on as u8 as f32, ease(130.0));
        self.ggrp.go(k, P::S, if on { 1.0 } else { 0.72 }, how);
        self.lfav.go(k, P::O, !on as u8 as f32, ease(130.0));
        self.lfav.go(k, P::X, z.fx - if on { z.p(12.0) } else { 0.0 }, ease(240.0));
        if on {
            self.lgrp.show(true);
        }
        self.lgrp.go(k, P::O, on as u8 as f32, ease(130.0));
        self.lgrp.go(k, P::X, z.fx + if on { 0.0 } else { z.p(12.0) }, ease(240.0));
        self.add.root.go(k, P::O, !on as u8 as f32, ease(140.0));
    }
    pub fn name_look(&mut self, cx: &Cx, hover: bool) {
        self.name_plate.fill.go(&cx.k, if hover { cx.t.fill } else { cx.t.fill.a(0.0) }, 160.0);
        self.name_ring.n.go(&cx.k, P::O, self.name.focus as u8 as f32, ease(160.0));
    }
    pub fn rises(&mut self) -> Vec<&mut Rise> {
        let mut v: Vec<&mut Rise> = self.heads.iter_mut().collect();
        v.extend(self.tiles.iter_mut().map(|t| &mut t.rise));
        v.extend(self.rows.iter_mut().map(|t| &mut t.rise));
        v
    }

    /// The tiles of a grid as the list says; new ones appear, others glide. `drop_at`: a new one comes from there.
    pub fn grid(&mut self, cx: &Cx, group: bool, list: &[Fav], name: &dyn Fn(&str) -> String, add: bool, drop_at: Option<(f32, f32)>, seen: bool) -> Result<()> {
        let z = &cx.z;
        let (tiles, sc) = if group { (&mut self.inside, &mut self.grp) } else { (&mut self.tiles, &mut self.fav) };
        let into = sc.body.Children()?;
        let (cells, rows) = favs::pack(list, z.cols);
        let keys: Vec<String> = if list.is_empty() && add { vec!["+".into()] } else { list.iter().map(tile_key).collect() };
        let mut i = 0;
        while i < tiles.len() {
            if keys.contains(&tiles[i].key) {
                i += 1;
                continue;
            }
            let mut t = tiles.remove(i);
            let root = Visual2::of(&t.root);
            let mut wrap = std::mem::replace(&mut t.wrap, Node::group(&cx.k)?.0);
            leave(cx, &mut wrap, root, (t, ()));
        }
        for (i, key) in keys.iter().enumerate() {
            let c = cells.get(i).copied().unwrap_or(favs::Cell { col: 0, row: 0, w: 1, h: 1 });
            let (x, y, w, h) = (c.col as f32 * z.cw, c.row as f32 * z.ch, c.w as f32 * z.cw, c.h as f32 * z.ch);
            // (the same key twice in a list: the second one gets its own tile)
            let at = tiles[i..].iter().position(|t| t.key == *key).map(|a| a + i);
            let fresh = at.is_none();
            let at = match at {
                Some(a) => a,
                None => {
                    tiles.push(Tile::new(cx, key, &into)?);
                    tiles.len() - 1
                }
            };
            tiles.swap(at, i);
            let t = &mut tiles[i];
            let how = if fresh { How::Now } else { GROUP };
            match list.get(i) {
                None => t.set(cx, Face::Add, w, h, how)?,
                Some(Fav::App(id)) => t.set(cx, Face::App { id, name: &name(id) }, w, h, how)?,
                Some(Fav::Group(g)) => {
                    let (gw, gh) = favs::dense(g.size);
                    let small = g.size == 1;
                    t.set(cx, Face::Group { name: &g.name, grid: Grid { small, cols: gw, rows: gh, card: false }, list: shows(&g.ids, gw * gh, small, true, name) }, w, h, how)?;
                }
            }
            t.rise.step = 4.0 - (c.row as f32).min(3.0);
            if fresh {
                if !seen {
                    t.rise.low(cx);
                }
                if let Some((dx, dy)) = drop_at {
                    t.root.at(&cx.k, dx, dy);
                } else {
                    t.root.at(&cx.k, x, y);
                    t.wrap.start(&cx.k, P::O, Some(0.0), 1.0, ease(160.0));
                    t.wrap.start(&cx.k, P::S, Some(0.5), 1.0, GONE);
                }
            }
            (t.x, t.y) = (x, y);
            t.root.to_xy(&cx.k, x, y, if t.plate.is_some() { GROUP } else { TILE });
        }
        sc.len(&cx.k, rows as f32 * z.ch);
        let b = &mut self.bars[group as usize];
        b.sync(cx, if group { &self.grp } else { &self.fav });
        Ok(())
    }

    /// Only the places (while something is carried); `held`: the tile that is carried itself.
    pub fn cells(&mut self, cx: &Cx, group: bool, list: &[Fav], held: Option<&str>) {
        let z = &cx.z;
        let (cells, rows) = favs::pack(list, z.cols);
        let tiles = if group { &mut self.inside } else { &mut self.tiles };
        for (f, c) in list.iter().zip(&cells) {
            let key = tile_key(f);
            if let Some(t) = tiles.iter_mut().find(|t| t.key == key) {
                (t.x, t.y) = (c.col as f32 * z.cw, c.row as f32 * z.ch);
                if held != Some(key.as_str()) {
                    t.root.to_xy(&cx.k, t.x, t.y, if t.plate.is_some() { GROUP } else { TILE });
                }
            }
        }
        let sc = if group { &mut self.grp } else { &mut self.fav };
        sc.len(&cx.k, rows as f32 * z.ch);
        self.bars[group as usize].sync(cx, if group { &self.grp } else { &self.fav });
    }

    /// The first ones of Recent.
    pub fn recent(&mut self, cx: &Cx, list: &[RecItem], seen: bool) -> Result<()> {
        let z = &cx.z;
        let show = &list[..list.len().min(z.rows)];
        let mut i = 0;
        while i < self.rows.len() {
            if show.iter().any(|r| r.key == self.rows[i].key) {
                i += 1;
                continue;
            }
            let mut r = self.rows.remove(i);
            let root = Visual2::of(&r.root);
            let mut wrap = std::mem::replace(&mut r.wrap, Node::group(&cx.k)?.0);
            leave(cx, &mut wrap, root, r);
        }
        for (i, r) in show.iter().enumerate() {
            let at = match self.rows[i..].iter().position(|x| x.key == r.key).map(|a| a + i) {
                Some(a) => a,
                None => {
                    let mut n = r.row(cx, z.rw, false, &self.rows_c)?;
                    n.root.at(&cx.k, 0.0, i as f32 * z.fr);
                    if !seen {
                        n.rise.low(cx);
                    }
                    n.wrap.start(&cx.k, P::O, Some(0.0), 1.0, ease(160.0));
                    n.wrap.start(&cx.k, P::S, Some(0.5), 1.0, GONE);
                    self.rows.push(n);
                    self.rows.len() - 1
                }
            };
            self.rows.swap(at, i);
            let x = &mut self.rows[i];
            if !x.err {
                x.sub(cx, &r.sub(false));
            }
            x.rise.step = 4.0 - (i / 2) as f32;
            x.y = i as f32 * z.fr;
            x.root.go(&cx.k, P::Y, x.y, TILE);
        }
        self.none.0.go(&cx.k, P::O, list.is_empty() as u8 as f32, ease(250.0));
        Ok(())
    }

    fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.words.iter_mut().for_each(|w| w.pic.color(k, t.tx, ms));
        self.tiles.iter_mut().chain(&mut self.inside).for_each(|x| x.tint(cx, ms));
        self.rows.iter_mut().for_each(|r| r.tint(cx, ms));
        self.undo.iter_mut().for_each(|b| b.tint(cx, ms));
        self.showall.tint(cx, ms);
        self.back.tint(cx, ms);
        self.add.icon.ink(t.tx2, ms);
        self.name.tint(cx, ms);
        self.name_ring.line(k, t.acc(0.7), ms);
        self.none.1.ink(t.tx2, ms);
        self.none.2.pic.color(k, t.tx2, ms);
        self.bars.iter_mut().for_each(|b| b.shape.fill.go(k, t.tx2, ms));
        self.line.fill.go(k, t.line, ms);
        self.grip.fill.go(k, t.tx2, ms);
    }
}

pub fn undo_look(cx: &Cx, b: &mut Btn, on: bool) {
    b.root.go(&cx.k, P::O, on as u8 as f32, ease(150.0));
    b.root.go(&cx.k, P::X, b.x + if on { 0.0 } else { cx.z.p(8.0) }, ease(250.0));
}

pub fn tile_key(f: &Fav) -> String {
    match f {
        Fav::App(id) => format!("a:{id}"),
        Fav::Group(g) => format!("g:{}", g.key),
    }
}

/// A line of Recent with its words worked out.
#[derive(Clone, Debug, PartialEq)]
pub struct RecItem {
    pub key: String,
    pub r: rtbcore::startmenu::Recent,
    pub when: String,
    pub day: super::when::Day,
}

impl RecItem {
    /// `page`: it stands under a heading that may say the time already.
    pub fn sub(&self, page: bool) -> String {
        let what = match &self.r.kind {
            _ if self.r.fresh => "Recently added",
            rtbcore::startmenu::RecentKind::App(_) => "App",
            _ => &self.r.place,
        };
        let said = page && super::when::DAYS.iter().any(|d| d.0 == self.day && d.1 == self.when);
        match (said || self.when.is_empty(), what.is_empty()) {
            (true, _) => what.to_string(),
            (_, true) => self.when.clone(),
            _ => format!("{what}, {}", self.when),
        }
    }
    fn row(&self, cx: &Cx, w: f32, page: bool, into: &VisualCollection) -> Result<RecRow> {
        use rtbcore::startmenu::RecentKind;
        let (app, folder) = match &self.r.kind {
            RecentKind::App(id) => (Some(id.as_str()), false),
            RecentKind::File { folder, .. } => (None, *folder),
        };
        RecRow::new(cx, &self.key, app, &self.r.name, folder, &self.sub(page), self.r.fresh, w, into)
    }
}

// ---------------------------------------------------------------------------------------------------------------

pub struct Sec {
    pub letter: String,
    pub y: f32,
    pub first: usize,
    pub n: usize,
}

pub struct Card {
    pub cat: Cat,
    pub root: Node,
    pub plate: Plate,
    name: Label,
    pub x: f32,
    pub y: f32,
}

pub struct All {
    pub p: Page,
    pub back: Btn,
    seg: Node,
    seg_plate: Shape,
    seg_thumb: Shape,
    seg_words: [Label; 2],
    pub sx: f32,
    pub sy: f32,
    pub done: Btn,
    pub undo: Btn,
    panes: [Node; 3],
    pub list: Scroll,
    pub secs: Vec<Sec>,
    heads: Vec<Label>,
    pub rows: Vec<AppRow>,
    pub cards: Vec<Card>,
    cards_c: VisualCollection,
    pub det: Scroll,
    pub drows: Vec<AppRow>,
    pub bars: [Bar; 2],
    pub choose: bool,
}

/// The letter an app stands under.
pub fn letter_of(name: &str) -> String {
    let Some(c) = name.trim().chars().next() else { return "#".into() };
    match c.to_uppercase().next().unwrap_or(c) {
        c @ 'A'..='Z' => c.to_string(),
        'آ' | 'أ' | 'إ' => "ا".into(),
        c if c.is_alphabetic() => c.to_string(),
        _ => "#".into(),
    }
}

/// '#', A to Z, then the other alphabets.
fn letter_rank(l: &str) -> (u8, &str) {
    match l.as_bytes().first() {
        Some(b'#') => (0, l),
        Some(b'A'..=b'Z') => (1, l),
        _ => (2, l),
    }
}

impl All {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<All> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let p = Page::new(cx, z.p(16.0), into)?;
        let gh = z.gh;
        let hy = ((z.hd - z.p(30.0)) / 2.0).round();
        let mut back = Btn::new(cx, Some("back"), Some("All apps"), &BACK, None, &p.c)?;
        back.at(cx, 0.0, hy);
        // the switch
        let (sw, sh) = (z.p(204.0), z.p(32.0));
        let (sx, sy) = (z.bw - sw, ((z.hd - sh) / 2.0).round());
        let (mut seg, sc) = Node::group(k)?;
        p.c.InsertAtTop(&seg.v)?;
        seg.at(k, sx, sy);
        let mut seg_plate = Shape::new(k, z.p(10.0), t.fill, None)?;
        seg_plate.n.to_wh(k, sw, sh, How::Now);
        let mut seg_thumb = Shape::new(k, z.p(8.0), t.fill2, Some((z.hair(), t.line)))?;
        seg_thumb.n.at(k, z.p(2.0), z.p(2.0));
        seg_thumb.n.to_wh(k, sw / 2.0 - z.p(2.0), sh - 2.0 * z.p(2.0), How::Now);
        sc.InsertAtTop(&seg_plate.n.v)?;
        sc.InsertAtTop(&seg_thumb.n.v)?;
        let lh = (1.33 * z.fs).round();
        let word = |s: &str, i: f32| -> Result<Label> {
            let mut l = Label::new(k, t.tx2)?;
            l.set(k, s, &Sty::new(z.fs, 600, lh).center(), sw / 2.0);
            l.place(k, i * sw / 2.0, ((sh - lh) / 2.0).round(), How::Now);
            sc.InsertAtTop(&l.pic.sprite)?;
            Ok(l)
        };
        let seg_words = [word("A to Z", 0.0)?, word("Categories", 1.0)?];
        let mut done = Btn::new(cx, None, Some("Done"), &DONE, Some(t.acc), &p.c)?;
        done.at(cx, z.bw - done.w, hy);
        done.root.go(k, P::O, 0.0, How::Now);
        done.root.go(k, P::S, 0.8, How::Now);
        let mut undo = Btn::new(cx, Some("undo"), Some("Undo"), &UNDO, None, &p.c)?;
        undo.at(cx, z.bw - z.p(216.0) - undo.w, hy);
        undo_look(cx, &mut undo, false);
        let mut panes = vec![];
        let mut kids = vec![];
        for _ in 0..3 {
            let (mut n, c) = Node::group(k)?;
            n.at(k, 0.0, z.hd);
            n.go(k, P::O, 0.0, How::Now);
            n.show(false);
            p.c.InsertAtTop(&n.v)?;
            panes.push(n);
            kids.push(c);
        }
        let list = Scroll::new(k, z.bw, gh, z.p(18.0))?;
        kids[0].InsertAtTop(&list.n.v)?;
        let det = Scroll::new(k, z.bw, gh, z.p(18.0))?;
        kids[2].InsertAtTop(&det.n.v)?;
        panes[1].pivot(z.bw / 2.0, gh / 2.0);
        let bars = [Bar::new(cx, &list, z.bw, 0.0, &kids[0])?, Bar::new(cx, &det, z.bw, 0.0, &kids[2])?];
        let panes: [Node; 3] = panes.try_into().map_err(|_| windows::core::Error::empty())?;
        Ok(All { p, back, seg, seg_plate, seg_thumb, seg_words, sx, sy, done, undo, panes, list, secs: vec![], heads: vec![], rows: vec![], cards: vec![], cards_c: kids[1].clone(), det, drows: vec![], bars, choose: false })
    }

    /// Which of the three lists is seen: 0 A to Z, 1 the categories, 2 one category (it opens out of its card).
    pub fn pane(&mut self, cx: &Cx, which: usize, out_of: Option<(f32, f32)>) {
        let (k, z) = (&cx.k, &cx.z);
        if let Some((x, y)) = out_of {
            self.panes[2].pivot(x, y);
        }
        for (i, n) in self.panes.iter_mut().enumerate() {
            let on = i == which;
            if on {
                n.show(true);
            }
            n.go(k, P::O, on as u8 as f32, if on { ease(160.0).after(30.0) } else { ease(70.0) });
            let how = if on { PAGE } else { ease(140.0) };
            match i {
                0 => n.go(k, P::X, if on { 0.0 } else { -z.p(18.0) }, how),
                1 => n.go(k, P::S, if on { 1.0 } else { 1.03 }, how),
                _ => n.go(k, P::S, if on { 1.0 } else { 0.8 }, how),
            }
        }
        let a = which != 0;
        self.seg_thumb.n.go(k, P::X, z.p(2.0) + if a { (z.p(204.0) / 2.0 - z.p(2.0)).round() } else { 0.0 }, bez(280.0, 0.2, 1.15, 0.35, 1.0));
        for (i, l) in self.seg_words.iter_mut().enumerate() {
            l.pic.color(k, if (i == 1) == a { cx.t.tx } else { cx.t.tx2 }, 150.0);
        }
    }
    /// What cannot be seen is not drawn either.
    pub fn rest(&self, which: usize) {
        self.panes.iter().enumerate().for_each(|(i, p)| p.show(i == which));
    }
    pub fn choosing(&mut self, cx: &Cx, on: bool) {
        self.choose = on;
        let (k, z) = (&cx.k, &cx.z);
        self.seg.go(k, P::O, !on as u8 as f32, ease(150.0));
        self.done.root.go(k, P::O, on as u8 as f32, ease(150.0));
        self.done.root.go(k, P::S, if on { 1.0 } else { 0.8 }, ease(200.0));
        self.undo.x = z.bw - z.p(if on { 92.0 } else { 216.0 }) - self.undo.w;
    }

    /// The sections and where each app stands; the rows themselves are made by `more`.
    pub fn plan(&mut self, cx: &Cx, d: &Snapshot) -> Vec<(String, String)> {
        let z = &cx.z;
        for r in self.rows.drain(..) {
            r.root.off();
        }
        for h in self.heads.drain(..) {
            h.pic.n.off();
        }
        self.secs.clear();
        let mut by: Vec<(String, Vec<(String, String)>)> = vec![];
        for a in &d.apps {
            let l = letter_of(&a.app.name);
            let one = (a.app.id.clone(), a.app.name.clone());
            match by.iter_mut().find(|s| s.0 == l) {
                Some(s) => s.1.push(one),
                None => by.push((l, vec![one])),
            }
        }
        by.sort_by(|a, b| letter_rank(&a.0).cmp(&letter_rank(&b.0)));
        let (mut y, mut n) = (0.0, 0);
        let mut out = vec![];
        for (l, v) in by {
            self.secs.push(Sec { letter: l, y, first: n, n: v.len() });
            y += v.len().div_ceil(3) as f32 * z.ar + z.p(6.0);
            n += v.len();
            out.extend(v);
        }
        self.list.len(&cx.k, y);
        self.bars[0].sync(cx, &self.list);
        out
    }
    /// Row `i` of the plan.
    pub fn more(&mut self, cx: &Cx, i: usize, id: &str, name: &str) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        let into = self.list.body.Children()?;
        let Some(s) = self.secs.iter().position(|s| i >= s.first && i < s.first + s.n) else { return Ok(()) };
        let left = z.p(44.0);
        let w = (z.bw - left) / 3.0;
        let (sy, j) = (self.secs[s].y, i - self.secs[s].first);
        if j == 0 {
            let mut h = Label::new(k, cx.t.acc)?;
            h.set(k, &self.secs[s].letter, &Sty::new(1.5 * z.nfs, 600, z.ar).display().center(), left);
            h.place(k, 0.0, sy, How::Now);
            h.pic.n.pivot(h.pic.size.0 as f32 / 2.0, h.pic.size.1 as f32 / 2.0);
            into.InsertAtTop(&h.pic.sprite)?;
            self.heads.push(h);
        }
        let mut r = AppRow::new(cx, id, name, (w * (j % 3 + 1) as f32).round() - (w * (j % 3) as f32).round(), &into)?;
        r.at(cx, left + (w * (j % 3) as f32).round(), sy + (j / 3) as f32 * z.ar);
        self.rows.push(r);
        Ok(())
    }
    /// Another icon size: the rows that are there glide to their new places.
    pub fn resize(&mut self, cx: &Cx) {
        let (k, z) = (&cx.k, &cx.z);
        let mut y = 0.0;
        for s in &mut self.secs {
            s.y = y;
            y += s.n.div_ceil(3) as f32 * z.ar + z.p(6.0);
        }
        let left = z.p(44.0);
        let w = (z.bw - left) / 3.0;
        for (s, h) in self.secs.iter().zip(&mut self.heads) {
            h.set(k, &s.letter, &Sty::new(1.5 * z.nfs, 600, z.ar).display().center(), left);
            h.place(k, 0.0, s.y, TILE);
            h.pic.n.pivot(h.pic.size.0 as f32 / 2.0, h.pic.size.1 as f32 / 2.0);
        }
        for (i, r) in self.rows.iter_mut().enumerate() {
            let Some(s) = self.secs.iter().find(|s| i >= s.first && i < s.first + s.n) else { continue };
            let j = i - s.first;
            let (a, b) = ((w * (j % 3) as f32).round(), (w * (j % 3 + 1) as f32).round());
            r.resize(cx, left + a, s.y + (j / 3) as f32 * z.ar, b - a);
        }
        self.list.len(k, y);
        self.bars[0].sync(cx, &self.list);
        let w = z.bw / 3.0;
        for (i, r) in self.drows.iter_mut().enumerate() {
            let c = (i % 3) as f32;
            let x = (w * c).round();
            r.resize(cx, x, (i / 3) as f32 * z.ar, (w * (c + 1.0)).round() - x);
        }
        self.det.len(k, self.drows.len().div_ceil(3) as f32 * z.ar);
        self.bars[1].sync(cx, &self.det);
    }
    /// The letter of a section jumps once.
    pub fn pop(&mut self, cx: &Cx, s: usize) {
        let Some(h) = self.heads.get_mut(s) else { return };
        if !cx.k.motion.get() {
            return;
        }
        let go = || -> Result<()> {
            let a = cx.k.comp.CreateScalarKeyFrameAnimation()?;
            let e = cx.k.comp.CreateCubicBezierEasingFunction(v2(0.3, 1.4), v2(0.5, 1.0))?;
            for (t, v) in [(0.0, 1.0), (0.3, 1.5), (1.0, 1.0)] {
                a.InsertKeyFrameWithEasingFunction(t, v, &e)?;
            }
            a.SetDuration(span(0.5))?;
            let o: CompositionObject = h.pic.n.v.cast()?;
            o.StartAnimation(h!("Scale.X"), &a)?;
            o.StartAnimation(h!("Scale.Y"), &a)
        };
        let _ = go();
    }

    /// The eight cards.
    pub fn categories(&mut self, cx: &Cx, d: &Snapshot, late: &[String]) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        let gap = z.p(12.0);
        let w = (z.bw - 3.0 * gap) / 4.0;
        let ch = (z.gh - z.p(7.0)) / 2.0;
        for (i, (cat, _, name)) in CATS.iter().enumerate() {
            let (c, r) = ((i % 4) as f32, (i / 4) as f32);
            let x = ((w + gap) * c).round();
            let y = (z.p(7.0) + ch * r).round();
            let (pw, ph) = ((w + (w + gap) * c).round() - x, (ch - 29.0 * z.s).round());
            if self.cards.len() <= i {
                let (mut root, kids) = Node::group(k)?;
                self.cards_c.InsertAtTop(&root.v)?;
                root.at(k, x, y);
                root.pivot(pw / 2.0, ch / 2.0);
                let plate = Plate::new(cx, &kids)?;
                let mut l = Label::new(k, cx.t.tx)?;
                l.place(k, z.p(6.0), (ch - z.p(28.0) + z.p(4.0)).round(), How::Now);
                kids.InsertAtTop(&l.pic.sprite)?;
                self.cards.push(Card { cat: *cat, root, plate, name: l, x, y });
            }
            let size = z.nfs.max(12.0 * z.s);
            self.cards[i].name.set(k, name, &Sty::new(size, 600, 1.28 * size).center(), pw - 2.0 * z.p(6.0));
            let ids = in_cat(d, *cat, late);
            let name = |id: &str| name_of(d, id);
            let rows = ((ph / (0.8 * z.ic + 18.0 * z.s)) as usize).clamp(2, 6);
            let list = shows(&ids, 3 * rows, false, false, &name);
            self.cards[i].plate.set(cx, 0.0, 0.0, pw, ph, Grid { small: false, cols: 3, rows, card: true }, &list, GROUP)?;
        }
        Ok(())
    }
    pub fn card_h(cx: &Cx) -> f32 {
        ((cx.z.gh - cx.z.p(7.0)) / 2.0).round()
    }
    /// One category's apps, by name.
    pub fn detail(&mut self, cx: &Cx, d: &Snapshot, cat: Cat) -> Result<()> {
        for r in self.drows.drain(..) {
            r.root.off();
        }
        let z = &cx.z;
        let w = z.bw / 3.0;
        let into = self.det.body.Children()?;
        let list: Vec<&rtbcore::startmenu::Item> = d.apps.iter().filter(|a| a.cat == cat).collect();
        for (i, a) in list.iter().enumerate() {
            let c = (i % 3) as f32;
            let x = (w * c).round();
            let mut r = AppRow::new(cx, &a.app.id, &a.app.name, (w * (c + 1.0)).round() - x, &into)?;
            r.at(cx, x, (i / 3) as f32 * z.ar);
            self.drows.push(r);
        }
        self.det.len(&cx.k, list.len().div_ceil(3) as f32 * z.ar);
        self.bars[1].sync(cx, &self.det);
        Ok(())
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.back.tint(cx, ms);
        self.done.tint(cx, ms);
        if let Some(b) = &mut self.done.back {
            b.fill.go(k, t.acc, ms);
        }
        self.undo.tint(cx, ms);
        self.seg_plate.fill.go(k, t.fill, ms);
        self.seg_thumb.fill.go(k, t.fill2, ms);
        self.seg_thumb.line(k, t.line, ms);
        self.heads.iter_mut().for_each(|h| h.pic.color(k, t.acc, ms));
        self.rows.iter_mut().chain(&mut self.drows).for_each(|r| r.tint(cx, ms));
        for c in &mut self.cards {
            c.plate.tint(cx, ms);
            c.name.pic.color(k, t.tx, ms);
        }
        self.bars.iter_mut().for_each(|b| b.shape.fill.go(k, t.tx2, ms));
    }
}

pub fn name_of(d: &Snapshot, id: &str) -> String {
    d.apps.iter().find(|a| a.app.id == id).map(|a| a.app.name.clone()).unwrap_or_else(|| id.to_string())
}

/// The apps of a category as its card shows them: moved there by hand first (the last one before the others), then the
/// most used, helpers last. `late`: moved in this session, the last one at the end.
pub fn in_cat(d: &Snapshot, cat: Cat, late: &[String]) -> Vec<String> {
    let mut v: Vec<&rtbcore::startmenu::Item> = d.apps.iter().filter(|a| a.cat == cat).collect();
    let hand = |a: &rtbcore::startmenu::Item| if !a.hand { 0 } else { 1 + late.iter().position(|x| *x == a.app.id).map(|i| i + 1).unwrap_or(0) };
    v.sort_by(|a, b| hand(b).cmp(&hand(a)).then(a.extra.cmp(&b.extra)).then(b.used.total_cmp(&a.used)));
    v.iter().map(|a| a.app.id.clone()).collect()
}

// ---------------------------------------------------------------------------------------------------------------

pub struct RecPage {
    pub p: Page,
    pub back: Btn,
    pub list: Scroll,
    pub rows: Vec<RecRow>,
    heads: Vec<Label>,
    pub bar: Bar,
}

impl RecPage {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<RecPage> {
        let z = &cx.z;
        let p = Page::new(cx, z.p(16.0), into)?;
        let mut back = Btn::new(cx, Some("back"), Some("Recent"), &BACK, None, &p.c)?;
        back.at(cx, 0.0, ((z.hd - z.p(30.0)) / 2.0).round());
        let mut list = Scroll::new(&cx.k, z.bw, z.gh, z.p(18.0))?;
        list.n.at(&cx.k, 0.0, z.hd);
        p.c.InsertAtTop(&list.n.v)?;
        let bar = Bar::new(cx, &list, z.bw, z.hd, &p.c)?;
        Ok(RecPage { p, back, list, rows: vec![], heads: vec![], bar })
    }
    pub fn fill(&mut self, cx: &Cx, list: &[RecItem]) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        let into = self.list.body.Children()?;
        for h in self.heads.drain(..) {
            h.pic.n.off();
        }
        let mut old = std::mem::take(&mut self.rows);
        let left = z.p(98.0);
        let gap = z.p(12.0);
        let w = ((z.bw - left - gap) / 2.0).round();
        let mut y = 0.0;
        for (day, name) in super::when::DAYS {
            let here: Vec<&RecItem> = list.iter().filter(|r| r.day == day).collect();
            if here.is_empty() {
                continue;
            }
            let mut h = Label::new(k, cx.t.tx)?;
            h.set(k, name, &Sty::new(z.fs, 600, z.fr), left - z.p(12.0));
            h.place(k, z.p(12.0), y, How::Now);
            into.InsertAtTop(&h.pic.sprite)?;
            self.heads.push(h);
            for (i, r) in here.iter().enumerate() {
                let (x, ry) = (left + (i % 2) as f32 * (w + gap), y + (i / 2) as f32 * z.fr);
                let mut n = match old.iter().position(|o| o.key == r.key) {
                    Some(a) => old.remove(a),
                    None => {
                        let mut n = r.row(cx, w, true, &into)?;
                        n.root.at(k, x, ry);
                        n
                    }
                };
                n.wide(cx, w);
                if !n.err {
                    n.sub(cx, &r.sub(true));
                }
                (n.x, n.y) = (x, ry);
                n.root.to_xy(k, x, ry, TILE);
                self.rows.push(n);
            }
            y += here.len().div_ceil(2) as f32 * z.fr + z.p(10.0);
        }
        for mut r in old {
            let root = Visual2::of(&r.root);
            let mut wrap = std::mem::replace(&mut r.wrap, Node::group(k)?.0);
            leave(cx, &mut wrap, root, r);
        }
        self.list.len(k, y);
        self.bar.sync(cx, &self.list);
        Ok(())
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        self.back.tint(cx, ms);
        self.rows.iter_mut().for_each(|r| r.tint(cx, ms));
        self.heads.iter_mut().for_each(|h| h.pic.color(&cx.k, cx.t.tx, ms));
        self.bar.shape.fill.go(&cx.k, cx.t.tx2, ms);
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// The sign of a setting.
pub fn set_sign(id: &str) -> &'static str {
    match id {
        "dark" => "theme",
        "night" => "night",
        "bright" => "sun",
        "bt" => "bt",
        "dnd" => "dnd",
        "mspeed" => "mouse",
        "hidden" => "eye",
        "display" => "display",
        "wall" => "image",
        "keyb" => "keyb",
        "defs" => "apps",
        "disk" => "disk",
        "upd" => "update",
        "clock" => "clock",
        "user" => "user",
        "print" => "print",
        "mic" => "mic",
        "fonts" => "type",
        "vpn" => "wifi",
        "sound" => "vol",
        "battery" => "bat",
        "start" | "p-off" => "power",
        "p-lock" => "lock",
        "p-sleep" => "moon",
        "p-restart" => "restart",
        "p-out" => "out",
        _ => "gear",
    }
}

pub struct SetRow {
    pub id: &'static str,
    pub root: Node,
    icon: Icon,
    label: Label,
    pub knob: Option<Knob>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct SetPage {
    pub p: Page,
    pub back: Btn,
    pub rows: Vec<SetRow>,
}

impl SetPage {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<SetPage> {
        let z = &cx.z;
        let p = Page::new(cx, z.p(16.0), into)?;
        let mut back = Btn::new(cx, Some("back"), Some("Settings"), &BACK, None, &p.c)?;
        back.at(cx, 0.0, ((z.hd - z.p(30.0)) / 2.0).round());
        Ok(SetPage { p, back, rows: vec![] })
    }
    /// The first 14 settings and the menu's own icon size, two columns of eight.
    pub fn fill(&mut self, cx: &Cx, d: &Snapshot, size: &rtbcore::startmenu::Set) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        let w = ((z.bw - z.gap) / 2.0).round();
        let rh = z.gh / 8.0;
        for (i, s) in d.sets.iter().take(14).chain([size]).enumerate() {
            if let Some(r) = self.rows.get_mut(i).filter(|r| r.id == s.id) {
                if let Some(n) = &mut r.knob {
                    n.set(cx, s.ctl, 200.0);
                }
                continue;
            }
            let (c, r) = ((i / 8) as f32, i % 8);
            let y = z.hd + (rh * r as f32).round();
            let h = z.hd + (rh * (r + 1) as f32).round() - y;
            let x = c * (w + z.gap);
            let (mut root, kids) = Node::group(k)?;
            p_insert(&self.p.c, &root.v)?;
            root.at(k, x, y);
            root.pivot(w / 2.0, h / 2.0);
            let icon = sign_icon(k, &cx.ic, set_sign(s.id), cx.t.tx2)?;
            let n = z.p(20.0);
            icon.place(z.p(14.0) + n / 2.0, ((h - n) / 2.0).round() + n / 2.0, n, How::Now);
            kids.InsertAtTop(&icon.visual())?;
            let mut knob = Knob::new(cx, s.ctl, w - z.p(14.0), h, &kids)?;
            if let Some(n) = knob.as_mut().filter(|_| s.id == size.id) {
                n.in_px(cx);
            }
            let lx = z.p(14.0) + n + z.p(13.0);
            let room = w - lx - z.p(14.0) - knob.as_ref().map(|k| k.width(cx) + z.p(13.0)).unwrap_or(0.0);
            let mut label = Label::new(k, cx.t.tx)?;
            let lh = (1.33 * z.fs).round();
            label.set(k, s.name, &Sty::new(z.fs, 400, lh), room);
            label.place(k, lx, ((h - lh) / 2.0).round(), How::Now);
            kids.InsertAtTop(&label.pic.sprite)?;
            let row = SetRow { id: s.id, root, icon, label, knob, x, y, w, h };
            if i < self.rows.len() {
                let o = std::mem::replace(&mut self.rows[i], row);
                o.root.off();
            } else {
                self.rows.push(row);
            }
        }
        Ok(())
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        self.back.tint(cx, ms);
        for r in &mut self.rows {
            r.icon.ink(cx.t.tx2, ms);
            r.label.pic.color(&cx.k, cx.t.tx, ms);
            if let Some(k) = &mut r.knob {
                k.tint(cx, ms);
            }
        }
    }
}

fn p_insert(c: &VisualCollection, v: &Visual) -> Result<()> {
    c.InsertAtTop(v)
}

// ---------------------------------------------------------------------------------------------------------------
// search results

pub struct ResRow {
    pub key: String,
    pub row: rtbcore::startmenu::find::Row,
    pub root: Node,
    pub wrap: Node,
    pub icon: Icon,
    label: Label,
    pub full: String,
    marks: Vec<usize>,
    sub: Option<Label>,
    hint: Option<(Node, Label, Icon)>,
    pub knob: Option<Knob>,
    kids: VisualCollection,
    pub top: bool,
    pub y: f32,
    pub h: f32,
    on: bool,
    pub err: bool,
}

pub struct ResPage {
    pub p: Page,
    pub list: Scroll,
    pub rows: Vec<ResRow>,
    none: Label,
    pub bar: Bar,
}

/// What a result row says, made by the menu from its data.
pub struct ResFace {
    pub key: String,
    pub row: rtbcore::startmenu::find::Row,
    pub pict: Pict,
    pub words: String,
    pub marks: Vec<usize>,
    pub sub: Option<String>,
    pub hint: Option<(&'static str, &'static str)>,
    pub ctl: Option<rtbcore::startmenu::Ctl>,
    pub gap: bool,
}

impl ResRow {
    fn new(cx: &Cx, f: &ResFace, w: f32, into: &VisualCollection) -> Result<ResRow> {
        let k = &cx.k;
        let (root, rc) = Node::group(k)?;
        let (wrap, kids) = Node::group(k)?;
        rc.InsertAtTop(&wrap.v)?;
        into.InsertAtTop(&root.v)?;
        let icon = Icon::new(k, &cx.ic, f.pict.clone(), false, Some(cx.t.tx2))?;
        kids.InsertAtTop(&icon.visual())?;
        // (its letters have two colours: a whole picture, not a shape)
        let mut label = Label::new(k, cx.t.tx)?;
        label.pic = Pic::new(k, None)?;
        kids.InsertAtTop(&label.pic.sprite)?;
        let _ = w;
        Ok(ResRow { key: f.key.clone(), row: f.row.clone(), root, wrap, icon, label, full: String::new(), marks: vec![], sub: None, hint: None, knob: None, kids, top: false, y: 0.0, h: 0.0, on: false, err: false })
    }
    fn set(&mut self, cx: &Cx, f: &ResFace, top: bool, w: f32, h: f32, fresh: bool) -> Result<()> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let was = self.top;
        self.row = f.row.clone();
        self.top = top;
        self.h = h;
        self.wrap.pivot(w / 2.0, h / 2.0);
        self.icon.change(f.pict.clone());
        let how = if fresh { How::Now } else { ease(200.0) };
        let mid = z.p(16.0) + z.p(40.0) / 2.0;
        let sign = matches!(f.pict, Pict::Sign(_));
        let side = match (sign, top) {
            (true, true) => 27.0,
            (true, false) => 21.0,
            (false, true) => 40.0,
            _ => 28.0,
        };
        self.icon.place(mid, h / 2.0, z.p(side), how);
        self.icon.ink(if top { t.acc } else { t.tx2 }, 200.0);
        // what stands at the right end first: it decides how much room the words have
        let right = w - z.p(16.0);
        let lh = |s: f32| (1.33 * s).round();
        if let (Some(c), None) = (f.ctl, &self.knob) {
            self.knob = Knob::new(cx, c, right, h, &self.kids)?;
        } else if let (Some(c), Some(n)) = (f.ctl, &mut self.knob) {
            if was != top {
                n.off();
                self.knob = Knob::new(cx, c, right, h, &self.kids)?;
            } else {
                n.set(cx, c, 200.0);
            }
        }
        let mut used = self.knob.as_ref().map(|n| n.width(cx) + z.p(14.0)).unwrap_or(0.0);
        if let Some((words, sign)) = f.hint {
            if self.hint.is_none() {
                let (mut n, c) = Node::group(k)?;
                self.kids.InsertAtTop(&n.v)?;
                n.go(k, P::O, 0.0, How::Now);
                let l = Label::new(k, t.tx2)?;
                let i = Icon::new(k, &cx.ic, Pict::SignW(sign, 17), false, Some(t.tx2))?;
                c.InsertAtTop(&l.pic.sprite)?;
                c.InsertAtTop(&i.visual())?;
                self.hint = Some((n, l, i));
            }
            self.say(cx, words, sign, w);
        }
        if let Some(s) = &f.sub
            && !self.err
        {
            let l = match &mut self.sub {
                Some(l) => l,
                None => {
                    let l = Label::new(k, t.tx2)?;
                    self.kids.InsertAtTop(&l.pic.sprite)?;
                    self.sub.insert(l)
                }
            };
            let st = Sty::new(0.9 * z.fs, 400, lh(0.9 * z.fs));
            l.set(k, s, &st, (w * 0.4).round());
            used += l.w + z.p(14.0);
        }
        self.sub_at(cx, w, How::Now);
        // the words
        let size = z.fs * if top { 1.3 } else { 1.06 };
        let mut st = Sty::new(size, if top { 600 } else { 400 }, lh(size));
        if top {
            st = st.display();
        }
        let left = z.p(16.0) + z.p(40.0) + z.p(14.0);
        let hint = self.hint.as_ref().map(|h| h.1.w + z.p(22.0 + 14.0)).unwrap_or(0.0);
        let room = right - left - used - hint - z.p(8.0) - z.p(14.0);
        (self.full, self.marks) = (f.words.clone(), f.marks.clone());
        self.label.set_marked(k, &f.words, &st, room, &f.marks, Some((t.tx, t.acc)));
        self.label.place(k, left, ((h - st.lh) / 2.0).round(), How::Now);
        if was != top && !fresh {
            // the letters grow out of their old size
            let (ph, r) = (self.label.pic.size.1 as f32, if top { 1.06 / 1.3 } else { 1.3 / 1.06 });
            self.label.pic.n.pivot(2.0, ph / 2.0);
            self.label.pic.n.start(k, P::S, Some(r), 1.0, ease(200.0));
        }
        Ok(())
    }
    fn say(&mut self, cx: &Cx, words: &str, sign: &'static str, w: f32) {
        let (k, z) = (&cx.k, &cx.z);
        let Some((n, l, i)) = &mut self.hint else { return };
        let size = 0.92 * z.fs;
        let lh = (1.33 * size).round();
        l.set(k, words, &Sty::new(size, 400, lh), 1e4);
        i.change(Pict::SignW(sign, 17));
        let side = z.p(16.0);
        let all = (l.w + z.p(6.0) + side).ceil();
        l.place(k, 0.0, ((self.h - lh) / 2.0).round(), How::Now);
        i.place(all - side / 2.0, ((self.h - side) / 2.0).round() + side / 2.0, side, How::Now);
        let x = w - z.p(16.0) - all;
        n.go(k, P::X, x + if self.on { 0.0 } else { z.p(6.0) }, How::Now);
    }
    fn sub_at(&mut self, cx: &Cx, w: f32, how: How) {
        let z = &cx.z;
        let hint = self.hint.as_ref().filter(|_| self.on).map(|h| (h.1.w + z.p(6.0) + z.p(16.0)).ceil() + z.p(14.0)).unwrap_or(0.0);
        if let Some(l) = &mut self.sub {
            let lh = (1.33 * 0.9 * z.fs).round();
            l.place(&cx.k, (w - z.p(16.0) - hint - l.w).round(), ((self.h - lh) / 2.0).round(), how);
        }
    }
    pub fn hover(&mut self, cx: &Cx, on: bool, w: f32) {
        self.on = on;
        let (k, z) = (&cx.k, &cx.z);
        if let Some((n, l, _)) = &mut self.hint {
            let x = w - z.p(16.0) - (l.w + z.p(6.0) + z.p(16.0)).ceil();
            n.go(k, P::O, on as u8 as f32, ease(140.0));
            n.go(k, P::X, x + if on { 0.0 } else { z.p(6.0) }, ease(220.0));
        }
        if let Some(n) = &mut self.knob {
            n.hover(cx, on);
        }
        self.sub_at(cx, w, ease(220.0));
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        self.wrap.go(&cx.k, P::S, if on { 0.955 } else { 1.0 }, if on { PRESS } else { LETGO });
        if let Some(n) = &mut self.knob {
            n.press(cx, on);
        }
    }
    /// The sum was copied: the row says so for a moment.
    pub fn told(&mut self, cx: &Cx, words: &str, sign: &'static str, w: f32) {
        self.say(cx, words, sign, w);
        if let Some((n, ..)) = &mut self.hint {
            n.start(&cx.k, P::O, Some(0.0), 1.0, ease(140.0));
        }
    }
    pub fn missing(&mut self, cx: &Cx, words: &str, w: f32) {
        self.err = true;
        let size = 0.9 * cx.z.fs;
        if let Some(l) = &mut self.sub {
            l.set(&cx.k, words, &Sty::new(size, 400, (1.33 * size).round()), (w * 0.4).round());
            l.pic.color(&cx.k, cx.t.danger, 150.0);
        }
        self.sub_at(cx, w, How::Now);
        shake(cx, &mut self.wrap);
    }
    pub fn cut(&self) -> bool {
        self.label.cut
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.icon.ink(if self.top { t.acc } else { t.tx2 }, ms);
        if let Some(l) = &mut self.sub {
            l.pic.color(k, if self.err { t.danger } else { t.tx2 }, ms);
        }
        if let Some((_, l, i)) = &mut self.hint {
            l.pic.color(k, t.tx2, ms);
            i.ink(t.tx2, ms);
        }
        if let Some(n) = &mut self.knob {
            n.tint(cx, ms);
        }
    }
}

impl ResPage {
    fn new(cx: &Cx, into: &VisualCollection) -> Result<ResPage> {
        let (k, z) = (&cx.k, &cx.z);
        let p = Page::new(cx, z.p(8.0), into)?;
        let list = Scroll::new(k, z.bw, z.bh, z.p(18.0))?;
        p.c.InsertAtTop(&list.n.v)?;
        let mut none = Label::new(k, cx.t.tx2)?;
        let size = 1.04 * z.fs;
        let lh = (1.33 * size).round();
        none.set(k, "Nothing on this PC matches", &Sty::new(size, 400, lh), z.bw);
        none.place(k, z.p(16.0), ((z.p(54.0) - lh) / 2.0).round(), How::Now);
        none.pic.n.go(k, P::O, 0.0, How::Now);
        list.body.Children()?.InsertAtTop(&none.pic.sprite)?;
        let bar = Bar::new(cx, &list, z.bw, 0.0, &p.c)?;
        Ok(ResPage { p, list, rows: vec![], none, bar })
    }
    pub fn fill(&mut self, cx: &Cx, list: &[ResFace], none: bool) -> Result<()> {
        let (k, z) = (&cx.k, &cx.z);
        self.none.pic.n.go(k, P::O, none as u8 as f32, ease(160.0));
        let into = self.list.body.Children()?;
        let mut i = 0;
        while i < self.rows.len() {
            if list.iter().any(|f| f.key == self.rows[i].key) {
                i += 1;
                continue;
            }
            let mut r = self.rows.remove(i);
            r.wrap.go(k, P::O, 0.0, ease(160.0));
            r.wrap.go(k, P::Y, z.p(8.0), ease(160.0));
            let root = Visual2::of(&r.root);
            let off = move || {
                let _r = r;
                root.off();
            };
            if k.motion.get() { k.later(0.17, off) } else { off() }
        }
        let big = [0.94, 1.0, 1.12][z.class as usize];
        let mut y = if none { z.p(54.0) } else { 0.0 };
        for (i, f) in list.iter().enumerate() {
            let top = i == 0 && !none;
            let h = z.p((if top { 64.0f32 } else { 43.0 } * big).round());
            if i > 0 && f.gap {
                y += z.p(8.0);
            }
            let at = self.rows[i..].iter().position(|r| r.key == f.key).map(|a| a + i);
            let fresh = at.is_none();
            let at = match at {
                Some(a) => a,
                None => {
                    self.rows.push(ResRow::new(cx, f, z.bw, &into)?);
                    self.rows.len() - 1
                }
            };
            self.rows.swap(at, i);
            let r = &mut self.rows[i];
            r.set(cx, f, top, z.bw, h, fresh)?;
            r.y = y;
            r.root.go(k, P::Y, y, if fresh { How::Now } else { bez(240.0, 0.2, 1.0, 0.35, 1.0) });
            if fresh {
                r.wrap.start(k, P::O, Some(0.0), 1.0, ease(160.0));
                r.wrap.start(k, P::Y, Some(z.p(8.0)), 0.0, bez(240.0, 0.3, 1.4, 0.5, 1.0));
            }
            y += h;
        }
        self.list.len(k, y);
        self.bar.sync(cx, &self.list);
        Ok(())
    }
    /// Every title gets an empty picture that fades in while the old one fades out; `fill` paints it.
    pub fn new_titles(&mut self, cx: &Cx) -> Result<()> {
        let k = &cx.k;
        for r in &mut self.rows {
            let mut l = Label::new(k, cx.t.tx)?;
            l.pic = Pic::new(k, None)?;
            r.kids.InsertAtTop(&l.pic.sprite)?;
            l.pic.n.start(k, P::O, Some(0.0), 1.0, ease(300.0));
            let mut old = std::mem::replace(&mut r.label, l);
            old.pic.n.go(k, P::O, 0.0, ease(300.0));
            let off = move || old.pic.n.off();
            if k.motion.get() { k.later(0.32, off) } else { off() }
        }
        Ok(())
    }
    fn tint(&mut self, cx: &Cx, ms: f32) {
        self.none.pic.color(&cx.k, cx.t.tx2, ms);
        self.rows.iter_mut().for_each(|r| r.tint(cx, ms));
        self.bar.shape.fill.go(&cx.k, cx.t.tx2, ms);
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// Everything there is to see.
pub struct Stage {
    pub panel: Panel,
    pub search: Search,
    pub foot: Foot,
    pub home: Home,
    pub all: All,
    pub rec: RecPage,
    pub set: SetPage,
    pub res: ResPage,
    /// above the pages: what is carried
    pub over: VisualCollection,
}

impl Stage {
    pub fn new(cx: &Cx, behind: Option<&CompositionBrush>, into: &VisualCollection) -> Result<Stage> {
        let (k, z) = (&cx.k, &cx.z);
        let panel = Panel::new(cx, behind, into)?;
        let c = &panel.cont_kids;
        let search = Search::new(cx, c)?;
        let (mut body, b) = Node::group(k)?;
        body.at(k, z.bx, z.by);
        c.InsertAtTop(&body.v)?;
        let home = Home::new(cx, &b)?;
        let all = All::new(cx, &b)?;
        let rec = RecPage::new(cx, &b)?;
        let set = SetPage::new(cx, &b)?;
        let res = ResPage::new(cx, &b)?;
        let foot = Foot::new(cx, c)?;
        let over = k.group()?;
        c.InsertAtTop(&over)?;
        Ok(Stage { over: over.Children()?, panel, search, foot, home, all, rec, set, res })
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        self.panel.tint(cx, ms);
        self.search.tint(cx, ms);
        self.foot.tint(cx, ms);
        self.home.tint(cx, ms);
        self.all.tint(cx, ms);
        self.rec.tint(cx, ms);
        self.set.tint(cx, ms);
        self.res.tint(cx, ms);
    }
}

/// (text widths are asked for in tests of the layout)
#[allow(dead_code)]
pub fn width(cx: &Cx, s: &str) -> f32 {
    text::width(&cx.k, s, &Sty::new(cx.z.fs, 400, 18.0))
}
#[allow(dead_code)]
type Unused = HSTRING;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_as_the_page_sorts_them() {
        assert_eq!(letter_of("15 Bands"), "#");
        assert_eq!(letter_of("chrome"), "C");
        assert_eq!(letter_of("آپارات"), "ا");
        let mut v = ["د", "Z", "#", "A", "ا"];
        v.sort_by(|a, b| letter_rank(a).cmp(&letter_rank(b)));
        assert_eq!(v, ["#", "A", "Z", "ا", "د"]);
    }
}
