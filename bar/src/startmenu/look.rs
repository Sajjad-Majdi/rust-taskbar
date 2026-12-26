//! The approved page's colours and sizes. The colours are worked out in OKLCH from the accent; the sizes come in three
//! steps (small, middle and large screens), times the monitor's scale.
use super::Look;
use rtbcore::startmenu::{ICON, icon_step};
use crate::gfx::C;
use crate::theme::{oklch, to_oklch};

#[derive(Clone, Debug, PartialEq)]
pub struct Ton {
    pub dark: bool,
    pub surf: C,
    pub foot: C,
    pub pop: C,
    pub tx: C,
    pub tx2: C,
    pub line: C,
    pub fill: C,
    pub fill2: C,
    pub edge1: C,
    pub edge2: C,
    pub acc: C,
    pub acc_ink: C,
    pub danger: C,
    /// the shadows of the panel and the menus: how far down, how soft, the colour
    pub shade: [(f32, f32, C); 2],
    /// under an icon; under what is carried
    pub drop: C,
    pub drop2: C,
    /// the moving light: strength in the middle, at the rim, of the line; its lightness goes from .. to ..
    light: (f32, f32, f32, f32, f32),
    /// Liquid Glass: the same clear glass as the bar, no colour of its own
    pub liquid: bool,
}

fn alpha(c: C, a: f32) -> C {
    c.a(c.3 * a)
}

impl Ton {
    pub fn new(l: &Look) -> Ton {
        let mut t = Ton::base(l);
        if l.liquid && l.blur {
            // Liquid Glass: the screen behind shows much more, the rim catches the light strongly where it comes from
            // and again on the far side, the tiles and lines on it are clear plates with a light edge
            let white = C(1.0, 1.0, 1.0, 1.0);
            // the bar's own glass, not one of the accent's colour (only what is chosen keeps the accent)
            let bar = crate::theme::Theme::styled(l.dark, l.accent, 0, 100, true);
            t.liquid = true;
            if t.dark {
                t.surf = bar.glass_strong.a(0.46);
                t.foot = white.a(0.045);
                t.pop = oklch(0.31, 0.004, 250.0).a(0.95);
                t.tx = white.a(0.97);
                t.tx2 = white.a(0.74);
                t.edge1 = white.a(0.62);
                t.edge2 = white.a(0.26);
                t.fill = white.a(0.085);
                t.fill2 = white.a(0.15);
                t.line = white.a(0.16);
            } else {
                t.surf = bar.glass_strong.a(0.64);
                t.foot = white.a(0.16);
                t.pop = oklch(0.975, 0.002, 250.0).a(0.95);
                t.tx = oklch(0.22, 0.006, 250.0);
                t.tx2 = oklch(0.4, 0.008, 250.0);
                t.edge1 = white;
                t.edge2 = white.a(0.82);
                t.fill = white.a(0.36);
                t.fill2 = white.a(0.5);
                t.line = white.a(0.7);
            }
        }
        t
    }

    fn base(l: &Look) -> Ton {
        let (al, ac, h) = to_oklch(C::hex(l.accent));
        // a grey accent leaves everything grey
        let grey = (ac / 0.08).min(1.0);
        let c = 1.25 * grey;
        let ok = |l: f32, ch: f32, a: f32| oklch(l, ch, h).a(a);
        let surf = |a: f32| if l.blur { a } else { 1.0 };
        if l.dark {
            let acc = oklch(al.clamp(0.765, 0.83), ac.min(0.135), h);
            Ton {
                dark: true,
                surf: ok(0.245, 0.026 * c, surf(0.88)),
                foot: ok(0.18, 0.03 * c, 0.42),
                pop: ok(0.3, 0.03 * c, surf(0.97)),
                tx: ok(0.965, 0.01 * grey, 1.0),
                tx2: ok(0.79, 0.022 * grey, 1.0),
                line: ok(0.95, 0.03 * grey, 0.11),
                fill: ok(0.95, 0.03 * grey, 0.075),
                fill2: ok(0.95, 0.03 * grey, 0.13),
                edge1: ok(0.95, 0.04 * grey, 0.3),
                edge2: ok(0.95, 0.04 * grey, 0.08),
                acc,
                acc_ink: ok(0.22, 0.05 * grey, 1.0),
                danger: oklch(0.72, 0.16, 25.0),
                shade: [(28.0, 70.0, ok(0.1, 0.03 * grey, 0.5)), (6.0, 18.0, ok(0.1, 0.03 * grey, 0.3))],
                drop: ok(0.1, 0.02 * grey, 0.36),
                drop2: ok(0.1, 0.03 * grey, 0.4),
                light: (0.44, 0.15, 0.52, 0.64, 0.8),
                liquid: false,
            }
        } else {
            let acc = oklch(al.clamp(0.5, 0.58), ac.min(0.16), h);
            Ton {
                dark: false,
                surf: ok(0.972, 0.013 * c, surf(0.925)),
                foot: ok(0.885, 0.028 * c, 0.45),
                pop: ok(0.985, 0.009 * c, surf(0.98)),
                tx: ok(0.255, 0.028 * grey, 1.0),
                tx2: ok(0.46, 0.032 * grey, 1.0),
                line: ok(0.3, 0.05 * grey, 0.12),
                fill: ok(0.35, 0.06 * grey, 0.065),
                fill2: ok(0.35, 0.06 * grey, 0.12),
                edge1: C(1.0, 1.0, 1.0, 0.95),
                edge2: C(1.0, 1.0, 1.0, 0.5),
                acc,
                acc_ink: ok(0.985, 0.01 * grey, 1.0),
                danger: oklch(0.56, 0.19, 25.0),
                shade: [(28.0, 70.0, ok(0.3, 0.06 * grey, 0.3)), (5.0, 16.0, ok(0.3, 0.06 * grey, 0.16))],
                drop: ok(0.1, 0.02 * grey, 0.36),
                drop2: ok(0.1, 0.03 * grey, 0.4),
                light: (0.36, 0.13, 0.44, 0.58, 0.74),
                liquid: false,
            }
        }
    }
    /// The accent, `a` of it (CSS: color-mix(in oklch, var(--acc) .., transparent)).
    pub fn acc(&self, a: f32) -> C {
        alpha(self.acc, a)
    }
    /// The plate of the remove area: danger mixed into the menu colour.
    pub fn danger_on_pop(&self, k: f32) -> C {
        let ((l1, c1, h1), (l2, c2, h2)) = (to_oklch(self.danger), to_oklch(self.pop));
        let turn = (h1 - h2 + 540.0).rem_euclid(360.0) - 180.0;
        oklch(l2 + (l1 - l2) * k, c2 + (c1 - c2) * k, h2 + turn * k).a(1.0)
    }
    /// The moving light for something of colour `c` (None: the accent): middle, rim, line.
    pub fn light(&self, c: Option<u32>) -> [C; 3] {
        if self.liquid {
            // a clear drop
            let w = C(1.0, 1.0, 1.0, 1.0);
            return if self.dark { [w.a(0.24), w.a(0.09), w.a(0.42)] } else { [w.a(0.72), w.a(0.34), w.a(0.95)] };
        }
        let (m, r, l, lo, hi) = self.light;
        let (cl, cc, ch) = to_oklch(c.map(C::hex).unwrap_or(self.acc));
        let c = oklch(cl.clamp(lo, hi), cc, ch);
        [c.a(m), c.a(r), c.a(l)]
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// The page's sizes in pixels of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sz {
    pub class: u8,
    /// pixels for one unit of the page
    pub s: f32,
    pub w: f32,
    pub h: f32,
    pub pad: f32,
    /// the chosen icon size (one of `ICONS`); what follows is as large as it says
    pub step: u32,
    /// a tile's width before the columns share what is there
    nw: f32,
    /// in a tile: the icon's top, and the gap under it
    pub top: f32,
    pub tg: f32,
    /// the type of the names (not rounded)
    pub nfs: f32,
    /// the icon in a row of Recent
    pub ri: f32,
    /// a row of All apps and of a category, and its icon
    pub ar: f32,
    pub ai: f32,
    /// a tile of the favourites
    pub cw: f32,
    pub ch: f32,
    /// the size's five columns: what they leave is Recent's width as it is made
    cw0: f32,
    /// the columns of the favourites
    pub cols: usize,
    /// how wide Recent is, and where the favourites begin
    pub rw: f32,
    pub fx: f32,
    /// a row of Recent, and how many there are
    pub fr: f32,
    pub rows: usize,
    pub ic: f32,
    pub gap: f32,
    pub sh: f32,
    pub hd: f32,
    pub ft: f32,
    pub ib: f32,
    /// type (not rounded)
    pub fs: f32,
    pub sfs: f32,
    /// the page area: its place in the panel
    pub bx: f32,
    pub by: f32,
    pub bw: f32,
    pub bh: f32,
    /// the height of its lists (under the heading)
    pub gh: f32,
}

impl Sz {
    /// `w`, `h`: the part of the monitor that is free of the bar, in pixels.
    pub fn new(w: f32, h: f32, scale: f32) -> Sz {
        let (uw, uh) = (w / scale, h / scale);
        let class = if uw < 1600.0 || uh < 800.0 {
            0
        } else if uw < 2300.0 || uh < 1200.0 {
            1
        } else {
            2
        };
        // (W, pad, cw, ch, fr, ic, gap, fs, sh, hd, ft, sfs, ib)
        let t: [f32; 13] = [
            [796.0, 16.0, 99.0, 94.0, 48.0, 42.0, 22.0, 13.0, 50.0, 34.0, 56.0, 18.0, 40.0],
            [880.0, 20.0, 108.0, 102.0, 51.0, 48.0, 28.0, 13.5, 54.0, 36.0, 62.0, 19.0, 42.0],
            [1010.0, 20.0, 124.0, 114.0, 57.0, 56.0, 32.0, 14.5, 60.0, 40.0, 70.0, 20.5, 46.0],
        ][class as usize];
        // five rows where there is room for them: three quarters of the free height at most, three rows at least
        let rest = t[1] + t[8] + 12.0 + t[9] + 14.0 + t[10];
        let list = (uh * 0.75 - rest).clamp(t[3] * 3.0, t[3] * 5.0);
        let high = rest + list;
        // too small a monitor: everything a little smaller
        let s = scale.min((w - 24.0 * scale).max(300.0) / t[0]).min((h - 18.0 * scale).max(200.0) / high);
        let p = |v: f32| (v * s).round();
        let (pad, cw, ch, hd, sh, ft) = (p(t[1]), p(t[2]), p(t[3]), p(t[9]), p(t[8]), p(t[10]));
        let w = p(t[0]);
        let by = pad + sh + p(12.0);
        let gh = p(list);
        let bh = hd + gh;
        let mut z = Sz { class, s, w, h: by + bh + p(14.0) + ft, pad, step: 0, nw: 0.0, top: 0.0, tg: 0.0, nfs: 0.0, ri: 0.0, ar: 0.0, ai: 0.0, cw, ch, cw0: cw, cols: 5, rw: 0.0, fx: 0.0, fr: 0.0, rows: 0, ic: 0.0, gap: p(t[6]), sh, hd, ft, ib: p(t[12]), fs: t[7] * s, sfs: t[11] * s, bx: pad, by, bw: w - 2.0 * pad, bh, gh };
        z.icons(ICON);
        z
    }
    /// Everything inside the menu for icons of `step` units: the panel, the search field and the bottom row stay.
    pub fn icons(&mut self, step: u32) {
        let step = icon_step(step as u64);
        // cell, names, row of Recent and its icon, row of All apps and its icon
        let (cw, ch, fs, fr, ri, ar, ai) = match step {
            24 => (72.0, 75.0, 11.0, 34.0, 20.0, 30.0, 18.0),
            28 => (78.0, 77.0, 11.5, 37.0, 22.0, 33.0, 20.0),
            32 => (84.0, 80.0, 12.0, 40.0, 24.0, 36.0, 22.0),
            36 => (90.0, 86.0, 12.5, 43.0, 26.0, 38.0, 24.0),
            40 => (96.0, 92.0, 12.5, 46.0, 28.0, 40.0, 26.0),
            48 => (108.0, 102.0, 13.5, 51.0, 31.0, 44.0, 28.0),
            56 => (118.0, 112.0, 14.0, 57.0, 36.0, 50.0, 34.0),
            _ => (128.0, 122.0, 14.5, 64.0, 42.0, 56.0, 40.0),
        };
        self.step = step;
        self.ic = self.p(step as f32);
        (self.nw, self.ch, self.fr, self.ri, self.ar, self.ai) = (self.p(cw), self.p(ch), self.p(fr), self.p(ri), self.p(ar), self.p(ai));
        (self.top, self.tg) = (self.p(9.0), self.p(6.0));
        self.nfs = fs * self.s;
        self.rows = ((self.gh + 1.0) / self.fr) as usize;
        self.split(0.0);
    }
    /// Where a group's name stands in a tile of height `h`.
    pub fn gname_y(&self, h: f32) -> f32 {
        h - self.p(3.0) - (1.28 * self.nfs).round()
    }
    /// Recent gets `rw` pixels (0: what five columns leave), the favourites the rest, with as many columns as fit.
    pub fn split(&mut self, rw: f32) {
        let made = self.bw - self.gap - 5.0 * self.cw0;
        let rw = if rw > 0.0 { rw } else { made };
        self.rw = rw.min((self.bw / 2.0).floor()).max(self.p(170.0)).round();
        self.fx = self.rw + self.gap;
        let w = self.bw - self.fx;
        self.cols = ((w / (self.nw * 0.94)) as usize).clamp(3, 8);
        self.cw = (w / self.cols as f32).floor();
    }
    /// The favourites' width.
    pub fn gw(&self) -> f32 {
        self.cols as f32 * self.cw
    }
    /// `v` units of the page in whole pixels.
    pub fn p(&self, v: f32) -> f32 {
        (v * self.s).round()
    }
    /// A thin line: whole pixels, never less than one.
    pub fn hair(&self) -> f32 {
        (self.s + 0.49).floor().max(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_sizes_are_the_pages() {
        for (w, h, pw, ph) in [(1366.0, 718.0, 796.0, 539.0), (1920.0, 1030.0, 880.0, 708.0), (2560.0, 1390.0, 1010.0, 786.0)] {
            let z = Sz::new(w, h, 1.0);
            assert_eq!((z.w, z.h), (pw, ph));
            for s in [1.25, 1.5, 1.75, 2.0] {
                let z = Sz::new(w * s, h * s, s);
                assert!((z.w - pw * s).abs() < 1.0 && (z.h - ph * s).abs() < 5.0, "{s}: {} {}", z.w, z.h);
                // everything on whole pixels
                for v in [z.w, z.h, z.pad, z.cw, z.ch, z.ic, z.rw, z.fx, z.by, z.bh] {
                    assert_eq!(v, v.round());
                }
                assert!(z.h <= h * s * 0.75 + 2.0 && (6..=7).contains(&z.cols) && z.fx + z.gw() <= z.bw);
                for (rw, cols) in [(1.0, 7..=8), (9999.0, 3..=5)] {
                    let mut z = z;
                    z.split(rw);
                    assert!(cols.contains(&z.cols) && z.fx + z.gw() <= z.bw && z.rw >= 169.0 * s && z.rw <= z.bw / 2.0, "{z:?}");
                }
            }
        }
        // too small: it shrinks and still fits
        let z = Sz::new(800.0, 400.0, 1.0);
        assert!(z.w <= 776.0 && z.h <= 384.0, "{z:?}");
    }

    #[test]
    fn every_icon_size_fits_on_whole_pixels() {
        for s in [1.0f32, 1.25, 1.5, 2.0] {
            let base = Sz::new(1920.0 * s, 1030.0 * s, s);
            for step in rtbcore::startmenu::ICONS {
                let mut z = base;
                z.icons(step);
                for v in [z.ic, z.cw, z.ch, z.fr, z.ri, z.ar, z.ai, z.top, z.tg, z.rw, z.fx] {
                    assert_eq!(v, v.round());
                }
                assert_eq!((z.w, z.h, z.rw), (base.w, base.h, base.rw), "the panel and Recent stay");
                assert!(z.nfs >= 11.0 * z.s && z.fx + z.gw() <= z.bw && z.top + z.ic + z.tg + 2.0 * (1.28 * z.nfs) <= z.ch + 1.0, "{step} {s}");
            }
        }
        let z = Sz::new(1920.0, 1030.0, 1.0);
        assert_eq!((z.ic, z.ch, z.fr, z.ri, z.cols, z.rows), (32.0, 80.0, 40.0, 24.0, 6, 12));
    }

    #[test]
    fn a_grey_accent_leaves_the_menu_grey() {
        for dark in [true, false] {
            let t = Ton::new(&Look { dark, accent: 0x808080, blur: true, motion: true, liquid: false });
            for c in [t.surf, t.tx, t.acc, t.pop] {
                assert!((c.0 - c.2).abs() < 0.02, "{c:?}");
            }
        }
    }
}
