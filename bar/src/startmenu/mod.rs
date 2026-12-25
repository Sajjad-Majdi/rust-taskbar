//! The Start menu (0.6.0): its window, drawn and moved by Windows' compositor. The data comes from
//! `rtbcore::startmenu`. Everything here runs on the UI thread; the bar only opens and closes it.
//!
//! `scene` are the moving pieces, `parts` and `pages` what they are put together to, `menu` what the menu knows and
//! does, `input` and `drag` the keyboard and the mouse, `win` the windows.
mod drag;
mod edit;
mod effect;
mod icons;
mod input;
mod look;
mod menu;
mod pages;
mod parts;
mod popup;
mod scene;
mod setview;
mod signs;
mod text;
mod when;
mod win;

use crate::gfx::*;
use rtbcore::startmenu::{Act, News};
use std::rc::Rc;
use windows::Win32::Foundation::RECT;

/// Where the menu grows out of the bar (screen pixels).
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub mon: RECT,
    /// the monitor's part that is free of the bar
    pub work: RECT,
    /// 1.0 = 96 dpi
    pub scale: f32,
    /// the Start button
    pub start: RECT,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub dark: bool,
    /// his accent colour, 0xRRGGBB
    pub accent: u32,
    /// Windows' transparency is on
    pub blur: bool,
    /// Windows' animation switch is on
    pub motion: bool,
}

/// What the menu tells the bar.
#[derive(Clone, Debug, PartialEq)]
pub enum Tell {
    Opened,
    Closed,
    /// the taskbar's own settings are asked for
    Settings,
    /// an app was opened: its picture flies to its place in the bar; the bar answers with `fly_to`
    Launched(String),
}

/// An app's icon through Windows' shell. The id may be a file.
fn shell(id: &str, px: u32) -> Option<rtbcore::icons::Image> {
    let of = |s: &str| rtbcore::icons::shell_icon(s, px);
    if let Some(file) = id.strip_prefix(rtbcore::apps::PATH) {
        return of(file);
    }
    of(&format!("shell:AppsFolder\\{id}")).or_else(|| of(id))
}

/// Made once, hidden, right after the bar is up; `act` does what the user asked for, `files` starts a file search.
pub fn create(dev: &'static Dev, look: Look, act: impl Fn(Act) + 'static, files: impl Fn(u64, &str) + 'static, tell: impl Fn(Tell) + 'static) -> windows::core::Result<()> {
    // tests: RTB_GLASS_TEST=RRGGBB stands for the screen behind (a hidden desktop has none)
    let glass = std::env::var("RTB_GLASS_TEST").ok().and_then(|s| u32::from_str_radix(&s, 16).ok()).map(C::hex);
    win::create(dev, look, win::Setup { load: std::sync::Arc::new(shell), glass }, None, Rc::new(act), Rc::new(files), Rc::new(tell))
}
pub fn destroy() {
    win::destroy()
}
/// `key`: by the Windows key (the keyboard leads until the mouse moves).
pub fn open(at: Place, key: bool) {
    win::with(|m| m.open(at, key))
}
pub fn close() {
    win::with(|m| m.close())
}
/// Closes it to open it again at another bar.
pub fn close_to_move() {
    win::moving();
    close()
}
pub fn is_open() -> bool {
    win::read(|m| m.open).unwrap_or(false)
}
pub fn set_look(look: Look) {
    win::with(|m| m.set_look(look))
}
pub fn news(n: News) {
    win::with(|m| m.news(n))
}
/// Where the app just opened stands in the bar (screen pixels); None: it has no place, the picture fades.
pub fn fly_to(at: Option<RECT>) {
    win::with(|m| m.fly_to(at))
}
