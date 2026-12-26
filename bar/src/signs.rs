//! The small signs of the status island (G1, G15): a USB drive that can be taken out, a restart that finishes
//! updates, a printer that prints or is stuck, and the number of unread notifications by the clock. A sign is there
//! only while it means something.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use rtbcore::hwstatus::{PrintQueue, UsbDevice};
use std::sync::Mutex;

pub const USB: u8 = 0;
pub const RESTART: u8 = 1;
pub const PRINT: u8 = 2;
/// a program uses the microphone, or the camera (Smooth's indicator)
pub const MIC: u8 = 3;
pub const CAM: u8 = 4;
/// one sign's cell, like a tray icon's
pub const CELL: f32 = 26.0;
/// Segoe Fluent: ringer
pub const BELL: u32 = 0xEA8F;

/// What the workers found, for the UI thread to take.
#[derive(Default)]
pub struct News {
    pub usb: Option<Vec<UsbDevice>>,
    pub prints: Option<Vec<PrintQueue>>,
    pub unread: Option<Option<u32>>,
    /// something to say at the tray's place for a few seconds (a drive that is safe to remove, or in use)
    pub say: Option<String>,
    /// the programs that use the microphone, and the camera, now
    pub inuse: Option<(Vec<String>, Vec<String>)>,
}

pub static NEWS: Mutex<News> = Mutex::new(News { usb: None, prints: None, unread: None, say: None, inuse: None });

/// Is the microphone and camera sign wanted? Its worker reads the registry only then.
pub static MEDIA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Is the number of unread notifications wanted (its mark is on)? The status reader asks only then.
pub static COUNT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The signs shown now, in their order.
pub fn shown(m: &Model) -> Vec<u8> {
    let c = &m.cfg.more;
    let mut v = vec![];
    if c.sign_usb && !m.usb.is_empty() {
        v.push(USB);
    }
    if c.sign_print && !m.prints.is_empty() {
        v.push(PRINT);
    }
    if c.sign_restart && m.status.restart_due {
        v.push(RESTART);
    }
    // the camera and the microphone stand first: they say something about right now
    if c.sign_media && !m.cam.is_empty() {
        v.insert(0, CAM);
    }
    if c.sign_media && !m.mic.is_empty() {
        v.insert(0, MIC);
    }
    v
}

/// The number at the clock (0: no mark).
pub fn unread(m: &Model) -> u32 {
    if m.cfg.more.sign_notifs { m.status.unread.unwrap_or(0) } else { 0 }
}

pub fn dnd_shown(m: &Model) -> bool {
    m.cfg.more.sign_dnd && m.status.dnd == Some(true)
}

/// 0 to 1 since the thing was first drawn.
fn come(m: &mut Model, key: &str) -> f32 {
    if !m.fxb.has(key) {
        m.fxb.snap(key, 0.0);
    }
    m.fxb.get(key, 1.0, 0.2)
}

/// One sign in its cell; it fades in.
pub fn draw(cv: &Canvas, t: &Theme, m: &mut Model, k: u8, r: R, s: f32) {
    let a = come(m, &format!("sign:{}:{k}", m.bar_i));
    let (gl, c) = match k {
        USB => (0xE88E, t.text),
        PRINT if m.prints.iter().any(|p| p.stuck) => (0xE749, t.warn),
        PRINT => (0xE749, t.text),
        // orange for the microphone, green for the camera, as phones show them; a small dot says "live"
        MIC => (0xE720, t.warn),
        CAM => (0xE714, t.ok),
        _ => (0xE777, t.warn),
    };
    cv.glyph_px(gl, r, 16.0 * s, c.a(c.3 * a));
    if k == MIC || k == CAM {
        let d = (4.0 * s).round();
        cv.fill_round(R::new((r.r() - d - 2.0 * s).round(), (r.y + 3.0 * s).round(), d, d), d / 2.0, c.a(c.3 * a));
    }
}

/// The unread number: a round accent mark, as tall as the clock's first line.
pub fn draw_unread(cv: &Canvas, t: &Theme, m: &mut Model, r: R, s: f32) {
    let n = unread(m);
    let a = come(m, &format!("unread:{}", m.bar_i));
    count(cv, t, &m.cfg.more.num(n), r.cx(), r.cy(), a, s);
}

/// A number on a round accent plate with its middle at (x, y).
pub fn count(cv: &Canvas, t: &Theme, text: &str, x: f32, y: f32, a: f32, s: f32) {
    let h = (16.0 * s).round();
    let w = (cv.measure(text, 10.5 * s, 600) + 8.0 * s).max(h).round();
    let p = R::new((x - w / 2.0).round(), (y - h / 2.0).round(), w, h);
    cv.fill_round(p, h / 2.0, t.accent.a(a));
    cv.text_mixed(text, p, 10.5 * s, 600, Align::Center, t.on_accent.a(a));
}

/// A sign no longer shown forgets its motion, so the next time it fades in again.
pub fn forget_gone(m: &mut Model) {
    let on = shown(m);
    for k in [USB, RESTART, PRINT, MIC, CAM] {
        if !on.contains(&k) {
            m.fxb.forget(&format!("sign:{}:{k}", m.bar_i));
        }
    }
    if unread(m) == 0 {
        m.fxb.forget(&format!("unread:{}", m.bar_i));
    }
}

pub fn tip(m: &Model, k: u8) -> String {
    match k {
        USB => {
            let mut v = vec!["Safely remove a drive".to_string()];
            v.extend(m.usb.iter().map(|d| format!("{} ({})", d.name, d.drives)));
            v.join("\n")
        }
        PRINT => m
            .prints
            .iter()
            .map(|p| {
                let n = if p.jobs == 1 { "1 document".to_string() } else { format!("{} documents", p.jobs) };
                format!("{}\n{}", p.name, if p.stuck { format!("Needs attention, {n}") } else { n })
            })
            .collect::<Vec<_>>()
            .join("\n"),
        MIC => format!("Microphone in use\n{}", m.mic.join(", ")),
        CAM => format!("Camera in use\n{}", m.cam.join(", ")),
        _ => "Restart to finish updates".into(),
    }
}
