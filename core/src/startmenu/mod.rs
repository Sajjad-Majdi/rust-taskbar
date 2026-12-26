//! The Start menu's data (0.6.0): favourites and groups, categories, recent items, settings, search. No drawing here.
//!
//! One worker (`Service`) prepares everything in the background and keeps it: the menu gets a finished `Snapshot`
//! and never waits for a disk, a registry or a shell call while it opens. What the user does goes back as an `Act`.
use crate::apps::App;
use std::sync::Arc;

pub mod cats;
pub mod facts;
pub mod favs;
pub mod files;
pub mod find;
pub mod installs;
pub mod known;
pub mod migrate;
pub mod pc;
pub mod recent;
pub mod reg;
pub mod sets;
pub mod store;
pub mod usage;
pub mod service;

/// The eight categories, in the order the page shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cat {
    Dev,
    Work,
    Net,
    Media,
    Sound,
    Game,
    Tool,
    System,
}

pub const CATS: [(Cat, &str, &str); 8] = [
    (Cat::Dev, "dev", "Development"),
    (Cat::Work, "work", "Office and study"),
    (Cat::Net, "net", "Internet and chat"),
    (Cat::Media, "media", "Video and photo"),
    (Cat::Sound, "sound", "Sound"),
    (Cat::Game, "game", "Games"),
    (Cat::Tool, "tool", "Everyday tools"),
    (Cat::System, "system", "System"),
];

/// One app as the menu shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub app: App,
    pub cat: Cat,
    /// put into this category by hand: stands first there
    pub hand: bool,
    /// a help file, web link or uninstaller: stands last in the category of its app
    pub extra: bool,
    /// how much it is used (`score`: a start's weight halves every 30 days)
    pub used: f32,
}

/// What stands on the favourites' grid, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Fav {
    App(String),
    Group(Group),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// stays the same while the group lives (motion and the open group go by it)
    pub key: u32,
    pub name: String,
    /// 1 (small), or the cells of its block (`favs::size_of`)
    pub size: u8,
    /// the places it shows: 10 x columns + rows, chosen for it (0: small, or not yet chosen)
    pub grid: u8,
    /// app ids
    pub ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecentKind {
    App(String),
    File { path: String, folder: bool },
}

/// One line of Recent.
#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub kind: RecentKind,
    pub name: String,
    /// the folder's name for a file ("Documents"); empty for an app
    pub place: String,
    /// Unix seconds
    pub when: u64,
    /// a newly installed app that was not opened yet: "Recently added"
    pub fresh: bool,
}

/// How a setting is changed in the menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ctl {
    Switch(bool),
    /// 0.0..=1.0
    Slider(f32),
    /// opens its page of Windows Settings
    Page,
    /// lock, sleep, restart, shut down, sign out
    Power,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Set {
    /// the design page's id: "dark", "night", "bright", ... "p-off"
    pub id: &'static str,
    pub name: &'static str,
    /// words it is also found by
    pub words: &'static str,
    pub ctl: Ctl,
}

/// The icon sizes of the menu (at 100 % scale); everything inside it follows.
pub const ICONS: [u32; 8] = [24, 28, 32, 36, 40, 48, 56, 64];
pub const ICON: u32 = 32;

/// The step nearest to `v`; 0 is the default.
pub fn icon_step(v: u64) -> u32 {
    if v == 0 {
        return ICON;
    }
    ICONS.into_iter().min_by_key(|s| (*s as u64).abs_diff(v)).unwrap_or(ICON)
}

/// What the settings page says under a name ("122 GB free of 451 GB").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fact {
    pub line: String,
    /// how much is full, 0.0..=1.0 (the disk)
    pub part: Option<f32>,
    /// a tiny picture (the wallpaper): width, height, BGRA
    pub pic: Option<Arc<(u32, u32, Vec<u8>)>>,
}

/// Everything the menu shows, finished. Cheap to clone (`Arc` it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// the icons' size inside the menu: one of `ICONS` (0: not chosen, `ICON`)
    pub icon: u32,
    /// by name, as in All apps
    pub apps: Vec<Item>,
    pub favs: Vec<Fav>,
    /// newest first, favourite apps left out unless they are new
    pub recent: Vec<Recent>,
    /// every setting search finds; which of them stand on the settings page says `sets`
    pub sets: Vec<Set>,
    /// what the PC says about some of them now (not in it: not known yet, or nothing true to say)
    pub facts: std::collections::HashMap<&'static str, Fact>,
    /// All apps opens with the categories (the last choice)
    pub all_cats: bool,
    /// how wide Recent stands beside the favourites, in units of the page (0: as it is made)
    pub split: f32,
}

/// What the user did. The service carries it out (or only notes it, `dry`), saves, and sends a new `Snapshot` when
/// something shown changes.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// the whole new order (drag, group, resize, rename, remove, undo): the menu holds the list while it is open
    Favs(Vec<Fav>),
    AllCats(bool),
    /// the line between Recent and the favourites was moved
    Split(f32),
    /// the size of the icons inside the menu (one of `ICONS`)
    IconSize(u32),
    MoveCat { id: String, cat: Cat },
    /// undo of a move: the hand's choice as it was before
    UnmoveCat { id: String, before: Option<Cat> },
    Launch(String),
    LaunchAdmin(String),
    AppFolder(String),
    Uninstall(String),
    OpenFile(String),
    ShowFile(String),
    /// a program or script among the files, as administrator
    OpenFileAdmin(String),
    /// Windows asks which program shall open it
    OpenWith(String),
    DropRecent(Recent),
    /// undo of `DropRecent`
    KeepRecent(Recent),
    Switch { id: &'static str, on: bool },
    Slider { id: &'static str, v: f32 },
    /// the settings page opens: what it says is read again
    Facts,
    /// open its page of Windows Settings
    Page(&'static str),
    /// a page, dialog or switch of `setcat`; `page`: a switch's page instead of the switch
    Tool { id: &'static str, page: bool },
    CloseWindow(isize),
    Power(&'static str),
    Web(String),
}

/// What the service tells the menu. It comes on a worker's thread: post it to the menu's own.
#[derive(Clone, Debug)]
pub enum News {
    Data(Arc<Snapshot>),
    /// a part of the files for a search (Everything, else Windows' index); an answer for older text is dropped by its number
    Files(files::Part),
    /// an act failed: a short sentence for the user
    Failed { act: Act, why: String },
}
