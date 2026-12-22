//! Rust Taskbar's own Settings window (round 13, Sajjad 2026-11-29: «کل صفحه تنظیمات رو ... از نو طراحی بکنین ...
//! 4-5 تا گزینه ... هر بخش کلیک بکنین برید تنظیمات همون چیز»). One glass window of a fixed size: the five sections
//! listed on the left (the open one on a plate that glides to it), the open section's page on the right (a new page
//! slides in), the on/off card at the bottom of the list. Bar settings show live on the real bar under the window,
//! so the page draws no pictures of the bar. Layout is never mirrored; only Persian text runs right to left.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::{ACCENTS, Hit, g, glass, switch_fx};
use windows::Win32::Graphics::Direct2D::ID2D1Image;

/// The sections, top to bottom: icon, name.
/// (0.4.17: the Auto-hide section is gone; its one remaining choice, what a maximized app does, is in Layout)
pub const SECTIONS: [(u32, &str); 5] = [(0xE771, "Appearance"), (0xE8A1, "Layout"), (0xE80A, "Start"), (0xE9D9, "Status"), (g::SPARKLE, "AI")];
/// The AI section (an AI wallpaper error opens Settings there).
pub const SEC_AI: u8 = 4;

/// The window at 100 %: width and height (the same for every section), the list's width, the padding.
const WIN_W: f32 = 800.0;
const WIN_H: f32 = 468.0;
const NAV_W: f32 = 200.0;
const PAD: f32 = 16.0;
/// the gap between the list and the page
const MID: f32 = 20.0;
const NAV_ROW: f32 = 40.0;
const NAV_GAP: f32 = 4.0;
const ROW: f32 = 48.0;
/// the page title's band, a group name above a card, the gap between cards
const TITLE_H: f32 = 50.0;
const GROUP_H: f32 = 26.0;
const CARD_GAP: f32 = 14.0;
/// a new page comes in: how long, how far it moves
const PAGE_S: f32 = 0.15;
const PAGE_DY: f32 = 12.0;
/// motion of the list's plate and of a segmented choice's pill
const GLIDE_S: f32 = 0.16;
const ONOFF_H: f32 = 60.0;

/// One row of a page.
enum Row {
    /// icon, label, the choices (icon or 0, text, what a click does), the chosen one, motion key
    Seg(u32, String, Vec<(u32, &'static str, Hit)>, usize, String),
    /// icon, label, on, what a click does (the whole row), motion key
    Switch(u32, &'static str, bool, Hit, &'static str),
    /// slider index, icon, label, value 0..100, the text for 0
    Slider(usize, u32, &'static str, u8, &'static str),
    Accent,
    /// Start's own accent: like the bar, or one of the colours
    StartAccent,
    /// text box (0 the Gemini key), icon, label, the text shown while it is empty
    Field(u8, u32, &'static str, &'static str),
    /// icon, label, a dim detail after it, buttons (text, what a click does, accent coloured)
    Buttons(u32, String, String, Vec<(&'static str, Hit, bool)>),
}

/// Rows in one card, with a small name above it when the page has more than one card.
struct Group {
    name: Option<&'static str>,
    rows: Vec<Row>,
}

impl Group {
    fn h(&self, s: f32) -> f32 {
        ((if self.name.is_some() { GROUP_H } else { 0.0 }) + self.rows.len() as f32 * ROW + 4.0) * s
    }
}

/// The AI search account's provider as people know it.
pub fn provider_name(id: &str) -> &'static str {
    match id {
        "mistral" => "Mistral",
        _ => "DeepSeek",
    }
}

/// The AI search sign-ins kept on this PC, as `rtb ai-status` shows them: (provider id, what its row says). The sites
/// give no account name to the app, so the row says it is signed in.
pub fn ai_accounts() -> Vec<(String, String)> {
    let st = rtbcore::aiweb::status();
    ["deepseek", "mistral"]
        .into_iter()
        .filter(|p| st[*p]["signed_in"].as_bool() == Some(true))
        .map(|p| (p.to_string(), "Signed in".to_string()))
        .collect()
}

/// The Account rows of Settings > AI: each signed-in site with its Sign out, then one row with the sign-in buttons of
/// the sites not signed in (SetBtn 1 / 2 sign in to DeepSeek / Mistral, 3 / 4 sign out of them).
fn account_rows(m: &Model) -> Vec<Row> {
    let sites = [("deepseek", "Sign in with DeepSeek"), ("mistral", "Sign in with Mistral")];
    let mut rows = vec![];
    let mut out = vec![];
    for (i, (id, sign_in)) in sites.into_iter().enumerate() {
        match m.ai_accounts.iter().find(|a| a.0 == id) {
            Some((_, detail)) => rows.push(Row::Buttons(0xE77B, provider_name(id).into(), detail.clone(), vec![("Sign out", Hit::SetBtn(3 + i as u8), false)])),
            None => out.push((sign_in, Hit::SetBtn(1 + i as u8), true)),
        }
    }
    if !out.is_empty() {
        rows.push(Row::Buttons(0xE77B, "Account".into(), String::new(), out));
    }
    rows
}

/// The page of section `sec`.
fn page(m: &Model, sec: u8) -> Vec<Group> {
    let c = &m.cfg;
    let two = |a: (u32, &'static str), b: (u32, &'static str), o: u8| vec![(a.0, a.1, Hit::SetOpt(o, 0)), (b.0, b.1, Hit::SetOpt(o, 1))];
    match sec {
        0 => vec![Group {
            name: None,
            rows: vec![
                Row::Seg(
                    0xE793,
                    "Theme".into(),
                    vec![(0xE770, "Windows", Hit::SetOpt(0, 0)), (g::MOON, "Dark", Hit::SetOpt(0, 1)), (g::SUN, "Light", Hit::SetOpt(0, 2))],
                    match c.theme {
                        ThemeMode::Auto => 0,
                        ThemeMode::Dark => 1,
                        ThemeMode::Light => 2,
                    },
                    "theme".into(),
                ),
                Row::Accent,
                Row::Slider(0, 0xE7E6, "Colour strength", c.strength, "Grey"),
                Row::Slider(1, 0xE81E, "Transparency", c.transp, "Solid"),
            ],
        }],
        // the bar's shape and places, then the one choice for maximized apps (Sajjad 2026-12-01: it replaced the
        // per-island auto-hide, the full-width bar's Shown / Auto-hide and "Islands: Hide / Keep shown"). A row that
        // means nothing in the mode shown is not there (and the bar ignores its value)
        1 => {
            let mut bar = vec![Row::Seg(0xE8A1, "Bar".into(), two((0xE8A1, "Islands"), (0xE7FB, "Full width"), 35), c.full as usize, "bar".into())];
            if c.full {
                bar.push(Row::Seg(0xE74A, "Position".into(), two((0xE74B, "Bottom"), (0xE74A, "Top"), 42), c.full_top as usize, "fullpos".into()));
            }
            // apps at the centre or the left of the bottom row: not for an apps island dragged to another edge
            if c.full || c.isl_pos[APPS].is_none() {
                bar.push(Row::Seg(g::APPS, "Apps".into(), two((0xE8E3, "Centre"), (0xE8E4, "Left"), 36), c.apps_left as usize, "apps".into()));
            }
            bar.push(Row::Seg(
                0xE740,
                "Icon size".into(),
                vec![(0xE71F, "Small", Hit::SetOpt(44, 0)), (0xE73E, "Normal", Hit::SetOpt(44, 1)), (0xE740, "Large", Hit::SetOpt(44, 2))],
                c.icon_size.min(2) as usize,
                "iconsz".into(),
            ));
            bar.push(Row::Seg(0xE8FD, "Combine buttons".into(), two((0xE8FD, "Always"), (0xE737, "Never"), 43), c.never_combine as usize, "combine".into()));
            // what the left island holds, or no left island (it comes back with what it held)
            bar.push(Row::Seg(0xE7C4, "Left island".into(), vec![(0xE8FD, "Workspaces", Hit::SetOpt(12, 0)), (0xE7C4, "Desktops", Hit::SetOpt(12, 1)), (0xE711, "Off", Hit::SetOpt(30, 2))], c.left.min(2) as usize, "left".into()));
            bar.push(Row::Seg(g::SEARCH, "Search opens".into(), two((0xE740, "Centre"), (0xE74B, "Bottom"), 4), if c.launcher_center { 0 } else { 1 }, "search".into()));
            bar.push(Row::Switch(0xE8A3, "Magnify icons", c.magnify, Hit::SetOpt(14, 0), "mag"));
            bar.push(Row::Switch(0xE7F4, "Show desktop strip", c.show_desktop, Hit::SetOpt(40, 0), "showdesk"));
            // an island dragged somewhere stays there; Default puts every island back in its usual place. Shown
            // only once one was moved (islands are dragged on the bar itself), never on the full-width bar
            if c.isl_pos.iter().any(Option::is_some) && !c.full {
                bar.push(Row::Seg(0xE7C2, "Island places".into(), two((0xE7C2, "Moved"), (0xE72C, "Default"), 37), 0, "places".into()));
            }
            let mut max = vec![Row::Switch(0xE8F5, "Auto-hide the bar", c.auto_hide, Hit::SetOpt(41, 0), "autohide")];
            if !c.auto_hide {
                max.push(Row::Seg(0xE740, "Maximized apps".into(), two((0xE740, "Full screen"), (0xE7FB, "Reserve space"), 39), (c.max_mode == MAX_RESERVE) as usize, "max".into()));
            }
            // only where the bar can be away
            if c.auto_hide || c.max_mode != MAX_RESERVE {
                max.push(Row::Switch(0xE7ED, "Show the bar when an app calls", c.more.call_shows, Hit::SetOpt(75, 0), "calls"));
            }
            vec![Group { name: Some("Bar"), rows: bar }, Group { name: Some("Behaviour"), rows: max }]
        }
        // the live meter; VPN tiles are not set here: each VPN app found shows its own tile in Quick Settings and
        // is moved between its pages by dragging there (Sajjad 2026-11-29)
        2 => start_page(m),
        3 => vec![Group {
            name: Some("Clock"),
            rows: vec![
                Row::Seg(0xE823, "Hours".into(), two((0, "24"), (0, "12"), 45), c.more.clock_12h as usize, "ck45".into()),
                Row::Seg(0xE8D2, "Digits".into(), two((0, "Persian"), (0, "Latin"), 46), c.more.clock_latin as usize, "ck46".into()),
                Row::Seg(0xE787, "Date".into(), two((0, "Persian"), (0, "Gregorian"), 47), c.more.clock_greg as usize, "ck47".into()),
                Row::Switch(0xE916, "Seconds", c.more.clock_secs, Hit::SetOpt(48, 0), "ck48"),
            ],
        }, Group {
            name: Some("Signs"),
            rows: vec![
                Row::Switch(crate::signs::BELL, "Unread notifications", c.more.sign_notifs, Hit::SetOpt(70, 0), "sg70"),
                Row::Switch(g::MOON, "Do not disturb", c.more.sign_dnd, Hit::SetOpt(74, 0), "sg74"),
                Row::Switch(0xE88E, "USB drives", c.more.sign_usb, Hit::SetOpt(71, 0), "sg71"),
                Row::Switch(0xE749, "Printer at work", c.more.sign_print, Hit::SetOpt(73, 0), "sg73"),
                Row::Switch(0xE777, "Restart for updates", c.more.sign_restart, Hit::SetOpt(72, 0), "sg72"),
            ],
        }, Group {
            name: Some("Meter"),
            rows: vec![
                Row::Switch(0xE8CE, "Internet speed", c.meter, Hit::SetOpt(2, 0), "2"),
                Row::Switch(0xE950, "Processor (CPU)", c.meter_cpu, Hit::SetOpt(20, 0), "20"),
                Row::Switch(0xE964, "Memory (RAM)", c.meter_ram, Hit::SetOpt(21, 0), "21"),
                Row::Switch(0xE7F4, "Graphics card (GPU)", c.meter_gpu, Hit::SetOpt(3, 0), "3"),
            ],
        }],
        _ => {
            let mut wall = vec![Row::Switch(0xEB9F, "Make wallpapers with AI", m.ai_on, Hit::SetOpt(7, 0), "7")];
            if m.ai_on {
                wall.push(Row::Seg(0xE945, "Picture maker".into(), two((0xE734, "Free"), (0xE8D7, "Own key"), 9), m.ai_gemini as usize, "maker".into()));
            }
            vec![
                Group { name: Some("Search"), rows: account_rows(m) },
                Group { name: Some("Wallpapers"), rows: wall },
                Group { name: Some("Own key"), rows: vec![Row::Field(0, 0xE8D7, "Gemini key", "Paste your key")] },
            ]
        }
    }
}

/// Everything about the Start page (the quick choices are on the page itself: its pencil, its edges, a right click).
fn start_page(m: &Model) -> Vec<Group> {
    let c = &m.cfg;
    let st = &c.st;
    let seg = |gl: u32, name: &str, o: u8, items: &[&'static str], cur: usize| Row::Seg(gl, name.into(), items.iter().enumerate().map(|(k, t)| (0, *t, Hit::SetOpt(o, k as u8))).collect(), cur, format!("st{o}"));
    let hid = |k: &str| c.start_hidden.iter().any(|x| x == k);
    let mut look = vec![Row::StartAccent, Row::Switch(0xE790, "Own colour and transparency", st.transp.is_some() || st.tint.is_some(), Hit::SetOpt(59, 0), "st59")];
    if st.transp.is_some() || st.tint.is_some() {
        look.push(Row::Slider(2, 0xE7E6, "Colour strength", st.tint.unwrap_or(c.strength), "Grey"));
        look.push(Row::Slider(3, 0xE81E, "Transparency", st.transp.unwrap_or(c.transp), "Solid"));
    }
    look.push(seg(0xE71A, "Corners", 61, &["Small", "Medium", "Round", "Full"], [8, 16, 24, 32].iter().position(|r| *r == st.radius).unwrap_or(9)));
    let mut back = vec![];
    if !st.hide.is_empty() {
        let n = st.hide.len();
        back.push(Row::Buttons(0xED1A, "Hidden apps".into(), n.to_string(), vec![("Show again", Hit::SetOpt(64, 0), false)]));
    }
    let mut btns = vec![("Default look", Hit::SetOpt(65, 0), false)];
    if m.steps.can().0 {
        btns.insert(0, ("Undo", Hit::EUndo, true));
    }
    back.push(Row::Buttons(g::RESTART, "Reset".into(), String::new(), btns));
    vec![
        Group {
            name: Some("Page"),
            rows: vec![
                Row::Buttons(0xE70F, "Customise on the page".into(), String::new(), vec![("Open", Hit::SetOpt(67, 0), true)]),
                seg(0xE740, "Size", 62, &["Small", "Normal", "Large"], page_step(st).unwrap_or(9) as usize),
                seg(g::SEARCH, "Search field", 55, &["Top", "Bottom"], st.field_low as usize),
                seg(g::APPS, "Opens with", 57, &["Sections", "All apps"], st.opens_all as usize),
            ],
        },
        Group {
            name: Some("Icons"),
            rows: vec![
                seg(0xE8B9, "Icon size", 50, &["Small", "Normal", "Large"], st.icon as usize),
                seg(0xE8C4, "Density", 51, &["Compact", "Normal", "Roomy"], st.dense as usize),
                Row::Switch(0xE8D2, "Names", st.names, Hit::SetOpt(52, 0), "st52"),
                Row::Seg(0xF0E2, "Columns".into(), vec![(0, "Auto", Hit::SetOpt(53, 0)), (0, "6", Hit::SetOpt(53, 6)), (0, "8", Hit::SetOpt(53, 8)), (0, "10", Hit::SetOpt(53, 10))], [0, 6, 8, 10].iter().position(|x| *x == st.cols).unwrap_or(9), "st53".into()),
                seg(0xE8CB, "Order in folders", 54, &["Use", "Name", "Own"], st.sort as usize),
            ],
        },
        Group {
            name: Some("Sections"),
            rows: vec![
                seg(0xE8FD, "All apps", 63, &["Left", "Right", "Off"], if hid(SEC_ALL) { 2 } else { c.start_all_right as usize }),
                Row::Switch(g::PIN, "Pinned", !hid(SEC_FAVS), Hit::SetOpt(66, 0), "st660"),
                Row::Switch(0xE735, "Frequent", !hid(SEC_FREQ), Hit::SetOpt(66, 1), "st661"),
                Row::Switch(0xE896, "Recently added", !hid(SEC_RECENT), Hit::SetOpt(66, 2), "st662"),
                Row::Switch(0xF168, "Groups", !hid(SEC_PINNED), Hit::SetOpt(66, 3), "st663"),
            ],
        },
        Group {
            name: Some("Search looks through"),
            rows: vec![
                Row::Switch(g::DOC, "Files", st.look_in[0], Hit::SetOpt(56, 0), "st560"),
                Row::Switch(g::SETTINGS, "Windows settings", st.look_in[1], Hit::SetOpt(56, 1), "st561"),
                Row::Switch(g::WINDOW, "Open windows", st.look_in[2], Hit::SetOpt(56, 2), "st562"),
                Row::Switch(g::SPARKLE, "AI", st.look_in[3], Hit::SetOpt(56, 3), "st563"),
            ],
        },
        Group { name: Some("Look"), rows: look },
        Group { name: Some("Back"), rows: back },
    ]
}

/// The window; also the slider tracks (colour strength, transparency) for dragging. `backdrop`: the screen
/// behind, blurred (screenshots; the live window gets Windows' own blur behind it).
#[allow(clippy::too_many_arguments)]
pub fn draw_settings(cv: &Canvas, t: &Theme, m: &mut Model, w: f32, h: f32, s: f32, hover: Option<Hit>, backdrop: Option<&ID2D1Image>) -> (R, Vec<(R, Hit)>, Vec<R>) {
    let pw = (WIN_W * s).min(w - 16.0 * s).round();
    let ph = (WIN_H * s).min(h - 16.0 * s).round();
    // a little above the middle: the bar stays in sight under it and shows every change live
    let panel = R::new(((w - pw) / 2.0).round(), ((h - ph) / 2.0 - 30.0 * s).max(8.0 * s).round(), pw, ph);
    glass(cv, t, panel, 24.0 * s, s, backdrop, true, m.cfg.blur);
    let sec = m.set_sec.min(SECTIONS.len() as u8 - 1);
    let mut hits: Vec<(R, Hit)> = vec![];
    let mut sliders = vec![R::default(); 4];
    nav(cv, t, m, panel, sec, s, hover, &mut hits);
    onoff(cv, t, m, panel, s, hover, &mut hits);
    let mut page_hits = vec![];
    let body = content(cv, t, m, panel, sec, s, hover, &mut page_hits, &mut sliders);
    // what scrolled out of sight cannot be clicked; only the visible part of a row can (the text box's clear
    // button stays first: it lies on top of its box)
    page_hits.retain_mut(|(r, _)| {
        if r.cy() < body.y || r.cy() > body.b() {
            return false;
        }
        let (y0, y1) = (r.y.max(body.y), r.b().min(body.b()));
        *r = R::new(r.x, y0, r.w, y1 - y0);
        true
    });
    for sl in sliders.iter_mut() {
        if sl.cy() < body.y || sl.cy() > body.b() {
            *sl = R::default();
        }
    }
    page_hits.extend(hits);
    (panel, page_hits, sliders)
}

/// The list of sections: the open one on an accent plate (it glides to a new one), hover and press on the rest.
#[allow(clippy::too_many_arguments)]
fn nav(cv: &Canvas, t: &Theme, m: &mut Model, panel: R, sec: u8, s: f32, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>) {
    let x = panel.x + PAD * s;
    let y0 = panel.y + PAD * s;
    let step = ((NAV_ROW + NAV_GAP) * s).round();
    let (rw, rh) = (NAV_W * s, (NAV_ROW * s).round());
    let v = m.fx.get("set:nav", sec as f32, GLIDE_S);
    for i in 0..SECTIONS.len() {
        let r = R::new(x, y0 + i as f32 * step, rw, rh);
        let hh = Hit::SetNav(i as u8);
        let hk = m.fx.get(&format!("set:navh{i}"), if hover == Some(hh) && i != sec as usize { 1.0 } else { 0.0 }, 0.1);
        if hk > 0.001 {
            cv.fill_round(r, 10.0 * s, t.hover.a(t.hover.3 * hk));
        }
        if m.pressed == Some(hh) {
            cv.fill_round(r, 10.0 * s, t.press);
        }
        hits.push((r, hh));
    }
    let plate = R::new(x, (y0 + v * step).round(), rw, rh);
    cv.fill_round(plate, 10.0 * s, t.accent.a(if t.dark { 0.17 } else { 0.13 }));
    cv.fill_round(R::new(plate.x + 5.0 * s, (plate.cy() - 8.0 * s).round(), 3.0 * s, 16.0 * s), 1.5 * s, t.accent);
    for (i, (gl, name)) in SECTIONS.iter().enumerate() {
        let r = R::new(x, y0 + i as f32 * step, rw, rh);
        let on = (1.0 - (v - i as f32).abs()).clamp(0.0, 1.0);
        cv.glyph(*gl, R::new(r.x + 16.0 * s, r.y, 20.0 * s, r.h), 15.0 * s, t.text2.mix(t.accent, on));
        cv.text(name, R::new(r.x + 46.0 * s, r.y, r.w - 52.0 * s, r.h), 13.5 * s, if i == sec as usize { 600 } else { 500 }, Align::Left, t.text);
    }
}

/// The on/off card at the bottom of the list: Rust Taskbar on (it replaces the Windows taskbar and starts with
/// Windows) or off; the whole card takes the click.
fn onoff(cv: &Canvas, t: &Theme, m: &mut Model, panel: R, s: f32, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>) {
    let on = !m.standalone;
    let card = R::new(panel.x + PAD * s, (panel.b() - PAD * s - ONOFF_H * s).round(), NAV_W * s, (ONOFF_H * s).round());
    let hh = Hit::SetOpt(8, 0);
    let hot = hover == Some(hh);
    let hk = m.fx.get("set:onoffh", if hot { 1.0 } else { 0.0 }, 0.1);
    cv.fill_round(card, 14.0 * s, t.tile);
    if hk > 0.001 {
        cv.fill_round(card, 14.0 * s, t.hover.a(t.hover.3 * hk));
    }
    if m.pressed == Some(hh) {
        cv.fill_round(card, 14.0 * s, t.press);
    }
    cv.stroke_round(card, 14.0 * s, t.tile_border, 1.0);
    let badge = R::new(card.x + 12.0 * s, (card.cy() - 16.0 * s).round(), 32.0 * s, 32.0 * s);
    let bk = m.fx.get("set:onoffb", if on { 1.0 } else { 0.0 }, 0.18);
    cv.fill_round(badge, 10.0 * s, t.track.mix(t.accent, bk));
    cv.glyph(g::POWER, badge, 15.0 * s, t.text2.mix(t.on_accent, bk));
    let sw = R::new(card.r() - 12.0 * s - 40.0 * s, (card.cy() - 11.0 * s).round(), 40.0 * s, 22.0 * s);
    let tx = badge.r() + 10.0 * s;
    let tw = sw.x - 8.0 * s - tx;
    cv.text("Rust Taskbar", R::new(tx, card.y + 10.0 * s, tw, 21.0 * s), 13.5 * s, 600, Align::Left, t.text);
    cv.text(&format!("Version {}", env!("CARGO_PKG_VERSION")), R::new(tx, card.y + 31.0 * s, tw, 18.0 * s), 12.0 * s, 400, Align::Left, t.text2);
    switch_fx(cv, t, m, "set:onoff", sw, on, hot, s);
    hits.push((card, hh));
}

/// The open section's page: its name, then its cards (they scroll inside the page when taller than it). Gives the
/// rectangle the cards scroll in.
#[allow(clippy::too_many_arguments)]
fn content(cv: &Canvas, t: &Theme, m: &mut Model, panel: R, sec: u8, s: f32, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>, sliders: &mut [R]) -> R {
    let cx = panel.x + (PAD + NAV_W + MID) * s;
    let cw = panel.r() - PAD * s - cx;
    // a new page slides in from the side of the list it came from and fades in
    let k = m.fx.get("set:pg", 1.0, PAGE_S);
    let dy = ((1.0 - k) * PAGE_DY * s * m.set_dir).round();
    let top = panel.y + (PAD + TITLE_H) * s;
    let body = R::new(cx - 8.0 * s, top, cw + 16.0 * s, panel.b() - PAD * s - top);
    let layer = k < 0.999 && cv.push_opacity(panel, k);
    cv.text(SECTIONS[sec as usize].1, R::new(cx + 2.0 * s, panel.y + PAD * s + 4.0 * s + dy, cw, 32.0 * s), 20.0 * s, 600, Align::Left, t.text);
    let groups = page(m, sec);
    let total = groups.iter().map(|gr| gr.h(s)).sum::<f32>() + CARD_GAP * s * groups.len().saturating_sub(1) as f32;
    let max_scroll = (total - body.h).max(0.0);
    m.set_scroll = m.set_scroll.clamp(0.0, max_scroll);
    cv.clip(body);
    let mut y = top - m.set_scroll + dy;
    for gr in &groups {
        if let Some(name) = gr.name {
            cv.text(name, R::new(cx + 4.0 * s, y, cw - 8.0 * s, (GROUP_H - 6.0) * s), 12.5 * s, 600, Align::Left, t.text2);
            y += GROUP_H * s;
        }
        let card = R::new(cx, y, cw, gr.rows.len() as f32 * ROW * s + 4.0 * s);
        cv.fill_round(card, 14.0 * s, t.tile);
        cv.stroke_round(card, 14.0 * s, t.tile_border, 1.0);
        let mut ry = card.y + 2.0 * s;
        for (i, row) in gr.rows.iter().enumerate() {
            let rr = R::new(card.x + 14.0 * s, ry, card.w - 28.0 * s, ROW * s);
            if i > 0 {
                cv.line(rr.x + 40.0 * s, ry, rr.r(), ry, t.line, 1.0);
            }
            draw_row(cv, t, m, row, rr, card, s, hover, hits, sliders);
            ry += ROW * s;
        }
        y = card.b() + CARD_GAP * s;
    }
    cv.unclip();
    if layer {
        cv.pop_layer();
    }
    if max_scroll > 0.5 {
        let vis = body.h / (body.h + max_scroll);
        let th = (body.h * vis).max(30.0 * s);
        let ty = body.y + (body.h - th) * (m.set_scroll / max_scroll);
        cv.fill_round(R::new(panel.r() - 7.0 * s, ty, 3.0 * s, th), 1.5 * s, t.text3.a(0.5));
    }
    body
}

/// A row's icon chip and label (and a dim detail after the label), the label ending before `right`.
#[allow(clippy::too_many_arguments)]
fn label(cv: &Canvas, t: &Theme, rr: R, glyph: u32, text: &str, detail: &str, right: f32, s: f32) {
    let chip = R::new(rr.x, (rr.cy() - 14.0 * s).round(), 28.0 * s, 28.0 * s);
    cv.fill_round(chip, 8.0 * s, t.accent.a(if t.dark { 0.18 } else { 0.12 }));
    cv.glyph(glyph, chip, 13.0 * s, t.accent);
    let lx = chip.r() + 12.0 * s;
    row_text(cv, text, R::new(lx, rr.y, right - lx, rr.h), 13.5 * s, 500, t.text);
    let end = lx + cv.measure(text, 13.5 * s, 500);
    if !detail.is_empty() && right - end > 40.0 * s {
        // a Persian name starts right after the label too (it runs right to left inside its own box)
        row_text(cv, detail, R::new(end + 10.0 * s, rr.y, right - end - 10.0 * s, rr.h), 12.5 * s, 400, t.text2);
    }
}

/// A row's text at the row's left: Persian reads right to left in Vazirmatn, still starting beside the icon (the row
/// is never mirrored).
fn row_text(cv: &Canvas, text: &str, r: R, size: f32, weight: u32, c: C) {
    if is_rtl_text(text) {
        cv.text_font(text, r, Font::Fa, size, weight, Align::Left, c, true);
    } else {
        cv.text(text, r, size, weight, Align::Left, c);
    }
}

/// A segmented choice ending at `right`: the accent pill glides to the chosen one; hover and press on the others.
#[allow(clippy::too_many_arguments)]
fn seg(cv: &Canvas, t: &Theme, m: &mut Model, right: f32, cy: f32, items: &[(u32, &'static str, Hit)], cur: usize, key: &str, s: f32, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>) -> R {
    let fs = 12.0 * s;
    let iw = items.iter().map(|(gl, tx, _)| cv.measure(tx, fs, 500) + if *gl != 0 { 18.0 * s } else { 0.0 }).fold(0.0, f32::max) + 26.0 * s;
    let iw = iw.max(64.0 * s).round();
    let hh = (32.0 * s).round();
    let r0 = R::new((right - iw * items.len() as f32).round(), (cy - hh / 2.0).round(), iw * items.len() as f32, hh);
    cv.fill_round(r0, 10.0 * s, t.field);
    cv.stroke_round(r0, 10.0 * s, t.tile_border, 1.0);
    let chosen = cur < items.len();
    let v = m.fx.get(&format!("seg:{key}"), cur.min(items.len().saturating_sub(1)) as f32, GLIDE_S);
    for (k, (_, _, hit)) in items.iter().enumerate() {
        let r = R::new(r0.x + k as f32 * iw, r0.y, iw, hh).inset(2.0 * s, 2.0 * s);
        if k != cur {
            if m.pressed == Some(*hit) {
                cv.fill_round(r, 8.0 * s, t.press);
            } else if hover == Some(*hit) {
                cv.fill_round(r, 8.0 * s, t.hover);
            }
        }
    }
    if chosen {
        cv.fill_round(R::new(r0.x + v * iw, r0.y, iw, hh).inset(2.0 * s, 2.0 * s), 8.0 * s, t.accent);
    }
    for (k, (gl, tx, hit)) in items.iter().enumerate() {
        let r = R::new(r0.x + k as f32 * iw, r0.y, iw, hh).inset(2.0 * s, 2.0 * s);
        let on = if chosen { (1.0 - (v - k as f32).abs()).clamp(0.0, 1.0) } else { 0.0 };
        let fg = t.text.mix(t.on_accent, on);
        let tw = cv.measure(tx, fs, 500);
        let gw = if *gl != 0 { 18.0 * s } else { 0.0 };
        let gx = (r.cx() - (tw + gw) / 2.0).round();
        if *gl != 0 {
            cv.glyph(*gl, R::new(gx, r.y, 13.0 * s, r.h), 11.0 * s, fg);
        }
        cv.text(tx, R::new(gx + gw, r.y, tw + 4.0 * s, r.h), fs, 500, Align::Left, fg);
        hits.push((r, *hit));
    }
    r0
}

/// A button ending at `right`: accent coloured (sign in) or plain; hover and press.
#[allow(clippy::too_many_arguments)]
fn button(cv: &Canvas, t: &Theme, m: &mut Model, right: f32, cy: f32, text: &str, hit: Hit, accent: bool, s: f32, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>) -> R {
    let fs = 12.5 * s;
    let bw = (cv.measure(text, fs, 600) + 28.0 * s).round();
    let r = R::new((right - bw).round(), (cy - 16.0 * s).round(), bw, (32.0 * s).round());
    let hk = m.fx.get(&format!("setb:{hit:?}"), if hover == Some(hit) { 1.0 } else { 0.0 }, 0.1);
    let pk = if m.pressed == Some(hit) { 1.0 } else { 0.0 };
    if accent {
        let a = if t.dark { 0.18 } else { 0.12 } + 0.08 * hk + 0.08 * pk;
        cv.fill_round(r, 10.0 * s, t.accent.a(a));
        cv.text(text, r, fs, 600, Align::Center, t.accent);
    } else {
        cv.fill_round(r, 10.0 * s, t.field);
        if hk > 0.001 {
            cv.fill_round(r, 10.0 * s, t.hover.a(t.hover.3 * hk));
        }
        if pk > 0.0 {
            cv.fill_round(r, 10.0 * s, t.press);
        }
        cv.stroke_round(r, 10.0 * s, t.tile_border, 1.0);
        cv.text(text, r, fs, 600, Align::Center, t.text);
    }
    hits.push((r, hit));
    r
}

#[allow(clippy::too_many_arguments)]
fn draw_row(cv: &Canvas, t: &Theme, m: &mut Model, row: &Row, rr: R, card: R, s: f32, hover: Option<Hit>, hits: &mut Vec<(R, Hit)>, sliders: &mut [R]) {
    let hov = |hh: Hit| hover == Some(hh);
    match row {
        Row::Seg(glyph, text, items, cur, key) => {
            let r0 = seg(cv, t, m, rr.r(), rr.cy(), items, *cur, key, s, hover, hits);
            label(cv, t, rr, *glyph, text, "", r0.x - 10.0 * s, s);
        }
        Row::Switch(glyph, text, on, hh, key) => {
            // the whole row takes the click
            let plate = R::new(card.x + 4.0 * s, rr.y + 3.0 * s, card.w - 8.0 * s, rr.h - 6.0 * s);
            let hk = m.fx.get(&format!("setr:{key}"), if hov(*hh) { 1.0 } else { 0.0 }, 0.1);
            if hk > 0.001 {
                cv.fill_round(plate, 10.0 * s, t.hover.a(t.hover.3 * 0.7 * hk));
            }
            if m.pressed == Some(*hh) {
                cv.fill_round(plate, 10.0 * s, t.press);
            }
            let sw = R::new(rr.r() - 44.0 * s, (rr.cy() - 11.0 * s).round(), 44.0 * s, 22.0 * s);
            label(cv, t, rr, *glyph, text, "", sw.x - 10.0 * s, s);
            switch_fx(cv, t, m, &format!("set:{key}"), sw, *on, hov(*hh), s);
            hits.push((plate, *hh));
        }
        Row::Slider(i, glyph, text, v, zero) => {
            let tw = 180.0 * s;
            let track = R::new(rr.r() - tw - 8.0 * s, rr.cy() - 2.0 * s, tw, 4.0 * s);
            label(cv, t, rr, *glyph, text, "", track.x - 70.0 * s, s);
            let k = *v as f32 / 100.0;
            cv.fill_round(track, 2.0 * s, t.track);
            cv.fill_round(R::new(track.x, track.y, track.w * k, track.h), 2.0 * s, t.accent);
            let kx = track.x + track.w * k;
            let grab = m.fx.get(&format!("setk:{i}"), if hov(Hit::QSlider(*i)) { 1.0 } else { 0.0 }, 0.1);
            cv.circle(kx, track.cy(), (8.0 + 1.5 * grab) * s, t.accent, true, 0.0);
            cv.circle(kx, track.cy(), 4.0 * s, t.on_accent, true, 0.0);
            let val = if *v == 0 { zero.to_string() } else { format!("{v}%") };
            cv.text(&val, R::new(track.x - 64.0 * s, rr.y, 50.0 * s, rr.h), 12.5 * s, 500, Align::Right, t.text2);
            // the whole track area takes the press, a little taller than the line
            hits.push((R::new(track.x - 10.0 * s, rr.y + 8.0 * s, track.w + 20.0 * s, rr.h - 16.0 * s), Hit::QSlider(*i)));
            sliders[*i] = track;
        }
        Row::Accent | Row::StartAccent => {
            // Start's own: the first one is the bar's accent
            let own = matches!(row, Row::StartAccent);
            let d = 22.0 * s;
            let step = d + 10.0 * s;
            let n = ACCENTS.len() + 1;
            let x0 = rr.r() - n as f32 * step + 10.0 * s;
            label(cv, t, rr, 0xE790, "Accent colour", "", x0 - 10.0 * s, s);
            let win = if own { m.accent() } else { m.status.accent.unwrap_or(0x4CC2FF) };
            let chosen = if own { m.cfg.st.accent } else { m.cfg.accent };
            let (opt, ks) = if own { (58, "sta") } else { (1, "seta") };
            for (k, col) in std::iter::once(win).chain(ACCENTS.iter().copied()).enumerate() {
                let r = R::new(x0 + k as f32 * step, (rr.cy() - d / 2.0).round(), d, d);
                let cur = if k == 0 { chosen.is_none() } else { chosen == Some(col) };
                let hh = Hit::SetOpt(opt, k as u8);
                cv.circle(r.cx(), r.cy(), d / 2.0, C::hex(col), true, 0.0);
                if k == 0 {
                    // Windows' own accent: a small Windows mark on it
                    cv.glyph(if own { 0xE90F } else { 0xE770 }, r, 10.0 * s, C::hex(0xFFFFFF).a(0.9));
                }
                let ck = m.fx.get(&format!("{ks}:{k}"), if cur { 1.0 } else { 0.0 }, GLIDE_S);
                let hk = m.fx.get(&format!("{ks}h:{k}"), if hov(hh) && !cur { 1.0 } else { 0.0 }, 0.1);
                if ck > 0.001 {
                    cv.circle(r.cx(), r.cy(), d / 2.0 + (1.5 + 2.0 * ck) * s, t.text.a(ck), false, 2.0 * s);
                }
                if hk > 0.001 {
                    cv.circle(r.cx(), r.cy(), d / 2.0 + 3.5 * s, t.text3.a(hk), false, 1.0 * s);
                }
                hits.push((r.inset(-4.0 * s, -4.0 * s), hh));
            }
        }
        Row::Field(k, glyph, text, placeholder) => {
            let fw = 240.0 * s;
            let r = R::new(rr.r() - fw, (rr.y + 8.0 * s).round(), fw, (rr.h - 16.0 * s).round());
            label(cv, t, rr, *glyph, text, "", r.x - 10.0 * s, s);
            let which = EditField::Key;
            let editing = matches!(&m.edit, Some((f, _)) if *f == which);
            let fk = m.fx.get(&format!("sf:{k}"), if editing { 1.0 } else { 0.0 }, 0.15);
            cv.fill_round(r, 10.0 * s, t.field);
            cv.stroke_round(r, 10.0 * s, t.field_border.mix(t.accent.a(0.7), fk), 1.0);
            let shown = if m.ai_key { "Saved \u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}".to_string() } else { String::new() };
            let clear = m.ai_key;
            let tr = R::new(r.x + 10.0 * s, r.y, r.w - if clear { 40.0 * s } else { 20.0 * s }, r.h);
            crate::ui::edit_text(cv, t, m, which, tr, 12.5 * s, &shown, placeholder, s);
            hits.push((r, Hit::SetField(*k)));
            if clear {
                let c = R::new(r.r() - 28.0 * s, r.cy() - 11.0 * s, 22.0 * s, 22.0 * s);
                if hov(Hit::SetClear(*k)) {
                    cv.fill_round(c, 11.0 * s, t.hover);
                }
                cv.glyph(g::CLOSE, c, 9.0 * s, t.text2);
                hits.insert(0, (c, Hit::SetClear(*k)));
            }
        }
        Row::Buttons(glyph, text, detail, btns) => {
            let mut right = rr.r();
            for (bt, hh, acc) in btns.iter().rev() {
                let b = button(cv, t, m, right, rr.cy(), bt, *hh, *acc, s, hover, hits);
                right = b.x - 8.0 * s;
            }
            label(cv, t, rr, *glyph, text, detail, right - 2.0 * s, s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_has_a_page() {
        let mut m = Model::new(Config::default());
        for sec in 0..SECTIONS.len() as u8 {
            let p = page(&m, sec);
            assert!(!p.is_empty() && p.iter().all(|gr| !gr.rows.is_empty()), "section {sec}");
            // a page with more than one card names each one
            if p.len() > 1 {
                assert!(p.iter().all(|gr| gr.name.is_some()), "section {sec}");
            }
        }
        // Layout: the bar's rows, then one choice for maximized apps (no auto-hide rows anywhere)
        let p = page(&m, 1);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].rows.len(), 5);
        assert!(matches!(&p[1].rows[0], Row::Seg(_, l, items, 0, _) if l == "Maximized apps" && items.len() == 2 && items[1].2 == Hit::SetOpt(39, 1)));
        m.cfg.max_mode = MAX_RESERVE;
        assert!(matches!(&page(&m, 1)[1].rows[0], Row::Seg(_, _, _, 1, _)));
        // Island places shows only once an island was dragged; "Apps: Centre / Left" goes with the apps island
        m.cfg.isl_pos[APPS] = Some((crate::model::Edge::Top, 0.5));
        let rows: Vec<String> = page(&m, 1)[0].rows.iter().filter_map(|r| if let Row::Seg(_, l, ..) = r { Some(l.clone()) } else { None }).collect();
        assert!(rows.contains(&"Island places".to_string()) && !rows.contains(&"Apps".to_string()));
        // the full-width bar: Apps comes back, Island places does not (the islands are one bar)
        m.cfg.full = true;
        let rows: Vec<String> = page(&m, 1)[0].rows.iter().filter_map(|r| if let Row::Seg(_, l, ..) = r { Some(l.clone()) } else { None }).collect();
        assert!(!rows.contains(&"Island places".to_string()) && rows.contains(&"Apps".to_string()));
        m.cfg.full = false;
        m.cfg.isl_pos = [None; 3];
        // no page says Auto-hide any more
        for sec in 0..SECTIONS.len() as u8 {
            for gr in page(&m, sec) {
                for r in &gr.rows {
                    if let Row::Seg(_, _, items, ..) = r {
                        assert!(!items.iter().any(|it| it.1 == "Auto-hide"), "section {sec}");
                    }
                }
            }
        }
        // no VPN rows: the Status page is the live meter only
        assert_eq!(page(&m, 3).len(), 1);
        // signed out: one Account row with both sign-in buttons
        let rows = &page(&m, SEC_AI)[0].rows;
        assert!(rows.len() == 1 && matches!(&rows[0], Row::Buttons(_, l, _, b) if b.len() == 2 && l == "Account" && b[0].1 == Hit::SetBtn(1) && b[1].1 == Hit::SetBtn(2)));
        // Mistral signed in: its row with its own Sign out, DeepSeek's sign-in still offered
        m.ai_accounts = vec![("mistral".into(), "x".into())];
        let rows = &page(&m, SEC_AI)[0].rows;
        assert!(matches!(&rows[0], Row::Buttons(_, l, d, b) if l == "Mistral" && d == "x" && b.len() == 1 && b[0].1 == Hit::SetBtn(4)));
        assert!(matches!(&rows[1], Row::Buttons(_, _, _, b) if b.len() == 1 && b[0].1 == Hit::SetBtn(1)));
        // both signed in: two rows, each with its own Sign out, no sign-in buttons
        m.ai_accounts.insert(0, ("deepseek".into(), "y".into()));
        let rows = &page(&m, SEC_AI)[0].rows;
        assert_eq!(rows.len(), 2);
        assert!(matches!(&rows[0], Row::Buttons(_, l, _, b) if l == "DeepSeek" && b[0].1 == Hit::SetBtn(3)));
        assert!(matches!(&rows[1], Row::Buttons(_, l, _, b) if l == "Mistral" && b[0].1 == Hit::SetBtn(4)));
        // one Gemini key only (wallpapers and the search fallback share it)
        let keys = page(&m, SEC_AI).iter().flat_map(|gr| gr.rows.iter()).filter(|r| matches!(r, Row::Field(0, ..))).count();
        assert_eq!(keys, 1);
    }
}
