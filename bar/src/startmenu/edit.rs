//! A line of text that can be written in: the field of the search and the name of a group. The text and its keys are
//! `field.rs` (as in Windows' own boxes); here are its picture, the selection, the caret that glides and blinks, the way
//! back and forth (Ctrl+Z, Ctrl+Y) and text that an input method is still putting together.
use super::parts::Cx;
use super::scene::*;
use super::text::{self, Laid, Sty};
use crate::field::{Field, edit_scroll};
use crate::gfx::{C, R};
use windows::UI::Composition::{CompositionObject, VisualCollection};
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Interface, Result, h};

/// The page's caret: slides 75 ms.
const SLIDE: How = bez(75.0, 0.2, 0.8, 0.3, 1.0);
/// More than anybody types. The line is one picture, and the graphics card takes none wider than 16384 pixels: this many
/// wide letters still fit at 200 %.
const MOST: usize = 400;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Run {
    Type,
    Back,
    Del,
    Other,
}

/// The way back and forth. A run of typing is one step for each word, a run of Backspace is one.
#[derive(Default)]
struct Steps {
    past: Vec<(String, usize, usize)>,
    future: Vec<(String, usize, usize)>,
    run: Option<Run>,
}

impl Steps {
    /// Before a change of the kind `run`.
    fn keep(&mut self, f: &Field, run: Run) {
        let same = self.run == Some(run) && run != Run::Other;
        // a new word is a new step
        let word = run == Run::Type && f.text.ends_with(' ');
        if !same || word {
            self.past.push((f.text.clone(), f.anchor, f.caret));
            if self.past.len() > 200 {
                self.past.remove(0);
            }
        }
        self.future.clear();
        self.run = Some(run);
    }
    fn go(&mut self, f: &mut Field, back: bool) -> bool {
        let (from, to) = if back { (&mut self.past, &mut self.future) } else { (&mut self.future, &mut self.past) };
        let Some((t, a, c)) = from.pop() else { return false };
        to.push((f.text.clone(), f.anchor, f.caret));
        f.set(&t);
        f.select(a, c);
        f.hold = false;
        self.run = None;
        true
    }
}

pub struct Edit {
    pub f: Field,
    steps: Steps,
    line: Node,
    pic: Pic,
    marks: Vec<Shape>,
    marks_in: VisualCollection,
    caret: Shape,
    blink: bool,
    st: Sty,
    /// its box in the parent, and the room at both ends
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pad: f32,
    /// Persian starts at the right end (search); a name always at the left one
    ends: bool,
    pub focus: bool,
    /// the caret is not shown while the keyboard walks through the page
    pub quiet: bool,
    scroll: f32,
    /// what an input method is putting together: where it stands, the text, the caret in it
    pub comp: Option<(usize, String, usize)>,
    laid: Option<Laid>,
    tw: f32,
}

impl Edit {
    pub fn new(cx: &Cx, st: Sty, r: R, pad: f32, ends: bool, into: &VisualCollection) -> Result<Edit> {
        let k = &cx.k;
        let (mut root, c) = Node::group(k)?;
        root.at(k, r.x, r.y);
        root.to_wh(k, r.w, r.h, How::Now);
        root.v.SetClip(&k.comp.CreateInsetClip()?)?;
        into.InsertAtTop(&root.v)?;
        let (line, lc) = Node::group(k)?;
        let sel = k.group()?;
        let mut pic = Pic::new(k, Some(cx.t.tx))?;
        pic.n.at(k, 0.0, 0.0);
        lc.InsertAtTop(&sel)?;
        lc.InsertAtTop(&pic.sprite)?;
        c.InsertAtTop(&line.v)?;
        let mut caret = Shape::new(k, 1.0, cx.t.acc, None)?;
        let ch = (st.size * 1.28).round();
        caret.n.to_wh(k, cx.z.p(2.0).max(1.0), ch, How::Now);
        caret.n.at(k, pad, ((r.h - ch) / 2.0).round());
        caret.n.go(k, P::O, 0.0, How::Now);
        c.InsertAtTop(&caret.n.v)?;
        Ok(Edit { f: Field::default(), steps: Steps::default(), line, pic, marks: vec![], marks_in: sel.Children()?, caret, blink: false, st, x: r.x, y: r.y, w: r.w, h: r.h, pad, ends, focus: false, quiet: false, scroll: 0.0, comp: None, laid: None, tw: 0.0 })
    }

    pub fn text(&self) -> &str {
        &self.f.text
    }
    /// The program puts text there: nothing to undo.
    pub fn set(&mut self, cx: &Cx, s: &str) {
        self.f.set(s);
        self.steps = Steps::default();
        self.comp = None;
        self.scroll = 0.0;
        self.show(cx);
    }
    pub fn all(&mut self, cx: &Cx) {
        self.f.select_all();
        self.show(cx);
    }

    // ---- changes

    pub fn insert(&mut self, s: &str, typed: bool) -> bool {
        // a pasted text of several lines becomes one line
        let s = s.split(['\r', '\n']).map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>();
        let s = if s.len() > 1 { s.join(" ") } else { s.first().copied().unwrap_or("").to_string() };
        self.put(&s, if typed { Run::Type } else { Run::Other })
    }
    fn put(&mut self, s: &str, run: Run) -> bool {
        if s.is_empty() && !self.f.has_sel() {
            return false;
        }
        let run = if self.f.has_sel() { Run::Other } else { run };
        self.steps.keep(&self.f, run);
        if s.is_empty() {
            self.f.delete_sel();
            true
        } else {
            self.f.type_in(s, MOST)
        }
    }
    pub fn typed(&mut self, c: &str) -> bool {
        self.put(c, Run::Type)
    }
    pub fn undo(&mut self, back: bool) -> bool {
        self.steps.go(&mut self.f, back)
    }
    pub fn can_undo(&self) -> bool {
        !self.steps.past.is_empty()
    }
    /// Editing keys. None: not a key of the field; Some(true): the text is another one.
    pub fn key(&mut self, vk: u16, ctrl: bool, shift: bool) -> Option<bool> {
        match vk {
            0x5A if ctrl => return Some(self.undo(!shift)),
            0x59 if ctrl => return Some(self.undo(false)),
            _ => {}
        }
        let before = (self.f.text.clone(), self.f.anchor, self.f.caret);
        // (the arrows up and down belong to the page)
        if matches!(vk, 0x26 | 0x28) {
            return None;
        }
        // in Persian text the arrows go the way they point, as on the page
        let vk = match vk {
            0x25 if text::rtl(&self.f.text) => 0x27,
            0x27 if text::rtl(&self.f.text) => 0x25,
            v => v,
        };
        if !self.f.key(vk, ctrl, shift) {
            return None;
        }
        if self.f.text == before.0 {
            self.steps.run = None;
            return Some(false);
        }
        let now = (self.f.text.clone(), self.f.anchor, self.f.caret);
        let run = if ctrl || before.1 != before.2 { Run::Other } else if vk == 0x08 { Run::Back } else { Run::Del };
        (self.f.text, self.f.anchor, self.f.caret) = before;
        self.steps.keep(&self.f, run);
        (self.f.text, self.f.anchor, self.f.caret) = now;
        Some(true)
    }

    // ---- the mouse (x from the parent's corner)

    fn index(&self, x: f32) -> (usize, bool) {
        let Some(l) = &self.laid else { return (0, false) };
        let x = x - self.x - self.start();
        unsafe {
            let (mut trail, mut inside) = (windows::core::BOOL(0), windows::core::BOOL(0));
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            if l.l.HitTestPoint(x, self.h / 2.0, &mut trail, &mut inside, &mut m).is_err() {
                return (0, false);
            }
            (m.textPosition as usize + if trail.as_bool() { m.length as usize } else { 0 }, !trail.as_bool())
        }
    }
    pub fn down(&mut self, cx: &Cx, x: f32, shift: bool, clicks: u32) {
        self.steps.run = None;
        let (i, lead) = self.index(x);
        match clicks {
            3 => self.f.select_all(),
            2 => {
                self.f.click(i, shift, lead);
                self.f.double_click(shift);
            }
            _ => self.f.click(i, shift, lead),
        }
        self.show(cx);
    }
    pub fn drag(&mut self, cx: &Cx, x: f32) {
        // beyond an edge the selection goes on, and the text follows it (`show`)
        let (i, lead) = self.index(x);
        if x < self.x || x > self.x + self.w {
            let step = if x < self.x { -1i64 } else { 1 } * if text::rtl(&self.f.text) { -1 } else { 1 };
            let to = (self.f.caret as i64 + step * (1 + (x - x.clamp(self.x, self.x + self.w)).abs() as i64 / 30)).clamp(0, self.f.len16() as i64) as usize;
            if self.tw > self.w {
                self.f.drag(to, false);
                return self.show(cx);
            }
        }
        self.f.drag(i, lead);
        self.show(cx);
    }
    /// The pointer is on something selected.
    pub fn on_sel(&self, x: f32) -> bool {
        let (a, b) = self.f.sel_range();
        let i = self.index(x).0;
        a < b && i >= a && i <= b
    }

    // ---- the picture

    /// Where the text starts in the box.
    fn start(&self) -> f32 {
        let view = self.w - 2.0 * self.pad;
        if self.tw > view {
            self.pad - self.scroll
        } else if self.ends && text::rtl(&self.f.text) {
            self.w - self.pad - self.tw
        } else {
            self.pad
        }
    }
    fn caret_x(&self, i: usize) -> f32 {
        let (Some(l), n) = (&self.laid, self.shown().encode_utf16().count()) else { return 0.0 };
        if n == 0 {
            return 0.0;
        }
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = if i >= n || i > 0 && !self.f.lead {
                l.l.HitTestTextPosition(i.min(n).saturating_sub(1) as u32, true, &mut x, &mut y, &mut m)
            } else {
                l.l.HitTestTextPosition(i as u32, false, &mut x, &mut y, &mut m)
            };
        }
        x
    }
    fn shown(&self) -> String {
        match &self.comp {
            None => self.f.text.clone(),
            Some((at, s, _)) => {
                let u: Vec<u16> = self.f.text.encode_utf16().collect();
                let at = (*at).min(u.len());
                format!("{}{s}{}", String::from_utf16_lossy(&u[..at]), String::from_utf16_lossy(&u[at..]))
            }
        }
    }
    /// The caret's place in the parent (left, top, height): input methods open their list there.
    pub fn caret_at(&self) -> (f32, f32, f32) {
        let ch = (self.st.size * 1.28).round();
        (self.x + self.caret.n.to(P::X), self.y + self.caret.n.to(P::Y), ch)
    }

    /// Everything as the text, the selection and the focus are now.
    pub fn show(&mut self, cx: &Cx) {
        let k = &cx.k;
        let s = self.shown();
        let key = key_of(&(&s, self.comp.as_ref().map(|c| (c.0, c.1.len()))));
        let new = !self.pic.is(key) || self.laid.is_none();
        if new {
            // twice: once to know how wide it is, then set in just that width (for Persian the start is the right end)
            let w = text::lay(k, &s, &self.st, 1e5).map(|l| unsafe {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.l.GetMetrics(&mut m);
                m.widthIncludingTrailingWhitespace.ceil()
            });
            self.tw = w.unwrap_or(0.0);
            let st = Sty { align: if text::rtl(&s) { crate::gfx::Align::Right } else { crate::gfx::Align::Left }, ..self.st };
            self.laid = text::lay(k, &s, &st, self.tw + 1.0);
            if let (Some(l), Some((at, c, _))) = (&self.laid, &self.comp) {
                let r = DWRITE_TEXT_RANGE { startPosition: *at as u32, length: c.encode_utf16().count() as u32 };
                unsafe {
                    let _ = l.l.SetUnderline(true, r);
                }
            }
            if let Some(l) = &self.laid {
                let white = C(1.0, 1.0, 1.0, 1.0);
                self.pic.paint(k, self.tw as i32 + 6, self.h as i32, key, &|cv| text::draw(cv, &l.l, 2.0, 0.0, white));
            }
        }
        let at = self.comp.as_ref().map(|(a, _, c)| a + c).unwrap_or(self.f.caret);
        let cxx = self.caret_x(at);
        let view = self.w - 2.0 * self.pad;
        self.scroll = if self.tw <= view {
            0.0
        } else {
            edit_scroll(self.scroll, cxx, self.tw, view).min(self.tw - view).round()
        };
        let x0 = self.start().round();
        let fresh = self.f.text.is_empty();
        // the line glides when it scrolls, it does not when letters are written
        self.line.go(k, P::X, x0 - 2.0, if new { How::Now } else { SLIDE });
        self.paint_marks(cx, x0);
        let w = self.caret.n.to(P::W);
        let x = (x0 + cxx - w / 2.0).round().clamp(1.0, self.w - w - 1.0);
        let see = self.focus && !self.quiet;
        self.caret.n.go(k, P::X, x, if see && !fresh { SLIDE } else { How::Now });
        self.beat(cx, see);
    }

    fn paint_marks(&mut self, cx: &Cx, _x0: f32) {
        let k = &cx.k;
        let (a, b) = if self.comp.is_some() { (0, 0) } else { self.f.sel_range() };
        let mut rs = vec![];
        if let (Some(l), true) = (&self.laid, b > a) {
            unsafe {
                let mut n = 0u32;
                let _ = l.l.HitTestTextRange(a as u32, (b - a) as u32, 0.0, 0.0, None, &mut n);
                let mut v = vec![DWRITE_HIT_TEST_METRICS::default(); n as usize];
                if l.l.HitTestTextRange(a as u32, (b - a) as u32, 0.0, 0.0, Some(&mut v), &mut n).is_ok() {
                    rs = v.iter().take(n as usize).map(|m| (m.left + 2.0, m.width)).collect();
                }
            }
        }
        while self.marks.len() < rs.len() {
            let Ok(mut s) = Shape::new(k, cx.z.p(3.0), cx.t.acc(0.42), None) else { break };
            s.n.go(k, P::O, 0.0, How::Now);
            let _ = self.marks_in.InsertAtTop(&s.n.v);
            self.marks.push(s);
        }
        let hh = (self.st.size * 1.5).round().min(self.h);
        for (i, s) in self.marks.iter_mut().enumerate() {
            match rs.get(i) {
                Some((x, w)) => {
                    let how = if s.n.to(P::O) > 0.0 { SLIDE } else { How::Now };
                    s.n.to_xy(k, x.round(), ((self.h - hh) / 2.0).round(), how);
                    s.n.to_wh(k, w.round(), hh, how);
                    s.n.go(k, P::O, 1.0, ease(60.0));
                }
                None => s.n.go(k, P::O, 0.0, ease(60.0)),
            }
        }
    }

    /// The caret: seen at once, then six times on and off, then it stays.
    fn beat(&mut self, cx: &Cx, see: bool) {
        let k = &cx.k;
        if !see {
            if self.blink || self.caret.n.to(P::O) != 0.0 {
                self.blink = false;
                self.caret.n.start(k, P::O, None, 0.0, ease(100.0));
            }
            return;
        }
        self.blink = true;
        self.caret.n.start(k, P::O, None, 1.0, How::Now);
        if !k.motion.get() {
            return;
        }
        let go = || -> Result<()> {
            let a = k.comp.CreateScalarKeyFrameAnimation()?;
            let (wait, all) = (0.42, 0.42 + 6.0 * 1.06);
            a.InsertKeyFrame(0.0, 1.0)?;
            for i in 0..6 {
                let t = wait + i as f32 * 1.06;
                for (at, v) in [(t + 0.582, 1.0), (t + 0.583, 0.0), (t + 1.059, 0.0), (t + 1.06, 1.0)] {
                    a.InsertKeyFrame((at / all).min(1.0), v)?;
                }
            }
            a.SetDuration(span(all))?;
            self.caret.n.v.cast::<CompositionObject>()?.StartAnimation(h!("Opacity"), &a)
        };
        let _ = go();
    }
    pub fn tint(&mut self, cx: &Cx, ms: f32) {
        self.pic.color(&cx.k, cx.t.tx, ms);
        self.caret.fill.go(&cx.k, cx.t.acc, ms);
        self.marks.iter_mut().for_each(|m| m.fill.go(&cx.k, cx.t.acc(0.42), ms));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_goes_back_word_by_word_and_forth_again() {
        let (mut f, mut s) = (Field::default(), Steps::default());
        for c in "ab cd".chars() {
            s.keep(&f, Run::Type);
            f.type_in(&c.to_string(), MOST);
        }
        assert!(s.go(&mut f, true));
        assert_eq!(f.text, "ab ");
        assert!(s.go(&mut f, true));
        assert_eq!(f.text, "");
        assert!(!s.go(&mut f, true));
        assert!(s.go(&mut f, false) && s.go(&mut f, false));
        assert_eq!(f.text, "ab cd");
        // something new ends the way forth
        s.go(&mut f, true);
        s.keep(&f, Run::Other);
        f.type_in("x", MOST);
        assert!(!s.go(&mut f, false));
        assert_eq!(f.text, "ab x");
    }
}
