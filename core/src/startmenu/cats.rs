//! The category of an app: the nine steps of the approved design, the first that answers wins. An answer is worked
//! out once and kept, so an app does not wander when it is updated. No internet.
use super::facts::{self, Facts};
use super::installs::{self, Shortcut};
use super::{CATS, Cat, known};
use crate::apps::App;
use crate::catalog;
use std::collections::HashMap;

/// Raised when the table of known names grows: apps that no step knew are looked at again.
pub const TABLE: u32 = 1;

/// A kept answer: the category and the step (2..=9) that gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub cat: Cat,
    pub step: u8,
}

pub fn key(c: Cat) -> &'static str {
    CATS.iter().find(|x| x.0 == c).map(|x| x.1).unwrap_or("tool")
}
pub fn from_key(k: &str) -> Option<Cat> {
    CATS.iter().find(|x| x.1 == k).map(|x| x.0)
}

/// What the steps after the table know about the other apps.
#[derive(Default)]
pub struct Others<'a> {
    pub shortcuts: &'a [Shortcut],
    /// apps already sorted: (name in lower case, category)
    pub sorted: HashMap<String, Cat>,
    /// makers of the apps the person moved: (publisher in lower case, category), the last move first
    pub moved: Vec<(String, Cat)>,
}

/// Step 2 alone: at once, for the first look at a new app.
pub fn quick(app: &App) -> Option<Answer> {
    known::cat(app).map(|cat| Answer { cat, step: 2 })
}

/// Steps 2 to 9.
pub fn decide(app: &App, f: &Facts, o: &Others) -> Answer {
    let step = |step: u8, c: Option<Cat>| c.map(|cat| Answer { cat, step });
    quick(app)
        .or_else(|| step(3, declared(f)))
        .or_else(|| step(4, by_folder(app, o)))
        .or_else(|| step(5, by_types(&f.types, &f.links).filter(|_| !app.packaged)))
        .or_else(|| step(6, by_words(&app.name, &f.text)))
        .or_else(|| step(7, if f.windows { Some(Cat::System) } else if f.console { Some(Cat::Dev) } else { None }))
        .or_else(|| step(8, o.moved.iter().find(|(p, _)| !p.is_empty() && *p == f.publisher).map(|x| x.1)))
        .unwrap_or(Answer { cat: Cat::Tool, step: 9 })
}

/// 3: a game by its store, maker or folder; a Store app by its manifest.
fn declared(f: &Facts) -> Option<Cat> {
    if f.game {
        return Some(Cat::Game);
    }
    if let Some(c) = by_types(&f.types, &f.links).filter(|_| !f.caps.is_empty()) {
        return Some(c);
    }
    let has = |c: &str| f.caps.iter().any(|x| x == c);
    if has("videoslibrary") || (has("pictureslibrary") && has("webcam")) {
        return Some(Cat::Media);
    }
    if has("musiclibrary") && !has("pictureslibrary") {
        return Some(Cat::Sound);
    }
    (has("phonecall") || has("chat") || has("email") || has("phonecallhistory")).then_some(Cat::Net)
}

/// 4: Windows' own folders, and a folder named like an app that is sorted already.
fn by_folder(app: &App, o: &Others) -> Option<Cat> {
    let name = app.name.to_lowercase();
    let folder = o.shortcuts.iter().find(|s| s.name == name).and_then(|s| s.folders.last())?;
    match folder.as_str() {
        "windows tools" | "administrative tools" | "system tools" | "system" | "accessibility" | "windows system" | "maintenance" => return Some(Cat::System),
        "accessories" | "windows accessories" => return Some(Cat::Tool),
        "startup" | "programs" => return None,
        "games" | "بازی" => return Some(Cat::Game),
        _ => {}
    }
    o.sorted.get(folder).copied().or_else(|| {
        // "Example Suite" and "Example Player": the apps of the folder that are sorted already, when they agree
        let mut cats = o.shortcuts.iter().filter(|s| s.folders.last() == Some(folder) && s.name != name).filter_map(|s| o.sorted.get(&s.name).filter(|_| like(&s.name, folder)));
        let c = cats.next()?;
        cats.all(|x| x == c).then_some(*c)
    })
}

/// Do an app and a folder share their name's first word?
fn like(a: &str, folder: &str) -> bool {
    let w = |s: &str| s.split(|c: char| !c.is_alphanumeric()).find(|w| w.chars().count() > 2).map(str::to_string);
    w(a).is_some_and(|x| Some(x) == w(folder))
}

/// 5: what it opens. A browser opens pictures and documents too, an archiver many types: links and archives first.
pub fn by_types(types: &[String], links: &[String]) -> Option<Cat> {
    let link = |l: &str| links.iter().any(|x| x == l);
    if link("http") || link("https") || link("mailto") || link("tel") {
        return Some(Cat::Net);
    }
    let count = |k: &str| types.iter().filter(|t| facts::kind_of(t) == Some(k)).count();
    let (media, sound, work, dev, tool) = (count("media"), count("sound"), count("work"), count("dev"), count("tool"));
    let most = media.max(work).max(dev).max(tool).max(sound);
    if most == 0 {
        return None;
    }
    Some(if tool == most {
        Cat::Tool
    } else if dev == most {
        Cat::Dev
    } else if media > 0 && media + sound >= work.max(dev) {
        Cat::Media
    } else if sound == most {
        Cat::Sound
    } else {
        Cat::Work
    })
}

/// The words of step 6, the telling ones first. A word of the name weighs three times one of the description.
const WORDS: &[(Cat, &str)] = &[
    (Cat::Game, "game|games|gaming|gamepad|puzzle|solitaire|chess|بازی|شطرنج"),
    (Cat::Sound, "audio|mixer|equalizer|synth|synthesizer|midi|sound|music|podcast|radio|tuner|karaoke|microphone|voice changer|speaker|soundboard|صدا|موسیقی|آهنگ"),
    (Cat::Media, "video|photo|photos|image|images|camera|movie|movies|player|screenshot|screen recorder|picture|pictures|paint|drawing|animation|subtitle|subtitles|webcam|streaming|3d|graphics editor|ویدیو|فیلم|عکس|تصویر|پخش"),
    (Cat::Net, "browser|chat|messenger|vpn|download|downloader|downloads|proxy|mail|email|remote|ftp|torrent|meeting|meetings|wifi|hotspot|تلگرام|مرورگر|پیام|پیام رسان|دانلود|فیلترشکن"),
    (Cat::Dev, "sdk|compiler|debugger|ide|console|developer|developers|development|code|code editor|git|database|sql|programming|terminal|shell|api|emulator|simulator|firmware|برنامه نویسی|کدنویسی"),
    (Cat::Work, "document|documents|pdf|office|spreadsheet|note|notes|editor|calendar|word processor|dictionary|study|exam|reader|latex|presentation|invoice|accounting|planner|school|learn|learning|دفترچه|یادداشت|تقویم|آزمون|کنکور|درس|سند|حسابداری|واژه نامه"),
    (Cat::System, "driver|drivers|monitor|control panel|backup|antivirus|security|cleaner|uninstaller|optimizer|overclock|gpu|cpu|fan|disk|partition|registry|system|diagnostics|diagnostic|recovery|taskbar|desktop|سیستم|پشتیبان"),
    (Cat::Tool, "archive|archiver|zip|file manager|files|clock|weather|converter|launcher|clipboard|search|calculator|timer|alarm|ساعت|فایل|جستجو|مبدل"),
];

fn by_words(name: &str, text: &str) -> Option<Cat> {
    let clean = |s: &str| format!(" {} ", s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    let (n, t) = (clean(name), clean(text));
    let mut best: Option<(usize, Cat)> = None;
    for (cat, words) in WORDS {
        let hit = |s: &str| words.split('|').filter(|w| s.contains(&format!(" {w} "))).count();
        let score = hit(&n) * 3 + hit(&t);
        if score > 0 && best.is_none_or(|b| score > b.0) {
            best = Some((score, *cat));
        }
    }
    best.map(|b| b.1)
}

/// Is it a help file, a web link or an uninstaller? They stand last, in the category of their app.
pub fn extra(app: &App) -> bool {
    !facts::game_link(&app.id) && (catalog::is_doc(app) || app.id.to_lowercase().starts_with("http"))
}

/// The category of a help file, link or uninstaller: that of its app. `answers`: what is known by id.
pub fn of_app(app: &App, apps: &[App], answers: &HashMap<String, Answer>, shortcuts: &[Shortcut]) -> Option<Cat> {
    let cat_of = |a: &App| answers.get(&a.id).map(|x| x.cat);
    let real = |a: &&App| a.id != app.id && !extra(a);
    let name = app.name.to_lowercase();
    // 1. the same folder on the disk, or one above it
    let dir = |p: &str| p.to_lowercase().rsplit_once('\\').map(|x| x.0.to_string()).filter(|d| d.split('\\').count() >= 3).unwrap_or_default();
    let mine = dir(if app.path.is_empty() { &app.id } else { &app.path });
    if !mine.is_empty() && !installs::is_host(&app.path) && !installs::in_windows(&app.path) {
        let near = apps.iter().filter(real).filter(|a| !installs::is_host(&a.path)).filter(|a| {
            let d = dir(&a.path);
            !d.is_empty() && (d == mine || mine.starts_with(&format!("{d}\\")) || d.starts_with(&format!("{mine}\\")))
        });
        if let Some(c) = near.filter_map(cat_of).next() {
            return Some(c);
        }
    }
    // 2. the same folder of the Start menu
    if let Some(f) = shortcuts.iter().find(|s| s.name == name).map(|s| &s.folders).filter(|f| !f.is_empty()) {
        let there = apps.iter().filter(real).find(|a| shortcuts.iter().any(|s| s.folders == *f && s.name == a.name.to_lowercase()) && answers.contains_key(&a.id));
        if let Some(c) = there.and_then(cat_of) {
            return Some(c);
        }
    }
    // 3. its name without the words of a help file: "Node.js documentation", "Uninstall Example"
    let words: Vec<&str> = name.split(' ').filter(|w| !["uninstall", "help", "manual", "manuals", "documentation", "docs", "module", "website", "readme", "faqs", "faq", "release", "notes", "license"].contains(w)).collect();
    let rest = words.join(" ");
    if rest.trim().is_empty() || (rest == name && !app.id.starts_with("http")) {
        return None;
    }
    known::cat(&App { name: rest.clone(), ..Default::default() }).or_else(|| {
        let first = words[0];
        apps.iter().filter(real).find(|a| a.name.to_lowercase().split(' ').next() == Some(first)).and_then(cat_of)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> App {
        App { name: name.into(), id: name.into(), ..Default::default() }
    }
    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn the_first_step_that_answers_wins() {
        let lnk = |name: &str, folder: &str| Shortcut { name: name.into(), folders: vec![folder.into()], made: 0 };
        let shortcuts = [lnk("zorb", "windows tools"), lnk("quill", "zanzibar suite"), lnk("zanzibar", "zanzibar suite"), lnk("odd", "startup")];
        let o = Others { shortcuts: &shortcuts, sorted: [("zanzibar".to_string(), Cat::Sound)].into(), moved: vec![("acme".into(), Cat::Media)] };
        let d = |n: &str, f: Facts| {
            let a = decide(&app(n), &f, &o);
            (a.cat, a.step)
        };
        let f = Facts::default;
        // the table beats what the program says
        assert_eq!(d("Spotify", Facts { game: true, ..f() }), (Cat::Sound, 2));
        assert_eq!(d("Zorb", Facts { game: true, ..f() }), (Cat::Game, 3));
        assert_eq!(d("Zorb", Facts { caps: v("internetclient musiclibrary"), ..f() }), (Cat::Sound, 3));
        assert_eq!(d("Zorb", f()), (Cat::System, 4));
        assert_eq!(d("Quill", Facts { text: "game".into(), ..f() }), (Cat::Sound, 4));
        assert_eq!(d("Odd", Facts { types: v("docx xlsx"), text: "a game".into(), ..f() }), (Cat::Work, 5));
        assert_eq!(d("Odd", Facts { text: "vpn for everyone".into(), console: true, ..f() }), (Cat::Net, 6));
        assert_eq!(d("Odd", Facts { windows: true, console: true, ..f() }), (Cat::System, 7));
        assert_eq!(d("Odd", Facts { console: true, publisher: "acme".into(), ..f() }), (Cat::Dev, 7));
        assert_eq!(d("Odd", Facts { publisher: "acme".into(), ..f() }), (Cat::Media, 8));
        assert_eq!(d("Odd", f()), (Cat::Tool, 9));
    }

    #[test]
    fn types_and_links() {
        let t = |types: &str, links: &str| by_types(&v(types), &v(links));
        assert_eq!(t("html pdf webp svg", "http https"), Some(Cat::Net));
        assert_eq!(t("mp4 mkv mp3 flac wav ogg", ""), Some(Cat::Media));
        assert_eq!(t("mp3 flac", ""), Some(Cat::Sound));
        assert_eq!(t("docx pdf", ""), Some(Cat::Work));
        assert_eq!(t("rs py js md", ""), Some(Cat::Dev));
        assert_eq!(t("zip rar 7z", ""), Some(Cat::Tool));
        assert_eq!(t("png jpg", ""), Some(Cat::Media));
        assert_eq!(t("xyz", "exampleapp"), None);
    }

    #[test]
    fn words_of_the_name_weigh_more() {
        assert_eq!(by_words("Turbo VPN", "a monitor for the system"), Some(Cat::Net));
        assert_eq!(by_words("دفترچه کارها", ""), Some(Cat::Work));
        assert_eq!(by_words("Videoke", ""), None);
        assert_eq!(by_words("Sound Mixer", ""), Some(Cat::Sound));
    }

    #[test]
    fn help_and_uninstallers_go_with_their_app() {
        let mk = |name: &str, path: &str| App { name: name.into(), id: path.into(), path: path.into(), ..Default::default() };
        let apps = [mk("Quill", r"C:\Program Files\Quill\bin\quill.exe"), mk("Quill manual", r"C:\Program Files\Quill\doc.chm"), mk("Uninstall Orbit", r"C:\Windows\System32\msiexec.exe"), mk("Orbit", r"D:\Orbit\orbit.exe"), mk("Lost help", "")];
        let answers: HashMap<String, Answer> = [(apps[0].id.clone(), Answer { cat: Cat::Work, step: 9 }), (apps[3].id.clone(), Answer { cat: Cat::Net, step: 9 })].into();
        let of = |i: usize| of_app(&apps[i], &apps, &answers, &[]);
        assert!(extra(&apps[1]) && extra(&apps[2]) && !extra(&apps[0]));
        assert_eq!((of(1), of(2), of(4)), (Some(Cat::Work), Some(Cat::Net), None));
        let web = App { name: "Node.js website".into(), id: "https://nodejs.org/".into(), ..Default::default() };
        assert_eq!(of_app(&web, &apps, &answers, &[]), Some(Cat::Dev));
        assert!(!extra(&App { name: "Example".into(), id: "steam://rungameid/1".into(), ..Default::default() }));
    }
}
