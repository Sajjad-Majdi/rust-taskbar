//! Colour tokens: the old Win Tools bar look (light glass, tinted dark) + stronger liquid glass. The accent colour
//! (Windows' accent by default, or the user's pick) tints every surface a little (Sajjad's rule); nothing is pure
//! white or pure black.
use crate::gfx::C;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub dark: bool,
    /// Liquid Glass: clearer glass, a thick rim that catches the light at its top and its foot
    pub liquid: bool,
    pub glass: C,
    pub glass_strong: C,
    /// the one-pixel edge of every glass: the light from above, its middle, its lower end
    pub edge: [C; 3],
    /// the soft light inside the glass at its top, the soft dark at its foot: it stands a little round
    pub sheen: C,
    pub sink: C,
    /// the shadow under an island, under a window that floats, under an icon: a close dark line where the thing
    /// stands, and a wide soft one below it (at 100 %)
    pub under_isl: [crate::gfx::Shade; 2],
    pub under_page: [crate::gfx::Shade; 2],
    pub under_icon: [crate::gfx::Shade; 2],
    pub text: C,
    pub text2: C,
    pub text3: C,
    pub accent: C,
    pub on_accent: C,
    pub accent_soft: C,
    pub hover: C,
    pub press: C,
    pub line: C,
    pub track: C,
    pub field: C,
    pub field_border: C,
    pub tile: C,
    pub tile_border: C,
    pub ok: C,
    pub warn: C,
    pub danger: C,
    pub mem: C,
    /// opaque fallback when the backdrop blur is off
    pub solid: C,
}

/// A colour of the accent's hue at lightness `l`; its chroma follows the Colour strength (`lo` at 0 %, `hi` at 100 %)
/// and never passes the share `cap` of the accent's own (a grey accent stays grey).
fn hue_tone(acc: C, l: f32, lo: f32, hi: f32, cap: f32, strength: u8) -> C {
    let (_, ac, ah) = to_oklch(acc);
    let k = strength.min(100) as f32 / 100.0;
    oklch(l, (lo + (hi - lo) * k).min(ac * cap), ah)
}

fn to_lin(x: f32) -> f32 {
    if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}
fn from_lin(x: f32) -> f32 {
    if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

/// sRGB -> OKLCH (L 0..1, chroma, hue in degrees); the same maths as Rust File Explorer.
pub fn to_oklch(c: C) -> (f32, f32, f32) {
    let (r, g, b) = (to_lin(c.0), to_lin(c.1), to_lin(c.2));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let ll = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s;
    let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
    let bb = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
    (ll, (a * a + bb * bb).sqrt(), bb.atan2(a).to_degrees().rem_euclid(360.0))
}

/// OKLCH -> sRGB; the chroma shrinks until the colour fits the sRGB gamut.
pub fn oklch(l: f32, c: f32, h: f32) -> C {
    let rgb = |c: f32| {
        let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
        let l_ = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
        let m_ = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
        let s_ = (l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
        (4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_, -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_, -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_)
    };
    let mut c = c.max(0.0);
    let ok = |x: f32| (-0.0005..=1.0005).contains(&x);
    for _ in 0..24 {
        let (r, g, b) = rgb(c);
        if ok(r) && ok(g) && ok(b) || c < 0.0005 {
            break;
        }
        c *= 0.85;
    }
    let (r, g, b) = rgb(c);
    C(from_lin(r.clamp(0.0, 1.0)), from_lin(g.clamp(0.0, 1.0)), from_lin(b.clamp(0.0, 1.0)), 1.0)
}

/// Rust File Explorer's rule: the accent colours every surface. The surface keeps its lightness and takes the
/// accent's hue at the chroma of the Colour strength (Subtle, Medium, Strong); a grey accent stays grey.
fn surface(base: C, acc: C, dark: bool, strength: u8) -> C {
    let (l, _, _) = to_oklch(base);
    let (_, ac, ah) = to_oklch(acc);
    // 0 % grey .. 50 % Rust File Explorer's Medium .. 100 % strong
    let k = strength.min(100) as f32 / 100.0;
    let want: f32 = if dark { 0.002 + 0.056 * k } else { 0.002 + 0.046 * k };
    oklch(l, want.min(ac * 0.6), ah).a(base.3)
}

/// Glass opacity for a Transparency percentage: islands, then panels. 0 % is solid; 100 % the clearest glass
/// that still keeps text readable.
/// How strongly Windows' blur shows behind the glass. Its blur is very strong and cannot be made weaker, so near
/// full transparency part of the sharp screen behind shows through it (Sajjad 2026-11-29: at the top end the glass
/// still looked nearly solid).
pub fn blur_k(transp: u8) -> f32 {
    if transp <= 60 { 1.0 } else { 1.0 - (transp.min(100) - 60) as f32 / 40.0 * 0.5 }
}

pub fn glass_alpha(dark: bool, transp: u8) -> (f32, f32) {
    if transp == 0 {
        return (1.0, 1.0);
    }
    let k = transp.min(100) as f32 / 100.0;
    let l = |a: f32, b: f32| a + (b - a) * k;
    // light glass stays light over a dark wallpaper: thinner light glass let the dark show through and turned the
    // islands a dirty grey, still looking dark (Sajjad 2026-11-28)
    // Windows' own blur behind (the host backdrop) is much stronger than a picture's: at full transparency the
    // menus and pages still looked nearly solid (Sajjad 2026-11-28), so the tint goes much thinner at the top end
    if dark { (l(0.92, 0.38), l(0.96, 0.50)) } else { (l(0.95, 0.62), l(0.97, 0.70)) }
}

/// How well `a` reads on `b` (WCAG: 1 not at all, 21 black on white).
pub fn contrast(a: C, b: C) -> f32 {
    let y = |c: C| 0.2126 * to_lin(c.0) + 0.7152 * to_lin(c.1) + 0.0722 * to_lin(c.2) + 0.05;
    let (a, b) = (y(a), y(b));
    a.max(b) / a.min(b)
}

/// `c` lighter (`up`) or darker, in its own hue, until it reads on `bg`.
fn reads(c: C, bg: C, want: f32, up: bool) -> C {
    let (mut l, ch, h) = to_oklch(c);
    let mut c = c;
    while contrast(c, bg) < want && (0.0..=1.0).contains(&l) {
        l += if up { 0.02 } else { -0.02 };
        c = oklch(l.clamp(0.0, 1.0), ch, h).a(c.3);
    }
    c
}

impl Theme {
    /// Liquid glass on this colour: its own colour goes a little into the glass, and everything on it reads.
    pub fn over(dark: bool, accent: u32, back: C) -> Theme {
        let mut t = Theme::styled(dark, accent, 0, 100, true);
        let (_, c, h) = to_oklch(back);
        let (gl, _, _) = to_oklch(t.glass);
        t.glass = oklch(gl, (c * 0.4).min(0.06), h).a(t.glass.3);
        let bg = back.mix(t.glass.a(1.0), t.glass.3);
        t.text = reads(t.text, bg, 4.5, dark);
        t.text2 = reads(t.text2, bg, 3.8, dark);
        t.text3 = reads(t.text3, bg, 3.0, dark);
        for c in [&mut t.accent, &mut t.ok, &mut t.warn, &mut t.danger, &mut t.mem] {
            *c = reads(*c, bg, 3.0, dark);
        }
        t.on_accent = if contrast(C::hex(0xF2F8FD), t.accent) > contrast(C::hex(0x04141F), t.accent) { C::hex(0xF2F8FD) } else { C::hex(0x04141F) };
        t.accent_soft = t.accent.a(t.accent_soft.3);
        t
    }
    /// On the way from this look to another one.
    pub fn mix(&self, o: &Theme, k: f32) -> Theme {
        let mut t = if k < 0.5 { *self } else { *o };
        t.edge = [0, 1, 2].map(|i| self.edge[i].mix(o.edge[i], k));
        macro_rules! all { ($($f:ident)*) => { $(t.$f = self.$f.mix(o.$f, k);)* } }
        all!(glass glass_strong sheen sink text text2 text3 accent on_accent accent_soft hover press line track field field_border tile tile_border ok warn danger mem solid);
        t
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(dark: bool, accent: u32, strength: u8, transp: u8) -> Theme {
        Theme::styled(dark, accent, strength, transp, false)
    }

    /// The colours, with the Liquid Glass look or without. Liquid glass is clearer (the screen behind shows more), its
    /// edge is bright at the top where the light comes in and again at its foot where the light leaves the thick glass,
    /// and the controls on it are clear plates with a light rim of their own. Solid (Transparency 0 %) stays solid.
    pub fn styled(dark: bool, accent: u32, strength: u8, transp: u8, liquid: bool) -> Theme {
        let mut t = Theme::base(dark, accent, strength, transp);
        if !liquid || transp == 0 {
            return t;
        }
        let white = C::hex(0xFFFFFF);
        t.liquid = true;
        let thin = |c: C, k: f32| c.a(c.3 * k);
        if dark {
            t.glass = thin(t.glass, 0.62);
            t.glass_strong = thin(t.glass_strong, 0.82);
            t.edge = [white.a(0.62), white.a(0.14), white.a(0.30)];
            t.sheen = white.a(0.17);
            t.sink = t.sink.a(0.10);
            t.tile = white.a(0.07);
            t.tile_border = white.a(0.20);
            t.hover = white.a(0.13);
            t.field = white.a(0.07);
            t.field_border = white.a(0.24);
        } else {
            t.glass = thin(t.glass, 0.6);
            t.glass_strong = thin(t.glass_strong, 0.8);
            t.edge = [white.a(1.0), white.a(0.42), white.a(0.75)];
            t.sheen = white.a(0.42);
            t.sink = t.sink.a(0.03);
            t.tile = white.a(0.34);
            t.tile_border = white.a(0.78);
            t.hover = white.a(0.34);
            t.field = white.a(0.42);
            t.field_border = white.a(0.85);
        }
        t
    }

    fn base(dark: bool, accent: u32, strength: u8, transp: u8) -> Theme {
        let acc = C::hex(accent);
        let (ga, gs) = glass_alpha(dark, transp);
        let tint = |base: C, _: C, _: f32| surface(base, acc, dark, strength);
        // the accent as text and controls: lighter in dark mode, deeper in light mode, so it always reads
        let lum = 0.2126 * acc.0 + 0.7152 * acc.1 + 0.0722 * acc.2;
        let accent_c = if dark {
            if lum < 0.55 { acc.mix(C::hex(0xFFFFFF), 0.35) } else { acc }
        } else if lum > 0.45 {
            acc.mix(C::hex(0x000000), 0.35)
        } else {
            acc
        };
        // dark mode's raised surfaces: light of the page's own hue (see `lift`)
        let lift = hue_tone(acc, 0.82, 0.012, 0.085, 0.75, strength);
        let sink = hue_tone(acc, 0.11, 0.004, 0.022, 0.30, strength);
        if dark {
            Theme {
                dark,
                liquid: false,
                glass: tint(C::hex(0x1B222B).a(ga), acc, 0.07),
                glass_strong: tint(C::hex(0x1A2029).a(gs), acc, 0.07),
                edge: [C::hex(0xFFFFFF).a(0.24), C::hex(0xFFFFFF).a(0.12), C::hex(0xFFFFFF).a(0.06)],
                sheen: C::hex(0xFFFFFF).a(0.10),
                sink: C(0.01, 0.02, 0.05, 0.14),
                under_isl: [(1.0, 1.6, 0.30), (5.0, 8.5, 0.52)],
                under_page: [(1.0, 2.0, 0.26), (8.0, 11.0, 0.50)],
                under_icon: [(0.6, 0.7, 0.22), (2.2, 2.6, 0.38)],
                text: C::hex(0xE8ECF2),
                text2: C::hex(0xA6B0BC),
                text3: C::hex(0x77828F),
                accent: accent_c,
                on_accent: C::hex(0x04141F),
                accent_soft: accent_c.a(0.20),
                hover: lift.a(0.12),
                press: lift.a(0.05),
                line: C::hex(0xFFFFFF).a(0.10),
                track: C::hex(0xFFFFFF).a(0.16),
                field: sink.a(0.44),
                field_border: C::hex(0xFFFFFF).a(0.16),
                tile: lift.a(0.075),
                tile_border: lift.a(0.12),
                ok: C::hex(0x4FD58A),
                warn: C::hex(0xF2B84B),
                danger: C::hex(0xFF6B6B),
                mem: C::hex(0xA98BFF),
                solid: tint(C::hex(0x1A2029), acc, 0.07),
            }
        } else {
            Theme {
                dark,
                liquid: false,
                glass: tint(C::hex(0xDEE6EF).a(ga), acc, 0.06),
                glass_strong: tint(C::hex(0xF1F5F9).a(gs), acc, 0.06),
                edge: [C::hex(0xFFFFFF).a(0.90), C::hex(0xB4C0CE).a(0.45), C::hex(0x0E2238).a(0.13)],
                sheen: C::hex(0xFFFFFF).a(0.22),
                sink: C(0.05, 0.13, 0.22, 0.05),
                under_isl: [(1.0, 1.5, 0.14), (5.0, 8.5, 0.27)],
                under_page: [(1.0, 2.0, 0.13), (8.0, 11.0, 0.30)],
                under_icon: [(0.6, 0.7, 0.12), (2.0, 2.4, 0.24)],
                text: C::hex(0x151B21),
                text2: C::hex(0x4D5966),
                text3: C::hex(0x6C7885),
                accent: accent_c,
                on_accent: C::hex(0xF2F8FD),
                accent_soft: accent_c.a(0.14),
                hover: C::hex(0x0E2238).a(0.07),
                press: C::hex(0x0E2238).a(0.12),
                line: C::hex(0x0E2238).a(0.11),
                track: C::hex(0x0E2238).a(0.18),
                field: C::hex(0xF7FAFC).a(0.70),
                field_border: C::hex(0x0E2238).a(0.20),
                tile: C::hex(0xF7FAFC).a(0.55),
                tile_border: C::hex(0x0E2238).a(0.10),
                ok: C::hex(0x1F8A4C),
                warn: C::hex(0xA86A00),
                danger: C::hex(0xC93636),
                mem: C::hex(0x7656DA),
                solid: tint(C::hex(0xEEF2F6), acc, 0.06),
            }
        }
    }
}
