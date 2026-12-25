//! The Start menu (0.6.0): its window, drawn and moved by Windows' compositor. The data comes from
//! `rtbcore::startmenu`. Everything here runs on the UI thread; the bar only opens and closes it.
use crate::gfx::*;
use rtbcore::startmenu::{Act, News};
use windows::Win32::Foundation::{HWND, RECT};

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
    /// an app was opened: its picture flies to its place in the bar; the bar answers with `fly_to`
    Launched(String),
}

/// Made once, hidden, right after the bar is up; `act` does what the user asked for, `files` starts a file search.
pub fn create(_dev: &'static Dev, _look: Look, _act: impl Fn(Act) + 'static, _files: impl Fn(u64, &str) + 'static, _tell: impl Fn(Tell) + 'static) -> windows::core::Result<()> {
    Ok(())
}
pub fn destroy() {}
/// `key`: by the Windows key (the keyboard leads until the mouse moves).
pub fn open(_at: Place, _key: bool) {}
pub fn close() {}
pub fn is_open() -> bool {
    false
}
pub fn hwnd() -> Option<HWND> {
    None
}
pub fn set_look(_look: Look) {}
pub fn news(_n: News) {}
/// Where the app just opened stands in the bar (screen pixels); None: it has no place, the picture fades.
pub fn fly_to(_at: Option<RECT>) {}
