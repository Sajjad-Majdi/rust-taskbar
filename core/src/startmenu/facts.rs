//! What an app says about itself: the manifest of a Store app, the file types and links Windows opens with it, the
//! version data and the signature of its program. Read only; every call may be slow, so the callers set a time limit.
use super::installs::{self, Drive};
use super::reg::{HKCR, HKCU, HKLM, Key};
use crate::apps::App;
use crate::util::wide;
use std::collections::HashMap;
use windows::core::PCWSTR;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// lower case
    pub publisher: String,
    /// file name's description and product, lower case
    pub text: String,
    /// extensions without the dot, lower case
    pub types: Vec<String>,
    /// link schemes, lower case
    pub links: Vec<String>,
    pub caps: Vec<String>,
    /// a game by its maker, its store, its folder or its manifest
    pub game: bool,
    pub console: bool,
    /// signed by Microsoft and inside the Windows folder
    pub windows: bool,
    /// something did not answer in time: the result is not kept for good
    pub cut: bool,
}

/// What the registry says about file types: program file (lower case, whole path) -> (types, links).
pub type Opens = HashMap<String, (Vec<String>, Vec<String>)>;

/// The types and links that tell something about a program.
const TYPES: &[(&str, &str)] = &[
    ("media", "mp4 mkv avi mov wmv webm m4v flv mpg ts jpg jpeg png gif bmp tif tiff webp heic svg psd raw cr2 ico"),
    ("sound", "mp3 wav flac m4a aac ogg wma mid midi opus aiff"),
    ("work", "doc docx xls xlsx ppt pptx pdf odt ods odp rtf csv epub tex one"),
    ("dev", "c cpp h hpp cs rs py js ts jsx tsx java kt go php rb sln vcxproj ipynb sql ps1 sh lua swift dart json xml yml toml"),
    ("tool", "zip rar 7z tar gz iso cab xz bz2"),
];

/// The registry's OpenWithProgids and registered apps, turned around. Only the types of `TYPES` are looked at.
pub fn opens() -> Opens {
    let mut out: Opens = HashMap::new();
    let mut program: HashMap<String, String> = HashMap::new();
    let mut exe_of = |progid: &str| -> String {
        program.entry(progid.to_string()).or_insert_with(|| Key::open(HKCR, &format!(r"{progid}\shell\open\command")).map(|k| program_in(&k.text("", ""))).unwrap_or_default()).clone()
    };
    let mut add = |exe: String, what: &str, link: bool| {
        if !exe.is_empty() {
            let e = out.entry(exe).or_default();
            let l = if link { &mut e.1 } else { &mut e.0 };
            if !l.iter().any(|x| x == what) {
                l.push(what.to_string());
            }
        }
    };
    for t in TYPES.iter().flat_map(|(_, l)| l.split(' ')) {
        let Some(k) = Key::open(HKCR, &format!(".{t}")) else { continue };
        let own = k.text("", "");
        let more = k.sub("OpenWithProgids").map(|k| k.names()).unwrap_or_default();
        for p in more.into_iter().chain([own]).filter(|p| !p.is_empty()) {
            add(exe_of(&p), t, false);
        }
    }
    // apps that registered themselves (Default apps): their types and links
    for root in [HKCU, HKLM] {
        let Some(k) = Key::open(root, r"Software\RegisteredApplications") else { continue };
        for name in k.names() {
            let Some(caps) = Key::open(root, &k.text("", &name)) else { continue };
            for (part, link) in [("FileAssociations", false), ("URLAssociations", true)] {
                let Some(a) = caps.sub(part) else { continue };
                for what in a.names() {
                    let short = what.trim_start_matches('.').to_lowercase();
                    if link || kind_of(&short).is_some() {
                        let exe = exe_of(&a.text("", &what));
                        add(exe, &short, link);
                    }
                }
            }
        }
    }
    out
}

/// The kind of a file type: "media", "sound", "work", "dev" or "tool".
pub fn kind_of(ext: &str) -> Option<&'static str> {
    TYPES.iter().find(|(_, l)| l.split(' ').any(|x| x == ext)).map(|(k, _)| *k)
}

/// The program of a command line, lower case.
fn program_in(cmd: &str) -> String {
    let c = cmd.trim().to_lowercase();
    if let Some(r) = c.strip_prefix('"') {
        return r.split('"').next().unwrap_or("").to_string();
    }
    match c.find(".exe") {
        Some(i) => c[..i + 4].to_string(),
        None => String::new(),
    }
}

const GAME_MAKERS: &[&str] = &[
    "valve", "epic games", "electronic arts", "ubisoft", "rockstar games", "riot games", "blizzard", "activision", "gog.com", "bethesda", "mojang", "xbox game studios", "square enix", "capcom", "bandai namco", "sega", "konami", "wargaming", "mihoyo", "hoyoverse",
    "cognosphere", "garena", "supercell", "2k games", "cd projekt", "paradox interactive", "zynga", "gameloft", "king.com", "elamigos",
];

pub fn game_place(path: &str) -> bool {
    let p = path.to_lowercase().replace('/', "\\");
    [r"\steamapps\common\", r"\epic games\", r"\gog games\", r"\gog galaxy\games\", r"\ea games\", r"\origin games\", r"\ubisoft game launcher\games\", r"\riot games\", r"\xboxgames\", r"\rockstar games\", r"\battle.net\", r"\games\"].iter().any(|d| p.contains(d))
}

pub fn game_link(id: &str) -> bool {
    let i = id.to_lowercase();
    ["steam://", "com.epicgames.launcher://", "uplay://", "goggalaxy://", "origin2://"].iter().any(|s| i.starts_with(s))
}

/// Everything step 3 and 5 to 7 ask about one app. `packages`: family -> folder.
pub fn read(app: &App, programs: &[installs::Program], packages: &HashMap<String, String>, opens: &Opens) -> Facts {
    let mut f = Facts { game: game_link(&app.id) || game_place(&app.path) || game_place(&app.id), ..Default::default() };
    if app.packaged {
        if let Some(root) = packages.get(&installs::family(&app.id)) {
            let dir = std::path::PathBuf::from(root);
            f.game |= dir.join("MicrosoftGame.config").exists();
            if let Ok(xml) = std::fs::read_to_string(dir.join("AppxManifest.xml")) {
                manifest(&xml, app.id.split('!').nth(1).unwrap_or(""), &mut f);
            }
        }
        return f;
    }
    if let Some(p) = installs::program_of(app, programs) {
        f.publisher = p.publisher.clone();
        f.game |= game_place(&format!("{}\\", p.folder)) || GAME_MAKERS.iter().any(|m| p.publisher.contains(m));
    }
    let exe = app.path.to_lowercase();
    // a program many shortcuts start tells nothing about this one, unless the app is that program
    if !exe.ends_with(".exe") || installs::is_host(&exe) && !app.id.to_lowercase().ends_with(exe.rsplit('\\').next().unwrap_or("?")) {
        return f;
    }
    if let Some((t, l)) = opens.get(&exe) {
        f.types = t.clone();
        f.links = l.clone();
    }
    // nothing on another computer is opened for this
    if installs::drive_of(&app.path) != Drive::Here {
        return f;
    }
    let (company, text) = version(&app.path);
    if f.publisher.is_empty() {
        f.publisher = company.to_lowercase();
    }
    f.game |= GAME_MAKERS.iter().any(|m| f.publisher.contains(m));
    f.text = text.to_lowercase();
    f.console = console(&app.path);
    f.windows = installs::in_windows(&app.path) && company.to_lowercase().contains("microsoft") && signed(&app.path);
    f
}

/// The parts of a Store app's manifest: `app` is the id after the "!".
pub fn manifest(xml: &str, app: &str, f: &mut Facts) {
    // only this app's own part, when the package holds several
    let part = xml.split("<Application ").skip(1).find(|p| attr(p.split('>').next().unwrap_or(""), "Id").is_some_and(|i| i.eq_ignore_ascii_case(app))).map(|p| p.split("</Application>").next().unwrap_or(p));
    let part = part.unwrap_or(xml);
    for (name, tag, text) in tags(part) {
        match name {
            "FileType" => {
                let t = text.trim().trim_start_matches('.').to_lowercase();
                if !t.is_empty() && !f.types.contains(&t) {
                    f.types.push(t);
                }
            }
            "Protocol" => f.links.extend(attr(tag, "Name").map(str::to_lowercase)),
            _ => {}
        }
    }
    f.caps.extend(tags(xml).filter(|t| t.0 == "Capability").filter_map(|t| attr(t.1, "Name")).map(str::to_lowercase));
    let tag = |n: &str| xml.split(&format!("<{n}>")).nth(1).and_then(|x| x.split("</").next()).map(|x| x.trim().to_lowercase()).filter(|x| !x.starts_with("ms-resource:")).unwrap_or_default();
    f.publisher = tag("PublisherDisplayName");
    f.game |= GAME_MAKERS.iter().any(|m| f.publisher.contains(m));
    f.text = tag("Description");
    if let Some(d) = part.split("VisualElements ").nth(1).and_then(|v| attr(v.split('>').next().unwrap_or(""), "Description")).filter(|d| !d.starts_with("ms-resource:")) {
        f.text = format!("{} {}", f.text, d.to_lowercase());
    }
}

/// The opening tags: (name without its prefix, the whole tag, the text after it).
fn tags(xml: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    xml.split('<').filter(|t| !t.starts_with(['/', '!', '?'])).map(|t| {
        let (tag, text) = t.split_once('>').unwrap_or((t, ""));
        let name = tag.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        (name.rsplit(':').next().unwrap_or(name), tag, text)
    })
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = tag[from..].find(name) {
        let at = from + i;
        let rest = &tag[at + name.len()..];
        let whole = at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace();
        if let (true, Some(v)) = (whole, rest.trim_start().strip_prefix('=')) {
            let v = v.trim_start();
            let q = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
            return v[1..].split(q).next();
        }
        from = at + name.len();
    }
    None
}

/// (company, description and product) of a program file.
fn version(path: &str) -> (String, String) {
    use windows::Win32::Storage::FileSystem::*;
    let w = wide(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), None);
        if n == 0 {
            return Default::default();
        }
        let mut data = vec![0u8; n as usize];
        if GetFileVersionInfoW(PCWSTR(w.as_ptr()), None, n, data.as_mut_ptr() as *mut _).is_err() {
            return Default::default();
        }
        let ask = |what: &str| -> Option<&[u16]> {
            let q = wide(what);
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            let ok = VerQueryValueW(data.as_ptr() as *const _, PCWSTR(q.as_ptr()), &mut p, &mut len).as_bool();
            (ok && !p.is_null() && len > 0).then(|| std::slice::from_raw_parts(p as *const u16, len as usize))
        };
        // the first language the file has
        let lang = ask(r"\VarFileInfo\Translation").filter(|l| l.len() >= 2).map(|l| (l[0], l[1])).unwrap_or((0x409, 1200));
        let text = |name: &str| ask(&format!(r"\StringFileInfo\{:04x}{:04x}\{name}", lang.0, lang.1)).map(crate::util::from_wide).unwrap_or_default().trim().to_string();
        (text("CompanyName"), format!("{} {}", text("FileDescription"), text("ProductName")))
    }
}

/// Is the program a console one (it runs in a terminal)?
fn console(path: &str) -> bool {
    use std::io::Read;
    let mut b = vec![];
    if std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut b)).is_err() {
        return false;
    }
    subsystem(&b) == Some(3)
}

fn subsystem(b: &[u8]) -> Option<u16> {
    let pe = u32::from_le_bytes(b.get(0x3c..0x40)?.try_into().ok()?) as usize;
    if b.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    // signature 4, file header 20, then byte 68 of the optional header
    Some(u16::from_le_bytes(b.get(pe + 92..pe + 94)?.try_into().ok()?))
}

/// Is the file's signature good: its own, or one of Windows' catalogues? Never asks the internet.
fn signed(path: &str) -> bool {
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::Security::Cryptography::Catalog::*;
    use windows::Win32::Security::WinTrust::*;
    use std::os::windows::io::AsRawHandle;
    let w = wide(path);
    unsafe {
        let mut file = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(w.as_ptr()), ..Default::default() };
        let mut d = WINTRUST_DATA { cbStruct: size_of::<WINTRUST_DATA>() as u32, dwUIChoice: WTD_UI_NONE, fdwRevocationChecks: WTD_REVOKE_NONE, dwUnionChoice: WTD_CHOICE_FILE, dwStateAction: WTD_STATEACTION_IGNORE, dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL, ..Default::default() };
        d.Anonymous.pFile = &mut file;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        if WinVerifyTrust(HWND(-1isize as *mut _), &mut action, &mut d as *mut _ as *mut _) == 0 {
            return true;
        }
        let Ok(f) = std::fs::File::open(path) else { return false };
        let mut admin = 0isize;
        if CryptCATAdminAcquireContext2(&mut admin, None, windows::core::w!("SHA256"), None, None).is_err() {
            return false;
        }
        let mut hash = [0u8; 64];
        let mut n = hash.len() as u32;
        let ok = CryptCATAdminCalcHashFromFileHandle2(admin, HANDLE(f.as_raw_handle()), &mut n, Some(hash.as_mut_ptr()), None).is_ok();
        let mut found = false;
        if ok {
            let cat = CryptCATAdminEnumCatalogFromHash(admin, &hash[..n as usize], None, None);
            found = cat != 0;
            if found {
                let _ = CryptCATAdminReleaseCatalogContext(admin, cat, 0);
            }
        }
        let _ = CryptCATAdminReleaseContext(admin, 0);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_gives_types_links_and_abilities() {
        let xml = r#"<Package><Properties><PublisherDisplayName>Example Ltd</PublisherDisplayName><Description>ms-resource:x</Description></Properties>
          <Applications><Application Id="Other"><uap:FileType>.zip</uap:FileType></Application>
          <Application Id="App" Executable="a.exe"><uap:VisualElements DisplayName="Player" Description="A video player" />
            <uap:FileTypeAssociation Name="v"><uap:SupportedFileTypes><uap:FileType>.MP4</uap:FileType><uap:FileType ContentType="x">.mkv</uap:FileType></uap:SupportedFileTypes></uap:FileTypeAssociation>
            <uap:Protocol Name="exampleplayer" /></Application></Applications>
          <Capabilities><Capability Name="internetClient"/><uap:Capability Name="videosLibrary"/></Capabilities></Package>"#;
        let mut f = Facts::default();
        manifest(xml, "App", &mut f);
        assert_eq!(f.types, ["mp4", "mkv"]);
        assert_eq!(f.links, ["exampleplayer"]);
        assert_eq!(f.caps, ["internetclient", "videoslibrary"]);
        assert_eq!((f.publisher.as_str(), f.text.trim(), f.game), ("example ltd", "a video player", false));
    }

    #[test]
    fn commands_and_places() {
        assert_eq!(program_in(r#""C:\A b\X.exe" "%1""#), r"c:\a b\x.exe");
        assert_eq!(program_in(r"C:\A b\x.EXE /open %1"), r"c:\a b\x.exe");
        assert_eq!(program_in("rundll32 x"), "");
        assert!(game_place(r"D:\SteamLibrary\steamapps\common\Example\ex.exe") && game_link("steam://rungameid/1") && !game_place(r"C:\Program Files\Example\ex.exe"));
        assert_eq!(kind_of("flac"), Some("sound"));
        assert_eq!(kind_of("xyz"), None);
    }

    #[test]
    fn reads_this_computer() {
        // Windows' own files: the same on every PC
        let root = std::env::var("SystemRoot").unwrap();
        let exe = |n: &str| format!(r"{root}\System32\{n}");
        assert!(console(&exe("cmd.exe")) && !console(&exe("taskmgr.exe")));
        assert!(version(&exe("cmd.exe")).0.contains("Microsoft"));
        assert!(signed(&exe("cmd.exe")), "signed by a catalogue");
        assert!(!signed(&std::env::current_exe().unwrap().to_string_lossy()), "this test is not signed");
    }
}
