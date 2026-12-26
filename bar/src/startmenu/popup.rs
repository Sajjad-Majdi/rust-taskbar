//! The small menus (right-click, power, the text field's) and the tooltip. They live in the menu's drawing window, so
//! they may stand outside the panel.
use super::icons::{Icon, sign_icon};
use super::parts::*;
use super::scene::*;
use super::text::{self, Label, Sty};
use crate::gfx::{C, R};
use rtbcore::startmenu::{Cat, favs};
use windows::UI::Composition::{SpriteVisual, VisualCollection};
use windows::core::Result;

/// What a line of a small menu does.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    AdminFile(String),
    OpenWith(String),
    Window(isize),
    CloseWindow(isize),
    /// a page of Windows Settings, or the page of a switch
    Tool(&'static str),
    Page(&'static str),
    Launch(String),
    Admin(String),
    Folder(String),
    Uninstall(String),
    TakeOut(String),
    RemoveApp(String),
    AddFav(String),
    PinBar(String, bool),
    /// the sizes of the group, as a menu in the same place
    Sizes(u32),
    /// the categories
    Cats(String),
    SetCat(String, Cat),
    DropRecent(String),
    OpenGroup(u32),
    Rename(u32),
    /// the group's places are chosen on small squares: so many columns and rows now
    Grid(u32, (usize, usize)),
    Ungroup(u32),
    RemoveGroup(u32),
    OpenFile(String, String),
    ShowFile(String),
    CopyPath(String),
    Power(&'static str),
    Undo,
    Cut,
    Copy,
    Paste,
    All,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub words: String,
    pub sign: &'static str,
    pub act: Do,
    /// it is so already
    pub tick: bool,
    pub off: bool,
}

pub fn line(words: &str, sign: &'static str, act: Do) -> Option<Line> {
    Some(Line { words: words.into(), sign, act, tick: false, off: false })
}

struct Row {
    root: Node,
    icon: Icon,
    label: Label,
    y: f32,
    h: f32,
}

/// The squares a group's size is chosen on: from the corner to the one under the hand they are lit.
struct Squares {
    row: usize,
    say: Label,
    /// the first square's corner in the small menu, a square and the gap after it
    x: f32,
    y: f32,
    side: (f32, f32),
    gap: f32,
    v: Vec<Shape>,
    now: (usize, usize),
    over: Option<(usize, usize)>,
}

pub struct Popup {
    root: Node,
    kids: VisualCollection,
    shade: Pic,
    plate: Shape,
    hl: Shape,
    rows: Vec<Row>,
    squares: Option<Squares>,
    others: Vec<Node>,
    pub lines: Vec<Line>,
    pub sel: Option<usize>,
    /// in the panel's coordinates
    pub r: R,
    pub open: bool,
    /// where it was asked for: a menu that follows it stands in the same place
    pub at: (f32, f32),
}

/// A soft shadow around a rounded box, only outside it; its middle can be stretched. Gives the picture and how far it
/// reaches (left, top) and the ends that must not be stretched.
pub fn shade_picture(cx: &Cx, rad: f32, layers: &[(f32, f32, C)], pic: &mut Pic) -> (f32, f32) {
    let s = cx.z.s;
    let far = layers.iter().map(|(dy, b, _)| dy + b * 1.35).fold(0.0f32, f32::max) * s;
    let m = far.ceil();
    let inside = (rad + layers.iter().map(|l| l.1).fold(0.0f32, f32::max) * 1.3 * s).ceil();
    let n = (2.0 * (m + inside)) as i32 + 1;
    let k = &cx.k;
    let side = n as f32 - 2.0 * m;
    let key = key_of(&(n, layers.iter().map(|l| [l.0, l.1, l.2.3].map(f32::to_bits)).collect::<Vec<_>>()));
    if pic.is(key) {
        return (m, m + inside);
    }
    // the shape itself, softened by the graphics card
    let bn = side as u32;
    let mut px = vec![0u8; (bn * bn * 4) as usize];
    for y in 0..bn {
        for x in 0..bn {
            let d = |v: u32| (rad - (v as f32 + 0.5)).max(v as f32 + 0.5 - (side - rad)).max(0.0);
            let e = (rad - d(x).hypot(d(y)) + 0.5).clamp(0.0, 1.0);
            px[((y * bn + x) * 4 + 3) as usize] = (e * 255.0) as u8;
        }
    }
    let Some(bmp) = k.cv.make_bitmap(bn, bn, &px) else { return (m, m + inside) };
    pic.paint(k, n, n, key, &|cv| {
        for (dy, blur, c) in layers {
            cv.bitmap_shadow(&bmp, R::new(m, m, side, side), blur / 2.0 * s, dy * s, c.3);
        }
        // nothing of it under the box, which can be seen through
        unsafe {
            use windows::Win32::Graphics::Direct2D::{D2D1_PRIMITIVE_BLEND_COPY, D2D1_PRIMITIVE_BLEND_SOURCE_OVER, D2D1_ROUNDED_RECT};
            use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
            cv.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            if let Ok(b) = cv.dc.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None) {
                cv.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: R::new(m, m, side, side).d2(), radiusX: rad, radiusY: rad }, &b);
            }
            cv.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    });
    (m, m + inside)
}

/// Lays the shadow around a box of `w` x `h` at (x, y).
pub fn shade_around(cx: &Cx, sprite: &SpriteVisual, pic: &mut Pic, reach: (f32, f32), r: R, how: How) {
    let k = &cx.k;
    let (m, end) = reach;
    let ok = || -> Result<()> {
        let n = k.comp.CreateNineGridBrush()?;
        n.SetInsets(end)?;
        n.SetIsCenterHollow(true)?;
        n.SetSource(&pic.stretched()?)?;
        let mask = k.comp.CreateMaskBrush()?;
        if let Some(i) = &pic.ink {
            mask.SetSource(&i.b)?;
        }
        mask.SetMask(&n)?;
        sprite.SetBrush(&mask)
    };
    let _ = ok();
    pic.n.to_xy(k, r.x - m, r.y - m, how);
    pic.n.to_wh(k, r.w + 2.0 * m, r.h + 2.0 * m, how);
}

const HIGH: f32 = 38.0;
/// the squares of a group's size
const SQ: (f32, f32, f32) = (28.0, 22.0, 5.0);

fn high(cx: &Cx, l: &Line) -> f32 {
    let z = &cx.z;
    let n = favs::GRID.1 as f32;
    z.p(HIGH) + if matches!(l.act, Do::Grid(..)) { n * z.p(SQ.1) + (n - 1.0) * z.p(SQ.2) + z.p(8.0) } else { 0.0 }
}

impl Popup {
    pub fn new(cx: &Cx, into: &VisualCollection) -> Result<Popup> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let (mut root, kids) = Node::group(k)?;
        into.InsertAtTop(&root.v)?;
        let shade = Pic::new(k, Some(t.shade[0].2.a(1.0)))?;
        let plate = Shape::new(k, z.p(15.0), t.pop, Some((z.hair(), t.line)))?;
        let mut hl = Shape::new(k, z.p(10.0), t.fill2, None)?;
        hl.n.go(k, P::O, 0.0, How::Now);
        kids.InsertAtTop(&shade.sprite)?;
        kids.InsertAtTop(&plate.n.v)?;
        kids.InsertAtTop(&hl.n.v)?;
        root.go(k, P::O, 0.0, How::Now);
        root.go(k, P::S, 0.9, How::Now);
        root.show(false);
        Ok(Popup { root, kids, shade, plate, hl, rows: vec![], squares: None, others: vec![], lines: vec![], sel: None, r: R::default(), open: false, at: (0.0, 0.0) })
    }

    pub fn size(cx: &Cx, items: &[Option<Line>], slim: bool) -> (f32, f32) {
        let z = &cx.z;
        let n = items.iter().flatten().count() as f32;
        let gaps = items.len() as f32 - n;
        (z.p(if slim { 172.0 } else { 236.0 }), 2.0 * z.p(6.0) + items.iter().flatten().map(|l| high(cx, l)).sum::<f32>() + gaps * (2.0 * z.p(5.0) + z.hair()))
    }

    /// Opens with these lines at `r`, growing out of `from` (parts of its size).
    pub fn show(&mut self, cx: &Cx, items: &[Option<Line>], r: R, from: (f32, f32)) -> Result<()> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        for x in self.rows.drain(..) {
            x.root.off();
        }
        for x in self.others.drain(..) {
            x.off();
        }
        if let Some(s) = self.squares.take() {
            s.v.iter().for_each(|x| x.n.off());
            s.say.pic.n.off();
        }
        self.r = r;
        self.sel = None;
        self.lines = items.iter().flatten().cloned().collect();
        self.root.at(k, r.x, r.y);
        self.root.pivot(r.w * from.0, r.h * from.1);
        self.plate.n.to_wh(k, r.w, r.h, How::Now);
        let reach = shade_picture(cx, z.p(15.0), &t.shade.map(|(a, b, c)| (a * 0.5, b * 0.5, c)), &mut self.shade);
        let sprite = self.shade.sprite.clone();
        shade_around(cx, &sprite, &mut self.shade, reach, R::new(0.0, 0.0, r.w, r.h), How::Now);
        self.hl.n.go(k, P::O, 0.0, How::Now);
        self.hl.n.to_wh(k, r.w - 2.0 * z.p(6.0), z.p(HIGH), How::Now);
        self.hl.n.go(k, P::X, z.p(6.0), How::Now);
        let mut y = z.p(6.0);
        for i in items {
            let Some(i) = i else {
                let mut l = Shape::new(k, 0.0, t.line, None)?;
                l.n.at(k, z.p(6.0) + z.p(10.0), y + z.p(5.0));
                l.n.to_wh(k, r.w - 2.0 * z.p(16.0), z.hair(), How::Now);
                self.kids.InsertAtTop(&l.n.v)?;
                self.others.push(l.n);
                y += 2.0 * z.p(5.0) + z.hair();
                continue;
            };
            let (mut root, c) = Node::group(k)?;
            root.at(k, z.p(6.0), y);
            root.pivot((r.w - 2.0 * z.p(6.0)) / 2.0, z.p(HIGH) / 2.0);
            let icon = sign_icon(k, &cx.ic, i.sign, t.tx2)?;
            let s = z.p(17.0);
            icon.place(z.p(12.0) + s / 2.0, ((z.p(HIGH) - s) / 2.0).round() + s / 2.0, s, How::Now);
            c.InsertAtTop(&icon.visual())?;
            let mut label = Label::new(k, t.tx)?;
            let lh = (1.33 * 13.5 * z.s).round();
            label.set(k, &i.words, &Sty::new(13.5 * z.s, 400, lh), r.w - z.p(80.0));
            label.place(k, z.p(12.0) + s + z.p(12.0), ((z.p(HIGH) - lh) / 2.0).round(), How::Now);
            c.InsertAtTop(&label.pic.sprite)?;
            if i.tick {
                let t = sign_icon(k, &cx.ic, "tick", t.acc)?;
                t.place(r.w - z.p(12.0) - z.p(12.0) - s / 2.0, ((z.p(HIGH) - s) / 2.0).round() + s / 2.0, s, How::Now);
                c.InsertAtTop(&t.visual())?;
            }
            if i.off {
                root.go(k, P::O, 0.4, How::Now);
            }
            self.kids.InsertAtTop(&root.v)?;
            let h = high(cx, i);
            if let Do::Grid(_, now) = i.act {
                let mut q = Squares { row: self.rows.len(), say: Label::new(k, t.tx2)?, x: z.p(6.0) + z.p(12.0), y: y + z.p(HIGH), side: (z.p(SQ.0), z.p(SQ.1)), gap: z.p(SQ.2), v: vec![], now, over: None };
                self.kids.InsertAtTop(&q.say.pic.sprite)?;
                for n in 0..favs::GRID.0 * favs::GRID.1 {
                    let mut s = Shape::new(k, z.p(6.0), t.fill2, None)?;
                    s.n.at(k, q.x + (n % favs::GRID.0) as f32 * (q.side.0 + q.gap), q.y + (n / favs::GRID.0) as f32 * (q.side.1 + q.gap));
                    s.n.to_wh(k, q.side.0, q.side.1, How::Now);
                    self.kids.InsertAtTop(&s.n.v)?;
                    q.v.push(s);
                }
                self.squares = Some(q);
                self.light(cx, 0.0);
            }
            self.rows.push(Row { root, icon, label, y, h });
            y += h;
        }
        self.root.show(true);
        // a menu that follows another one starts again
        if self.open {
            self.root.start(k, P::O, Some(0.0), 1.0, ease(90.0));
            self.root.start(k, P::S, Some(0.9), 1.0, bez(220.0, 0.2, 1.25, 0.35, 1.0));
        } else {
            self.root.go(k, P::O, 1.0, ease(90.0));
            self.root.go(k, P::S, 1.0, bez(220.0, 0.2, 1.25, 0.35, 1.0));
        }
        self.open = true;
        Ok(())
    }
    pub fn hide(&mut self, cx: &Cx) {
        if !self.open {
            return;
        }
        self.open = false;
        self.root.go(&cx.k, P::O, 0.0, ease(100.0));
        self.root.go(&cx.k, P::S, 0.9, ease(120.0));
    }
    pub fn pick(&mut self, cx: &Cx, i: usize) {
        if self.sel == Some(i) || i >= self.rows.len() {
            return;
        }
        // (the squares show by themselves where the hand is)
        if let Some(q) = &mut self.squares {
            let on = q.row == i;
            if !on {
                q.over = None;
            } else if q.over.is_none() {
                q.over = Some(q.now);
            }
            self.sel = Some(i);
            self.light(cx, 100.0);
            if on {
                self.hl.n.go(&cx.k, P::O, 0.0, ease(100.0));
                return;
            }
        }
        let y = self.rows[i].y;
        let first = self.sel.is_none() || self.hl.n.to(P::O) == 0.0;
        self.hl.n.go(&cx.k, P::Y, y, if first { How::Now } else { bez(160.0, 0.2, 1.1, 0.35, 1.0) });
        self.hl.n.go(&cx.k, P::O, 1.0, ease(100.0));
        self.sel = Some(i);
    }
    pub fn press(&mut self, cx: &Cx, on: bool) {
        if let Some(r) = self.sel.and_then(|i| self.rows.get_mut(i)) {
            r.root.go(&cx.k, P::S, if on { 0.975 } else { 1.0 }, ease(150.0));
        }
    }
    /// The line at (x, y).
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let (x, y) = (x - self.r.x, y - self.r.y);
        if x < 0.0 || x >= self.r.w {
            return None;
        }
        self.rows.iter().position(|r| y >= r.y && y < r.y + r.h)
    }
    /// The squares up to the chosen one, and what it is in words.
    fn light(&mut self, cx: &Cx, ms: f32) {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let w = self.r.w;
        let Some(q) = &mut self.squares else { return };
        let (c, r) = q.over.unwrap_or(q.now);
        for (n, s) in q.v.iter_mut().enumerate() {
            let (x, y) = (n % favs::GRID.0, n / favs::GRID.0);
            s.fill.go(k, if x < c && y < r { t.acc } else { t.fill2 }, ms);
        }
        let lh = (1.33 * 13.5 * z.s).round();
        let mut st = Sty::new(13.5 * z.s, 400, lh).right();
        st.tab = true;
        let words = if (c, r) == (1, 1) { "Small".to_string() } else { format!("{c} \u{d7} {r}") };
        let sw = z.p(80.0);
        q.say.set(k, &words, &st, sw);
        q.say.place(k, w - z.p(18.0) - sw, q.y - z.p(HIGH) + ((z.p(HIGH) - lh) / 2.0).round(), How::Now);
    }
    /// The hand moves over the squares.
    pub fn over(&mut self, cx: &Cx, x: f32, y: f32) {
        let (x, y) = (x - self.r.x, y - self.r.y);
        let Some(q) = &mut self.squares else { return };
        if self.sel != Some(q.row) {
            return;
        }
        let at = |v: f32, side: f32, n: usize| ((v / (side + q.gap)).floor().max(0.0) as usize).min(n - 1) + 1;
        // (over the words above the squares it is what it was)
        let new = if y < q.y { q.now } else { (at(x - q.x, q.side.0, favs::GRID.0), at(y - q.y, q.side.1, favs::GRID.1)) };
        if q.over != Some(new) {
            q.over = Some(new);
            self.light(cx, 70.0);
        }
    }
    /// The arrows on the squares. False: there is nothing more that way, the light goes on to the next line.
    pub fn step(&mut self, cx: &Cx, dx: i32, dy: i32) -> bool {
        let Some(q) = self.squares.as_mut().filter(|q| self.sel == Some(q.row)) else { return false };
        let (c, r) = q.over.unwrap_or(q.now);
        let to = (c as i32 + dx, r as i32 + dy);
        if to.0 < 1 || to.0 > favs::GRID.0 as i32 {
            return true;
        }
        if to.1 < 1 || to.1 > favs::GRID.1 as i32 {
            return false;
        }
        q.over = Some((to.0 as usize, to.1 as usize));
        self.light(cx, 70.0);
        true
    }
    /// The size that is lit now.
    pub fn chosen(&self) -> Option<(usize, usize)> {
        self.squares.as_ref().and_then(|q| q.over)
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        let (k, t) = (&cx.k, &cx.t);
        self.plate.fill.go(k, t.pop, ms);
        self.plate.line(k, t.line, ms);
        self.hl.fill.go(k, t.fill2, ms);
        self.shade.color(k, t.shade[0].2.a(1.0), 0.0);
        for r in &mut self.rows {
            r.icon.ink(t.tx2, ms);
            r.label.pic.color(k, t.tx, ms);
        }
        if let Some(q) = &mut self.squares {
            q.say.pic.color(k, t.tx2, ms);
        }
        self.light(cx, ms);
    }
}

// ---------------------------------------------------------------------------------------------------------------

pub struct Tip {
    root: Node,
    plate: Shape,
    label: Label,
    pub on: bool,
}

impl Tip {
    pub fn new(cx: &Cx, into: &VisualCollection) -> Result<Tip> {
        let (k, z, t) = (&cx.k, &cx.z, &cx.t);
        let (mut root, c) = Node::group(k)?;
        into.InsertAtTop(&root.v)?;
        let plate = Shape::new(k, z.p(9.0), t.pop, Some((z.hair(), t.line)))?;
        let label = Label::new(k, t.tx)?;
        for v in [&plate.n.v, &label.pic.n.v] {
            c.InsertAtTop(v)?;
        }
        root.go(k, P::O, 0.0, How::Now);
        root.go(k, P::Y, z.p(4.0), How::Now);
        Ok(Tip { root, plate, label, on: false })
    }
    /// `x`: its middle, `y`: its lower end; it stays between `lo` and `hi`.
    pub fn show(&mut self, cx: &Cx, s: &str, x: f32, y: f32, lo: f32, hi: f32) {
        let (k, z) = (&cx.k, &cx.z);
        let size = 12.5 * z.s;
        let mut st = Sty::new(size, 400, (1.4 * size).round());
        let most = z.p(340.0 - 22.0);
        let one = text::width(k, s, &st).ceil() + 1.0;
        st.lines = if one > most { 3 } else { 1 };
        let w = one.min(most);
        let lines = text::lay(k, s, &st, w).map(|l| unsafe {
            let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
            let _ = l.l.GetMetrics(&mut m);
            m.lineCount.clamp(1, st.lines)
        });
        self.label.set(k, s, &st, w);
        let (bw, bh) = (w + 2.0 * z.p(11.0), lines.unwrap_or(1) as f32 * st.lh + 2.0 * z.p(6.0));
        self.label.place(k, z.p(11.0), z.p(6.0), How::Now);
        self.plate.n.to_wh(k, bw, bh, How::Now);
        let gap = z.p(8.0);
        let x = (x - bw / 2.0).min(hi - bw - gap).max(lo + gap).round();
        let y = (y - bh).round();
        if self.on {
            // (the label of a pulled edge follows it)
            self.root.to_xy(k, x, y, ease(100.0));
            return;
        }
        self.on = true;
        self.root.go(k, P::X, x, How::Now);
        self.root.start(k, P::Y, Some(y + z.p(4.0)), y, ease(200.0));
        self.root.go(k, P::O, 1.0, ease(130.0));
    }
    pub fn hide(&mut self, cx: &Cx) {
        if self.on {
            self.on = false;
            self.root.go(&cx.k, P::O, 0.0, ease(130.0));
        }
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        self.plate.fill.go(&cx.k, cx.t.pop, ms);
        self.plate.line(&cx.k, cx.t.line, ms);
        self.label.pic.color(&cx.k, cx.t.tx, ms);
    }
}
