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
mod respage;
mod scene;
mod setview;
pub mod shots;
mod signs;
mod text;
mod when;
mod win;

use crate::gfx::*;
use rtbcore::startmenu::files::Ask;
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
    /// the island with the Start button: the menu stands over its middle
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
    /// the Liquid Glass look of the bar's settings (clearer glass, a light-catching rim)
    pub liquid: bool,
}

/// What the menu tells the bar.
#[derive(Clone, Debug, PartialEq)]
pub enum Tell {
    Opened,
    Closed,
    /// an app was opened: its picture flies to its place in the bar; the bar answers with `fly_to`
    Launched(String),
    /// an open window was chosen: it comes in front
    Window(isize),
    /// the calendar was asked for
    Calendar,
    /// pin or unpin an app on the taskbar dock
    PinBar(String, bool),
    /// a click on the settings page: the bar's option and its value
    BarOpt(u8, u8),
    /// a slider of the settings page: 0 transparency, 1 colour strength; 0.0..=1.0
    BarSlide(u8, f32),
}

/// The taskbar's own settings, as the menu's settings page shows them (the bar tells them with `set_bar_conf`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarConf {
    /// what each option of the bar is set to, at its own number (a switch: 0 or 1). The left island stands at 12 (2:
    /// off), at 37 whether an island was moved (2: the apps' own), at 90 whether there is a key for pictures
    pub v: [u8; 96],
    pub transp: f32,
    pub strength: f32,
    /// Windows' own accent colour
    pub win_accent: u32,
}

impl Default for BarConf {
    fn default() -> BarConf {
        BarConf { v: [0; 96], transp: 0.0, strength: 0.0, win_accent: 0x4CC2FF }
    }
}

/// The bar's settings changed (or the bar started): the settings page shows them.
pub fn set_bar_conf(c: BarConf) {
    win::with(|m| m.set_bar_conf(c))
}

/// An app's icon through Windows' shell. The id may be a file.
fn shell(id: &str, px: u32) -> Option<rtbcore::icons::Image> {
    let of = |s: &str| rtbcore::icons::shell_icon(s, px);
    if let Some(file) = id.strip_prefix("file:") {
        // (nothing on another computer is read for a small picture)
        let ext = file.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
        return if file.starts_with(r"\\") { None } else { rtbcore::icons::shell_thumb(file, px) }.or_else(|| ending_icon(&ext));
    }
    if let Some(ext) = id.strip_prefix("ext:") {
        return ending_icon(ext);
    }
    if let Some(file) = id.strip_prefix(rtbcore::apps::PATH) {
        return of(file);
    }
    of(&format!("shell:AppsFolder\\{id}")).or_else(|| of(id))
}

/// The icon Windows gives to files with this ending ("" none, "/" a folder); no file is touched.
fn ending_icon(ext: &str) -> Option<rtbcore::icons::Image> {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
    use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
    let (name, attr) = match ext {
        "/" => ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY),
        "" => ("file".to_string(), FILE_ATTRIBUTE_NORMAL),
        e => (format!("file.{e}"), FILE_ATTRIBUTE_NORMAL),
    };
    let w = rtbcore::util::wide(&name);
    let mut i = SHFILEINFOW::default();
    unsafe {
        if SHGetFileInfoW(windows::core::PCWSTR(w.as_ptr()), attr, Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES) == 0 {
            return None;
        }
        // 48 pixels: every icon has a real picture of that size
        let l: IImageList = SHGetImageList(SHIL_EXTRALARGE as i32).ok()?;
        let icon = l.GetIcon(i.iIcon, ILD_TRANSPARENT.0).ok()?;
        let img = rtbcore::icons::hicon_to_image(icon, 48).map(rtbcore::icons::Image::trim_excess_padding);
        let _ = DestroyIcon(icon);
        img
    }
}

/// Made once, hidden, right after the bar is up; `act` does what the user asked for, `files` starts a file search.
pub fn create(dev: &'static Dev, look: Look, act: impl Fn(Act) + 'static, files: impl Fn(Ask) + 'static, tell: impl Fn(Tell) + 'static) -> windows::core::Result<()> {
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
/// Open for a search of everything: the filters and the last used files are there before a letter is typed.
pub fn open_search(at: Place, key: bool) {
    win::with(|m| m.open_search(at, key))
}
/// Words at a line of the settings page (what was asked for cannot be done now).
pub fn say_at_setting(id: &'static str, words: &str) {
    win::with(|m| m.say_at(id, words))
}
/// Open with the settings page (`tab`: a part of it).
pub fn open_settings(at: Place, tab: Option<usize>) {
    win::with(|m| m.open_settings(at, tab))
}
/// The part of the settings page with the AI wallpapers.
pub const AI_PART: usize = setview::TOOLS;
/// It is open and shows the settings page.
pub fn is_settings() -> bool {
    win::read(|m| m.open && m.view == menu::View::Set).unwrap_or(false)
}
/// It is open and shows the search page of the magnifier.
pub fn is_seeking() -> bool {
    win::read(|m| m.open && m.seek).unwrap_or(false)
}
/// It is open: the first page becomes the search of everything.
pub fn seek() {
    win::with(|m| m.go_seek())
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
/// Sync the list of app IDs currently pinned on the taskbar dock so context menus know pin state.
pub fn set_bar_pins(pins: Vec<String>) {
    win::with(|m| m.set_bar_pins(pins))
}
