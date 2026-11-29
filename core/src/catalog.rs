//! A built-in list of well-known apps by topic: the Start page's default folders (Sajjad 2026-11-30: «از اول ...
//! با دسته بندی موضوعی واقعی»). Data only; add an app by adding its key to its folder.
//!
//! A key is matched against one installed app (case-insensitive):
//! - `"x:code.exe"`: the program's file name (only for programs that are the app itself; never a host such as
//!   cmd.exe, powershell.exe, wsl.exe or explorer.exe, which many shortcuts start);
//! - `"i:Microsoft.WindowsCalculator"`: the start of the AppUserModelID (the same in every Windows language, so
//!   Windows' own apps are found whatever their shown name is);
//! - `"=Word"`: exactly this name;
//! - anything else: the name, or the name followed by a version or edition ("Visual Studio 2022",
//!   "PyCharm Community Edition", "Python 3.13 (64-bit)").
//! The first folder that knows an app takes it.
use crate::apps::App;

pub const PROGRAMMING: &str = "Programming";
pub const AI: &str = "AI";
pub const INTERNET_CHAT: &str = "Internet & Chat";
pub const WORK_DOCS: &str = "Work & Docs";
pub const MEDIA_FUN: &str = "Media & Fun";
pub const TOOLS: &str = "Tools";

/// The six folders (Sajjad 2026-11-30: exactly these, in this order), with the keys of their apps. Browsers, chat
/// apps and VPN apps go together; games go with media; remote-desktop apps are tools.
pub const FOLDERS: &[(&str, &[&str])] = &[
    (
        PROGRAMMING,
        &[
            "Visual Studio Code", "x:code.exe", "i:Microsoft.VisualStudioCode", "Visual Studio Code - Insiders", "Visual Studio", "x:devenv.exe", "Cursor",
            "x:cursor.exe", "Windsurf", "Antigravity", "Qoder", "Kiro", "Trae", "ZCode", "Zed", "IntelliJ IDEA", "PyCharm", "WebStorm", "CLion", "Rider", "GoLand",
            "PhpStorm", "RubyMine", "DataGrip", "DataSpell", "RustRover", "Fleet", "JetBrains Toolbox", "Android Studio", "x:studio64.exe", "Eclipse", "x:eclipse.exe",
            "NetBeans", "Apache NetBeans", "Sublime Text", "x:sublime_text.exe", "Notepad++", "x:notepad++.exe", "=Git Bash", "GitHub Desktop", "Sourcetree",
            "GitKraken", "Fork", "=Terminal", "i:Microsoft.WindowsTerminal", "Windows Terminal", "=Windows PowerShell", "PowerShell 7", "=PowerShell", "x:pwsh.exe",
            "=Command Prompt", "Python", "Node.js", "Docker Desktop", "x:docker desktop.exe", "Postman", "x:postman.exe", "Insomnia", "Bruno", "=WSL", "Ubuntu",
            "Debian", "Kali Linux", "MATLAB", "RStudio", "Anaconda Navigator", "Anaconda Prompt", "Jupyter Notebook", "Spyder", "Unity Hub", "Unity", "Godot",
            "Unreal Engine", "Epic Games Launcher (Unreal)", "Qt Creator", "Arduino IDE", "Code::Blocks", "DBeaver", "MySQL Workbench", "pgAdmin 4", "HeidiSQL",
            "SQL Server Management Studio", "Azure Data Studio", "MongoDB Compass", "VirtualBox", "Oracle VM VirtualBox", "VMware Workstation", "PuTTY", "x:putty.exe",
            "WinSCP", "MobaXterm", "Termius", "Wireshark", "Advanced IP Scanner",
        ],
    ),
    (
        AI,
        &[
            "ChatGPT", "i:OpenAI.", "Codex", "=Claude", "i:Claude_", "i:com.squirrel.AnthropicClaude", "x:claude.exe", "Copilot", "i:Microsoft.Copilot",
            "Microsoft Copilot", "Gemini", "i:com.google.gemini", "Perplexity", "LM Studio", "x:lm studio.exe", "Ollama", "x:ollama app.exe", "Jan", "GPT4All", "Msty",
            "AnythingLLM", "Unsloth", "DeepSeek", "Grok", "Poe", "Le Chat", "Mistral", "Cline", "OpenCode", "MiniMax Hub", "WorkBuddy AI", "OpenClaw Companion", "Kimi",
            "Qwen", "Doubao", "Pinokio", "ComfyUI", "Stability Matrix", "Upscayl", "Krea", "Midjourney",
        ],
    ),
    (
        INTERNET_CHAT,
        &[
            "x:chrome.exe", "Google Chrome", "x:msedge.exe", "Microsoft Edge", "x:firefox.exe", "Mozilla Firefox", "Firefox", "x:opera.exe", "Opera", "Opera GX",
            "x:brave.exe", "Brave", "x:vivaldi.exe", "Vivaldi", "Tor Browser", "x:zen.exe", "Zen Browser", "Arc", "Yandex", "x:browser.exe", "Waterfox", "LibreWolf",
            "Thorium", "Chromium", "x:qbittorrent.exe", "qBittorrent", "uTorrent", "BitTorrent", "x:filezilla.exe", "FileZilla", "Free Download Manager", "x:fdm.exe",
            "x:telegram.exe", "i:Telegram.TelegramDesktop", "Telegram", "Telegram Desktop", "Telegram Web", "WhatsApp", "i:5319275A.WhatsAppDesktop", "x:whatsapp.exe",
            "Discord", "x:discord.exe", "Microsoft Teams", "i:MSTeams", "Teams", "Zoom", "Zoom Workplace", "x:zoom.exe", "Skype", "Slack", "x:slack.exe", "Signal",
            "Viber", "Messenger", "Instagram", "LINE", "WeChat", "Element", "Bale", "Bale Web", "Eitaa", "Eitaa Web", "Rubika", "Soroush", "Soroush Plus", "Google Meet",
            "Mail", "Thunderbird", "x:thunderbird.exe", "Phone Link", "i:Microsoft.YourPhone", "v2rayN", "x:v2rayn.exe", "NekoRay", "Nekobox", "Hiddify", "Clash Verge",
            "Clash for Windows", "Clash", "Windscribe", "x:windscribe.exe", "OpenVPN GUI", "OpenVPN Connect", "OpenVPN", "WireGuard", "x:wireguard.exe",
            "Cloudflare WARP", "1.1.1.1", "Proton VPN", "ProtonVPN", "NordVPN", "ExpressVPN", "Surfshark", "Mullvad VPN", "Psiphon", "x:psiphon3.exe", "Outline",
            "Lantern", "Cisco AnyConnect Secure Mobility Client", "Cisco Secure Client", "FortiClient", "Tailscale", "ZeroTier", "Speedtest",
        ],
    ),
    (
        WORK_DOCS,
        &[
            "=Word", "i:Microsoft.Office.WINWORD", "x:winword.exe", "=Excel", "i:Microsoft.Office.EXCEL", "x:excel.exe", "=PowerPoint", "i:Microsoft.Office.POWERPNT",
            "x:powerpnt.exe", "=Outlook", "i:Microsoft.OutlookForWindows", "i:Microsoft.Office.OUTLOOK", "x:outlook.exe", "OneNote", "i:Microsoft.Office.ONENOTE",
            "x:onenote.exe", "=Access", "=Publisher", "Microsoft 365", "Microsoft 365 Copilot", "=Notepad", "i:Microsoft.WindowsNotepad", "x:notepad.exe",
            "Sticky Notes", "i:Microsoft.MicrosoftStickyNotes", "Microsoft To Do", "i:Microsoft.Todos", "Notion", "Obsidian", "Evernote", "Joplin", "Logseq", "Typora",
            "Adobe Acrobat", "Adobe Acrobat Reader", "Acrobat Reader", "x:acrobat.exe", "Foxit PDF Reader", "Foxit PDF Editor", "SumatraPDF", "PDF-XChange Editor",
            "LibreOffice", "LibreOffice Writer", "LibreOffice Calc", "LibreOffice Impress", "WPS Office", "OnlyOffice", "ONLYOFFICE", "Zotero",
            "Mendeley Reference Manager", "TeXworks", "TeXstudio", "MiKTeX Console", "Overleaf", "Calendar", "Google Drive", "Dropbox",
        ],
    ),
    (
        MEDIA_FUN,
        &[
            "VLC media player", "x:vlc.exe", "PotPlayer", "MPC-HC", "MPC-BE", "KMPlayer", "GOM Player", "Spotify", "x:spotify.exe", "=Photos",
            "i:Microsoft.Windows.Photos", "=Media Player", "i:Microsoft.ZuneMusic", "Movies & TV", "Films & TV", "i:Microsoft.ZuneVideo", "=Paint", "i:Microsoft.Paint",
            "Paint 3D", "Paint.NET", "Adobe Photoshop", "Photoshop", "Adobe Lightroom", "Adobe Lightroom Classic", "Adobe Premiere Pro", "Adobe After Effects",
            "Adobe Illustrator", "Adobe Audition", "GIMP", "Krita", "Inkscape", "Blender", "OBS Studio", "x:obs64.exe", "CapCut", "DaVinci Resolve", "Audacity",
            "x:audacity.exe", "Microsoft Clipchamp", "Clipchamp", "i:Clipchamp.Clipchamp", "=Camera", "i:Microsoft.WindowsCamera", "Sound Recorder",
            "i:Microsoft.WindowsSoundRecorder", "Voice Recorder", "HandBrake", "Figma", "Canva", "foobar2000", "AIMP", "MusicBee", "iTunes", "Apple Music", "Kdenlive",
            "Shotcut", "ShareX", "IrfanView", "XnView MP", "FastStone Image Viewer", "ImageGlass", "Affinity Photo", "Affinity Designer", "CorelDRAW", "Steam",
            "x:steam.exe", "Epic Games Launcher", "x:epicgameslauncher.exe", "=Xbox", "i:Microsoft.GamingApp", "i:Microsoft.XboxApp", "Game Bar",
            "i:Microsoft.XboxGamingOverlay", "Battle.net", "EA", "EA app", "Ubisoft Connect", "GOG GALAXY", "GOG Galaxy", "Riot Client", "League of Legends", "VALORANT",
            "Minecraft Launcher", "Minecraft", "Roblox Player", "Rockstar Games Launcher", "Solitaire & Casual Games", "Microsoft Solitaire Collection",
            "i:Microsoft.MicrosoftSolitaireCollection", "Playnite", "Heroic Games Launcher", "Amazon Games", "itch",
        ],
    ),
    (
        TOOLS,
        &[
            "=File Explorer", "i:Microsoft.Windows.Explorer", "=Settings", "i:windows.immersivecontrolpanel", "=Control Panel", "i:Microsoft.Windows.ControlPanel",
            "Task Manager", "x:taskmgr.exe", "=Calculator", "i:Microsoft.WindowsCalculator", "Snipping Tool", "i:Microsoft.ScreenSketch", "=Clock",
            "i:Microsoft.WindowsAlarms", "Microsoft Store", "i:Microsoft.WindowsStore", "Windows Security", "i:Microsoft.SecHealthUI", "Rust File Explorer",
            "Rust Task Manager", "Rust Seek & Date", "7-Zip File Manager", "7-Zip", "x:7zfm.exe", "WinRAR", "x:winrar.exe", "PeaZip", "Bandizip", "NanaZip",
            "Internet Download Manager", "x:idman.exe", "Everything", "x:everything.exe", "PowerToys", "Process Explorer", "Revo Uninstaller", "CCleaner", "Rufus",
            "CrystalDiskInfo", "CPU-Z", "HWiNFO", "Ditto", "AutoHotkey", "Remote Desktop Connection", "i:Microsoft.Windows.RemoteDesktop", "x:mstsc.exe", "Windows App",
            "AnyDesk", "TeamViewer", "RustDesk",
        ],
    ),
];

/// Words in a name that mark a document, a help file or an uninstaller, never the app itself.
const NOT_APPS: &[&str] = &["uninstall", "readme", "read me", "help", "manual", "documentation", "docs", "release notes", "license", "faq", "faqs", "website", "what is new", "changelog"];
/// Files a shortcut may point to that are not programs.
const DOC_EXT: &[&str] = &[".txt", ".chm", ".html", ".htm", ".url", ".pdf", ".md", ".rtf", ".hlp", ".msc"];

/// Is this entry of All apps a document, a web link, a help file or an uninstaller (never pinned by topic)?
pub fn is_doc(app: &App) -> bool {
    let name = app.name.to_lowercase();
    let path = app.path.to_lowercase();
    let id = app.id.to_lowercase();
    id.starts_with("http:") || id.starts_with("https:") || DOC_EXT.iter().any(|e| path.ends_with(e) || id.ends_with(e)) || NOT_APPS.iter().any(|w| has_word(&name, w))
}

/// `w` in `s` as whole words (not inside a longer word).
fn has_word(s: &str, w: &str) -> bool {
    let b = s.as_bytes();
    let mut from = 0;
    while let Some(k) = s[from..].find(w) {
        let (a, z) = (from + k, from + k + w.len());
        let left = a == 0 || !b[a - 1].is_ascii_alphanumeric();
        let right = z >= b.len() || !b[z].is_ascii_alphanumeric();
        if left && right {
            return true;
        }
        from = a + 1;
    }
    false
}

/// The name is `key`, or `key` followed by a version, an edition or a note in brackets.
fn name_is(name: &str, key: &str) -> bool {
    let (n, k) = (name.to_lowercase(), key.to_lowercase());
    if n == k {
        return true;
    }
    let Some(rest) = n.strip_prefix(&k) else { return false };
    let rest = rest.trim_start();
    // "Visual Studio 2022", "PyCharm Community Edition", "Python 3.13 (64-bit)", "Spotify - Music"; never "Paint.NET"
    // for "Paint" or "Git FAQs" for "Git"
    rest.len() < n.len() - k.len()
        && (rest.starts_with(|c: char| c.is_ascii_digit() || c == '(' || c == '-' || c == '–')
            || ["community", "professional", "ultimate", "enterprise", "edition", "preview", "insiders", "beta", "x64", "64-bit", "32-bit", "(x86)", "classic", "studio", "desktop", "app", "browser"].iter().any(|w| rest.starts_with(w)))
}

/// Does `key` (see the module text) name this app?
pub fn key_matches(key: &str, name: &str, id: &str, path: &str) -> bool {
    if let Some(exe) = key.strip_prefix("x:") {
        let file = path.rsplit(['\\', '/']).next().unwrap_or("");
        return !file.is_empty() && file.eq_ignore_ascii_case(exe);
    }
    if let Some(p) = key.strip_prefix("i:") {
        return id.len() >= p.len() && id.is_char_boundary(p.len()) && id[..p.len()].eq_ignore_ascii_case(p);
    }
    if let Some(n) = key.strip_prefix('=') {
        return name.trim().eq_ignore_ascii_case(n);
    }
    name_is(name.trim(), key)
}

/// The topic folder of an installed app, when the list knows it.
pub fn topic(app: &App) -> Option<&'static str> {
    if is_doc(app) {
        return None;
    }
    FOLDERS.iter().find(|(_, keys)| keys.iter().any(|k| key_matches(k, &app.name, &app.id, &app.path))).map(|(f, _)| *f)
}

/// A web app made by a browser ("Install as app"): the real app with the same name is preferred.
fn is_web_app(app: &App) -> bool {
    let p = app.path.to_lowercase();
    app.id.contains("._crx_") || p.ends_with("chrome_proxy.exe") || p.ends_with("msedge_proxy.exe")
}

/// The most apps one default folder takes (a folder page shows four rows of six).
pub const FOLDER_MAX: usize = 24;

/// Installed apps the list knows, grouped by topic in the folders' order: (folder, app ids), each app once, one app
/// per name (the real program before a browser's web app of the same name), at most FOLDER_MAX in a folder.
pub fn group(apps: &[App]) -> Vec<(&'static str, Vec<String>)> {
    let mut out: Vec<(&'static str, Vec<String>)> = FOLDERS.iter().map(|(f, _)| (*f, vec![])).collect();
    let mut order: Vec<&App> = apps.iter().collect();
    // the real program of a name first; else All apps' order (by name)
    order.sort_by_key(|a| is_web_app(a));
    let mut names: Vec<String> = vec![];
    for a in order {
        let Some(f) = topic(a) else { continue };
        let key = a.name.trim().to_lowercase();
        if names.contains(&key) {
            continue;
        }
        if let Some(slot) = out.iter_mut().find(|(n, _)| *n == f) {
            if slot.1.len() < FOLDER_MAX && !slot.1.contains(&a.id) {
                slot.1.push(a.id.clone());
                names.push(key);
            }
        }
    }
    // each folder in All apps' order (apps comes sorted by name)
    for (_, ids) in out.iter_mut() {
        ids.sort_by_key(|id| apps.iter().position(|a| &a.id == id).unwrap_or(usize::MAX));
    }
    out.retain(|(_, v)| !v.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, id: &str, path: &str) -> App {
        App { name: name.into(), id: id.into(), path: path.into(), ..Default::default() }
    }

    #[test]
    fn keys_match_names_programs_and_ids() {
        assert!(key_matches("x:code.exe", "Visual Studio Code", "Microsoft.VisualStudioCode", r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\Code.exe"));
        assert!(key_matches("i:Microsoft.WindowsCalculator", "Rechner", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", ""));
        assert!(key_matches("=Word", "word", "x", ""));
        assert!(!key_matches("=Word", "WordPad", "x", ""));
        assert!(key_matches("Visual Studio", "Visual Studio 2022", "x", ""));
        assert!(key_matches("PyCharm", "PyCharm Community Edition 2024.1", "x", ""));
        assert!(key_matches("Python", "Python 3.13 (64-bit)", "x", ""));
        assert!(!key_matches("Paint", "Paint.NET", "x", ""));
        assert!(!key_matches("Git", "Git FAQs (Frequently Asked Questions)", "x", ""));
        assert!(!key_matches("Jan", "January Planner", "x", ""));
        assert!(!key_matches("x:code.exe", "Code", "x", ""));
    }

    #[test]
    fn topics_of_well_known_apps() {
        let t = |name: &str, id: &str, path: &str| topic(&app(name, id, path));
        assert_eq!(t("Google Chrome", "Chrome", r"C:\Program Files\Google\Chrome\Application\chrome.exe"), Some(INTERNET_CHAT));
        assert_eq!(t("Visual Studio Code", "Microsoft.VisualStudioCode", r"C:\x\Code.exe"), Some(PROGRAMMING));
        assert_eq!(t("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", ""), Some(PROGRAMMING));
        assert_eq!(t("Claude", "Claude_pzs8sxrjxfjjc!Claude", ""), Some(AI));
        assert_eq!(t("ChatGPT", "OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!ChatGPT", ""), Some(AI));
        assert_eq!(t("Telegram", "Telegram.TelegramDesktop", r"C:\x\Telegram.exe"), Some(INTERNET_CHAT));
        assert_eq!(t("Excel", "Microsoft.Office.EXCEL.EXE.15", r"C:\x\EXCEL.EXE"), Some(WORK_DOCS));
        assert_eq!(t("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", ""), Some(WORK_DOCS));
        assert_eq!(t("Media Player", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", ""), Some(MEDIA_FUN));
        assert_eq!(t("Snipping Tool", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App", ""), Some(TOOLS));
        assert_eq!(t("Explorador de archivos", "Microsoft.Windows.Explorer", ""), Some(TOOLS));
        assert_eq!(t("Configuración", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", ""), Some(TOOLS));
        assert_eq!(t("v2rayN", r"C:\v2rayN\v2rayN.exe", r"C:\v2rayN\v2rayN.exe"), Some(INTERNET_CHAT));
        assert_eq!(t("Steam", "Steam", r"C:\Program Files (x86)\Steam\steam.exe"), Some(MEDIA_FUN));
        // a shortcut that only starts a host program (Codex runs explorer.exe here) is not File Explorer
        assert_eq!(t("Codex", "Microsoft.AutoGenerated.{CE70}", r"C:\Windows\explorer.exe"), Some(AI));
        assert_eq!(t("claude-sandbox", "Microsoft.AutoGenerated.{4A9C}", r"C:\Windows\System32\wsl.exe"), None);
        // documents and uninstallers are never apps
        assert_eq!(t("Uninstall Windscribe", r"{6D80}\Windscribe\uninstall.exe", r"C:\Program Files\Windscribe\uninstall.exe"), None);
        assert_eq!(t("Python 3.13 Manuals (64-bit)", r"C:\Python313\Doc\html\index.html", r"C:\Python313\Doc\html\index.html"), None);
        assert_eq!(t("Python 3.13 Module Docs (64-bit)", "Microsoft.AutoGenerated.{AA4C}", r"C:\Python313\python.exe"), None);
        assert_eq!(t("Git Release Notes", r"{6D80}\Git\ReleaseNotes.html", r"C:\Program Files\Git\ReleaseNotes.html"), None);
        assert_eq!(t("Unknown Thing", "Unknown.Thing", ""), None);
    }

    #[test]
    fn grouping_keeps_one_app_per_name_and_the_folder_order() {
        let apps = vec![
            app("Claude", "Chrome._crx_fmpnlaolkdacoja.UserData.Profile1", r"C:\x\chrome_proxy.exe"),
            app("Claude", "com.squirrel.AnthropicClaude.claude", r"C:\x\claude.exe"),
            app("Google Chrome", "Chrome", r"C:\x\chrome.exe"),
            app("Telegram", "Telegram.TelegramDesktop", r"C:\x\Telegram.exe"),
            app("Visual Studio Code", "Microsoft.VisualStudioCode", r"C:\x\Code.exe"),
            app("Weird", "weird", ""),
        ];
        let g = group(&apps);
        let names: Vec<&str> = g.iter().map(|x| x.0).collect();
        assert_eq!(names, [PROGRAMMING, AI, INTERNET_CHAT]);
        assert_eq!(g[1].1, ["com.squirrel.AnthropicClaude.claude"]);
        assert_eq!(g[2].1, ["Chrome", "Telegram.TelegramDesktop"]);
        assert_eq!(FOLDERS.iter().map(|f| f.0).collect::<Vec<_>>(), ["Programming", "AI", "Internet & Chat", "Work & Docs", "Media & Fun", "Tools"]);
        assert!(!g.iter().any(|x| x.1.iter().any(|id| id == "weird")));
    }
}
