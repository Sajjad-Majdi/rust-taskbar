//! Colour tokens: the old Win Tools bar look (light glass, tinted dark) + stronger liquid glass. The accent colour
//! (Windows' accent by default, or the user's pick) tints every surface a little (Sajjad's rule); nothing is pure
//! white or pure black.
use crate::gfx::C;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub dark: bool,
    pub glass: C,
    pub glass_strong: C,
    pub edge_top: C,
    pub edge_bottom: C,
    pub sheen: C,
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
    pub net_up: C,
    pub mem: C,
    pub shadow: f32,
    /// the shadow `glass` draws around its own plate: the same, or 0 in a live window (a window as big as its
    /// glass cannot show one; the islands get theirs from the shade window)
    pub glass_shadow: f32,
    /// opaque fallback when the backdrop blur is off
    pub solid: C,
    /// dark mode's raised surfaces (cards, plates, hover): a light colour of the page's own hue, laid over the page
    /// at a low alpha. A white veil turned the tinted dark page a milky grey (Sajjad 2026-12-01: «چرا رنگ‌ها توی دارک
    /// مود انقدر زشته»); this keeps the page's colour and only lifts it. Light mode: white.
    pub lift: C,
    /// the same hue, very dark: veils, bands and pressed surfaces that sink (never pure black)
    pub sink: C,
    /// group and section titles: a soft tinted light (dark), the second text colour (light)
    pub title: C,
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
    if dark { (l(0.92, 0.32), l(0.96, 0.46)) } else { (l(0.95, 0.62), l(0.97, 0.70)) }
}

impl Theme {
    pub fn new(dark: bool, accent: u32, strength: u8, transp: u8) -> Theme {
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
        let mut th = if dark {
            Theme {
                dark,
                glass: tint(C::hex(0x161C24).a(ga), acc, 0.07),
                glass_strong: tint(C::hex(0x1A2029).a(gs), acc, 0.07),
                edge_top: C::hex(0xFFFFFF).a(0.32),
                edge_bottom: C::hex(0xFFFFFF).a(0.05),
                sheen: C::hex(0xFFFFFF).a(0.12),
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
                net_up: C::hex(0xF2B84B),
                mem: C::hex(0xA98BFF),
                shadow: 1.0,
                glass_shadow: 1.0,
                solid: tint(C::hex(0x1A2029), acc, 0.07),
                lift,
                sink,
                title: hue_tone(acc, 0.80, 0.008, 0.034, 0.40, strength),
            }
        } else {
            Theme {
                dark,
                glass: tint(C::hex(0xEDF2F7).a(ga), acc, 0.06),
                glass_strong: tint(C::hex(0xF1F5F9).a(gs), acc, 0.06),
                edge_top: C::hex(0xFFFFFF).a(0.85),
                edge_bottom: C::hex(0x12283F).a(0.10),
                sheen: C::hex(0xFFFFFF).a(0.45),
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
                net_up: C::hex(0xB97C0C),
                mem: C::hex(0x7656DA),
                shadow: 0.58,
                glass_shadow: 0.52,
                solid: tint(C::hex(0xEEF2F6), acc, 0.06),
                lift: C::hex(0xFFFFFF),
                sink: C::hex(0x0E2238),
                title: C::hex(0x4D5966),
            }
        };
        // High transparency is liquid glass: a thinner sheen, so the screen behind really shows
        if transp > 50 {
            th.sheen = th.sheen.a(th.sheen.3 * (1.0 - (transp.min(100) - 50) as f32 / 100.0));
        }
        th
    }
}
