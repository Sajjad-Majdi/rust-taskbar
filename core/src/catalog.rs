//! A built-in list of well-known apps by topic: the Start page's default folders (Sajjad 2026-11-30/12-01: «از اول
//! ... با دسته بندی موضوعی واقعی»; finer topics, and the common apps of most people, not only this PC). Data only;
//! add an app by adding its key to its topic.
//!
//! A key is matched against one installed app (case-insensitive):
//! - `"x:code.exe"`: the program's file name (only for programs that are the app itself; never a host such as
//!   cmd.exe, powershell.exe, wsl.exe, mmc.exe or explorer.exe, which many shortcuts start);
//! - `"i:Microsoft.WindowsCalculator"`: the start of the AppUserModelID or parsing name (the same in every Windows
//!   language, so Windows' own apps are found whatever their shown name is; `sys!` makes one for a program in
//!   System32, the folder's GUID being part of the id);
//! - `"=Word"`: exactly this name;
//! - anything else: the name, or the name followed by a version or edition ("Visual Studio 2022",
//!   "PyCharm Community Edition", "Python 3.13 (64-bit)").
//! The first topic in `TOPICS` that knows an app takes it (AI before Programming: agentic coding apps are AI).
use crate::apps::App;

pub const AI: &str = "AI";
pub const PROGRAMMING: &str = "Programming";
pub const BROWSERS: &str = "Browsers";
pub const CHAT: &str = "Chat & Social";
pub const OFFICE: &str = "Office & Docs";
pub const NOTES: &str = "Notes & Tasks";
pub const DESIGN: &str = "Design & Photo";
pub const MEDIA: &str = "Video & Music";
pub const GAMES: &str = "Games";
pub const VPN: &str = "VPN & Network";
pub const SYSTEM: &str = "System Tools";
pub const FILES: &str = "Files & Utilities";
/// Apps of a topic with only one app here, and apps no topic knows (Sajjad 2026-12-01: «بقیه اپ‌ها ... برن تو Other»)
pub const OTHER: &str = "Other";

/// The topic folders of 0.4.15 / 0.4.16: a folder with one of these names was made by the app, not named by the
/// user, so "Sort into folders" sorts its apps again.
pub const OLD_TOPICS: &[&str] = &["Programming", "AI", "Internet & Chat", "Work & Docs", "Media & Fun", "Tools"];

/// The default groups of the Start page and the topic folders each one holds, in order (Sajjad 2026-12-01).
pub const GROUPS: &[(&str, &[&str])] = &[("Work", &[AI, PROGRAMMING, OFFICE, NOTES]), ("Internet", &[BROWSERS, CHAT, VPN]), ("Fun", &[MEDIA, GAMES, DESIGN]), ("System", &[SYSTEM, FILES, OTHER])];

/// Folder sizes: 0 small (one cell), 1 medium (2 x 2), 2 large (3 x 3).
pub const SMALL: u8 = 0;
pub const MEDIUM: u8 = 1;
pub const LARGE: u8 = 2;

/// A topic folder's first size: large (3 x 3) only when at least 7 apps exist so a 3 x 3 card never sits with
/// an empty bottom row; medium (2 x 2) for 3..6 apps in main topics; small (1 x 1) for 1..2 apps or minor topics.
pub fn default_size(topic: &str, apps: usize) -> u8 {
    if apps <= 2 {
        return SMALL;
    }
    match topic {
        BROWSERS | CHAT | OFFICE => if apps >= 7 { LARGE } else { MEDIUM },
        AI | PROGRAMMING | MEDIA | DESIGN => MEDIUM,
        _ => SMALL,
    }
}

/// The default group of a topic folder.
pub fn group_of(topic: &str) -> &'static str {
    GROUPS.iter().find(|(_, t)| t.contains(&topic)).map(|(g, _)| *g).unwrap_or("System")
}

/// Every topic name, new (in the groups' order) and old: a folder named so was made by the app.
pub fn is_topic_name(name: &str) -> bool {
    let n = name.trim();
    GROUPS.iter().flat_map(|(_, t)| t.iter()).any(|t| t.eq_ignore_ascii_case(n)) || OLD_TOPICS.iter().any(|t| t.eq_ignore_ascii_case(n))
}

/// The topics in the groups' order (Work, Internet, Fun, System).
pub fn topic_order() -> Vec<&'static str> {
    GROUPS.iter().flat_map(|(_, t)| t.iter().copied()).collect()
}

/// A Windows program in System32 by its file: the id is "{System32 GUID}\file", the same in every language.
macro_rules! sys {
    ($f:literal) => {
        concat!("i:{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\", $f)
    };
}

/// The topics with the keys of their apps, in matching order: the first that knows an app takes it.
pub const TOPICS: &[(&str, &[&str])] = &[
    (
        AI,
        &[
            "ChatGPT", "i:OpenAI.", "Codex", "=Claude", "i:Claude_", "i:com.squirrel.AnthropicClaude", "x:claude.exe", "Claude Code", "Copilot", "i:Microsoft.Copilot",
            "Microsoft Copilot", "GitHub Copilot", "Gemini", "i:com.google.gemini", "Perplexity", "x:perplexity.exe", "LM Studio", "x:lm studio.exe", "Ollama",
            "x:ollama app.exe", "Jan", "GPT4All", "Msty", "AnythingLLM", "Unsloth", "DeepSeek", "Grok", "Poe", "Le Chat", "Mistral", "Kimi", "Qwen", "Doubao",
            "Pinokio", "ComfyUI", "Stability Matrix", "Upscayl", "Krea", "Midjourney", "Cherry Studio", "Chatbox", "LibreChat", "Open WebUI", "Leonardo.Ai",
            // agentic coding apps are AI (Sajjad 2026-12-01: «اپ‌های agentic ... جزو AI هستند دیگه»)
            "Cursor", "x:cursor.exe", "i:Anysphere.Cursor", "Windsurf", "x:windsurf.exe", "Antigravity", "i:electron.app.Antigravity", "x:antigravity.exe", "Qoder",
            "i:AlibabaCloud.Qoder", "Trae", "Kiro", "ZCode", "i:dev.zcode.app", "Cline", "i:bot.cline.app", "OpenCode", "i:ai.opencode", "Roo Code", "Kilo Code",
            "Void", "PearAI", "Aide", "Goose", "Devin", "Augment", "Tabnine", "MiniMax Hub", "MiniMax", "WorkBuddy AI", "OpenClaw Companion", "Click to Do",
            "i:MicrosoftWindows.Client.CoreAI",
        ],
    ),
    (
        PROGRAMMING,
        &[
            "Visual Studio Code", "x:code.exe", "i:Microsoft.VisualStudioCode", "Visual Studio Code - Insiders", "VSCodium", "Visual Studio", "x:devenv.exe",
            "Visual Studio Installer", "Blend for Visual Studio", "Developer Command Prompt for VS", "Developer PowerShell for VS", "Zed", "IntelliJ IDEA", "PyCharm",
            "WebStorm", "CLion", "Rider", "GoLand", "PhpStorm", "RubyMine", "DataGrip", "DataSpell", "RustRover", "Fleet", "Aqua", "JetBrains Toolbox",
            "Android Studio", "x:studio64.exe", "Eclipse", "x:eclipse.exe", "NetBeans", "Apache NetBeans", "Sublime Text", "x:sublime_text.exe", "Sublime Merge",
            "Notepad++", "x:notepad++.exe", "Vim", "gVim", "Neovim", "Emacs", "Atom", "Brackets", "Lapce", "Helix", "=Git Bash", "=Git GUI", "=Git CMD",
            "x:git-bash.exe", "GitHub Desktop", "Sourcetree", "GitKraken", "Fork", "Git Extensions", "TortoiseGit", "=Terminal", "i:Microsoft.WindowsTerminal",
            "Windows Terminal", "Warp", "WezTerm", "Alacritty", "Tabby", "x:hyper.exe", "Cmder", "ConEmu", "Python", "IDLE", "Node.js", "Node.js command prompt", "Docker Desktop",
            "x:docker desktop.exe", "Rancher Desktop", "Podman Desktop", "Postman", "x:postman.exe", "Insomnia", "Bruno", "HTTPie", "=WSL", "i:Microsoft.WSL",
            "WSL Settings", "Ubuntu", "Debian", "Kali Linux", "openSUSE", "MATLAB", "RStudio", "Anaconda Navigator", "Anaconda Prompt", "Jupyter Notebook",
            "JupyterLab", "Spyder", "Unity Hub", "Unity", "Godot", "Unreal Engine", "Qt Creator", "Arduino IDE", "Code::Blocks", "Dev-C++", "DBeaver",
            "MySQL Workbench", "pgAdmin 4", "HeidiSQL", "SQL Server Management Studio", "Azure Data Studio", "MongoDB Compass", "TablePlus", "Beekeeper Studio",
            "DB Browser for SQLite", "Redis Insight", "Dev Home", "i:Microsoft.Windows.DevHome", "Fiddler", "Charles", "Wireshark",
        ],
    ),
    (
        BROWSERS,
        &[
            "x:chrome.exe", "Google Chrome", "x:msedge.exe", "Microsoft Edge", "x:firefox.exe", "Mozilla Firefox", "Firefox", "Firefox Developer Edition",
            "Firefox Nightly", "x:opera.exe", "Opera", "Opera GX", "Opera Air", "x:brave.exe", "Brave", "x:vivaldi.exe", "Vivaldi", "Tor Browser",
            "Mullvad Browser", "x:zen.exe", "Zen Browser", "Arc", "Dia", "Comet", "Yandex", "x:browser.exe", "Waterfox", "LibreWolf", "Floorp", "Thorium",
            "Chromium", "Ungoogled Chromium", "Maxthon", "Pale Moon", "Internet Explorer", "DuckDuckGo", "Sidekick", "Ulaa", "Avast Secure Browser",
            "AVG Secure Browser", "UC Browser", "Coc Coc", "360 Browser", "Cent Browser", "Slimjet", "SeaMonkey", "Min",
        ],
    ),
    (
        CHAT,
        &[
            "x:telegram.exe", "i:Telegram.TelegramDesktop", "Telegram", "Telegram Desktop", "Telegram Web", "Unigram", "AyuGram", "64Gram", "Kotatogram",
            "Nekogram", "WhatsApp", "i:5319275A.WhatsAppDesktop", "x:whatsapp.exe", "WhatsApp Web", "Discord", "x:discord.exe", "Vesktop", "Microsoft Teams",
            "i:MSTeams", "Teams", "Zoom", "Zoom Workplace", "x:zoom.exe", "Skype", "Slack", "x:slack.exe", "Signal", "Viber", "Messenger", "Facebook",
            "Instagram", "=X", "Twitter", "Threads", "TikTok", "Reddit", "LinkedIn", "Pinterest", "LINE", "WeChat", "QQ", "KakaoTalk", "Element", "Session",
            "Threema", "Wire", "Mattermost", "Rocket.Chat", "Zalo", "Webex", "Cisco Webex Meetings", "Google Meet", "Google Chat", "GoTo Meeting", "Jitsi Meet",
            "TeamSpeak", "Mumble", "Guilded", "Bale", "Bale Web", "Eitaa", "Eitaa Web", "Rubika", "Rubika Web", "Soroush", "Soroush Plus", "Splus", "iGap", "Gap",
            "Phone Link", "i:Microsoft.YourPhone", "Snapchat", "Beeper", "Franz", "Rambox", "Ferdium",
        ],
    ),
    (
        OFFICE,
        &[
            "=Word", "i:Microsoft.Office.WINWORD", "x:winword.exe", "=Excel", "i:Microsoft.Office.EXCEL", "x:excel.exe", "=PowerPoint", "i:Microsoft.Office.POWERPNT",
            "x:powerpnt.exe", "=Outlook", "i:Microsoft.OutlookForWindows", "i:Microsoft.Office.OUTLOOK", "x:outlook.exe", "Outlook (classic)", "=Access",
            "=Publisher", "=Visio", "=Project", "Microsoft 365", "Microsoft 365 Copilot", "Office", "Office Language Preferences", "Spreadsheet Compare",
            "Database Compare", "Power Automate", "Power BI Desktop", "Adobe Acrobat", "Adobe Acrobat Reader", "Adobe Acrobat DC", "Acrobat Reader",
            "x:acrobat.exe", "x:acrord32.exe", "Foxit PDF Reader", "Foxit PDF Editor", "Foxit Reader", "SumatraPDF", "PDF-XChange Editor", "PDF-XChange Viewer",
            "Nitro PDF Pro", "PDFgear", "LibreOffice", "LibreOffice Writer", "LibreOffice Calc", "LibreOffice Impress", "LibreOffice Draw", "LibreOffice Base",
            "LibreOffice Math", "OpenOffice", "WPS Office", "WPS Writer", "WPS Spreadsheets", "WPS Presentation", "OnlyOffice", "ONLYOFFICE", "Google Docs",
            "Google Sheets", "Google Slides", "Zotero", "Mendeley Reference Manager", "Mendeley Desktop", "EndNote", "TeXworks", "TeXstudio", "MiKTeX Console",
            "Overleaf", "LyX", "Calibre", "Kindle", "Thunderbird", "x:thunderbird.exe", "=Mail", "Mailbird", "eM Client", "Spark", "Grammarly", "Xodo",
        ],
    ),
    (
        NOTES,
        &[
            "OneNote", "i:Microsoft.Office.ONENOTE", "x:onenote.exe", "OneNote for Windows 10", "Notion", "Notion Calendar", "Obsidian", "Evernote", "Joplin",
            "Logseq", "Typora", "Todoist", "TickTick", "Any.do", "Microsoft To Do", "i:Microsoft.Todos", "Sticky Notes", "i:Microsoft.MicrosoftStickyNotes",
            "=Calendar", "Trello", "Asana", "ClickUp", "Monday.com", "Jira", "Linear", "Simplenote", "Standard Notes", "Google Keep", "Anytype", "AFFiNE",
            "AppFlowy", "Craft", "Capacities", "Heptabase", "Xmind", "Miro", "Milanote", "Notable", "Zettlr", "Microsoft Whiteboard", "Whiteboard",
            "Microsoft Loop", "Loop",
        ],
    ),
    (
        DESIGN,
        &[
            "=Paint", "i:Microsoft.Paint", "Paint 3D", "Paint.NET", "=Photos", "i:Microsoft.Windows.Photos", "=Camera", "i:Microsoft.WindowsCamera",
            "Adobe Photoshop", "Photoshop", "Adobe Lightroom", "Adobe Lightroom Classic", "Adobe Illustrator", "Adobe InDesign", "Adobe XD", "Adobe Premiere Pro",
            "Adobe Premiere Elements", "Adobe Premiere Rush", "Adobe After Effects", "Adobe Animate", "Adobe Express", "Adobe Bridge", "Adobe Creative Cloud",
            "Figma", "x:figma.exe", "Canva", "Blender", "GIMP", "Krita", "Inkscape", "DaVinci Resolve", "CapCut", "Microsoft Clipchamp", "Clipchamp",
            "i:Clipchamp.Clipchamp", "Kdenlive", "Shotcut", "OpenShot", "Wondershare Filmora", "Filmora", "VEGAS Pro", "Camtasia", "Affinity Photo",
            "Affinity Designer", "Affinity Publisher", "Affinity", "CorelDRAW", "Corel PaintShop Pro", "Corel Painter", "IrfanView", "XnView MP", "XnView",
            "FastStone Image Viewer", "ImageGlass", "Honeyview", "Darktable", "RawTherapee", "Capture One", "ACDSee", "Luminar Neo", "Penpot", "Lunacy",
            "SketchUp", "AutoCAD", "Fusion 360", "Autodesk Fusion", "FreeCAD", "3ds Max", "Maya", "Cinema 4D", "ZBrush", "Substance 3D Painter",
            "Substance Painter", "PureRef", "Aseprite", "Photopea", "Pixlr", "Rive", "Spline", "Framer", "Sketch", "Open Design",
        ],
    ),
    (
        MEDIA,
        &[
            "VLC media player", "x:vlc.exe", "PotPlayer", "x:potplayermini64.exe", "x:potplayermini.exe", "MPC-HC", "MPC-BE", "Media Player Classic", "KMPlayer",
            "GOM Player", "mpv", "SMPlayer", "=Media Player", "i:Microsoft.ZuneMusic", "Windows Media Player", "Windows Media Player Legacy",
            "i:Microsoft.Windows.MediaPlayer32", "Movies & TV", "Films & TV", "i:Microsoft.ZuneVideo", "Spotify", "x:spotify.exe", "iTunes", "Apple Music",
            "Apple TV", "Netflix", "Prime Video", "Amazon Prime Video", "Disney+", "YouTube", "YouTube Music", "Deezer", "TIDAL", "SoundCloud", "Amazon Music",
            "Pandora", "Audible", "Twitch", "Plex", "Kodi", "Jellyfin", "Stremio", "Emby", "foobar2000", "AIMP", "MusicBee", "Winamp", "MediaMonkey",
            "Dopamine", "OBS Studio", "x:obs64.exe", "Streamlabs", "Audacity", "x:audacity.exe", "Adobe Audition", "FL Studio", "Ableton Live", "REAPER",
            "Cubase", "Studio One", "LMMS", "Sound Recorder", "i:Microsoft.WindowsSoundRecorder", "Voice Recorder", "HandBrake", "Format Factory",
            "Any Video Converter", "Shazam", "Dolby Access", "i:DolbyLaboratories.DolbyAccess", "Voicemeeter", "Voicemeeter Banana", "Voicemeeter Potato",
            "Equalizer APO", "Peace", "4K Video Downloader", "yt-dlp", "Stacher",
        ],
    ),
    (
        GAMES,
        &[
            "Steam", "x:steam.exe", "Epic Games Launcher", "x:epicgameslauncher.exe", "=Xbox", "i:Microsoft.GamingApp", "i:Microsoft.XboxApp", "Game Bar",
            "i:Microsoft.XboxGamingOverlay", "Battle.net", "EA", "EA app", "Origin", "Ubisoft Connect", "Uplay", "GOG GALAXY", "GOG Galaxy", "Riot Client",
            "League of Legends", "VALORANT", "Minecraft Launcher", "Minecraft", "Roblox Player", "Roblox Studio", "Rockstar Games Launcher",
            "Solitaire & Casual Games", "Microsoft Solitaire Collection", "i:Microsoft.MicrosoftSolitaireCollection", "Playnite", "Heroic Games Launcher",
            "Amazon Games", "itch", "Bethesda.net Launcher", "Paradox Launcher", "Wargaming.net Game Center", "HoYoPlay", "Genshin Impact", "Honkai: Star Rail",
            "Fortnite", "Counter-Strike 2", "Dota 2", "PUBG", "PUBG: BATTLEGROUNDS", "Call of Duty", "Overwatch", "Apex Legends", "Rocket League",
            "GeForce NOW", "Xbox Cloud Gaming", "BlueStacks", "BlueStacks 5", "LDPlayer", "NoxPlayer", "MEmu", "Moonlight", "Steam Link", "RetroArch",
            "Dolphin", "PCSX2", "PPSSPP", "Cemu", "Ryujinx", "Yuzu", "DuckStation", "Prism Launcher", "CurseForge", "Overwolf", "Razer Cortex",
        ],
    ),
    (
        VPN,
        &[
            "v2rayN", "x:v2rayn.exe", "NekoRay", "Nekobox", "Throne", "Hiddify", "Clash Verge", "Clash Verge Rev", "Clash for Windows", "Clash", "Karing",
            "Furious", "Invisible Man - XRay", "Shadowsocks", "Windscribe", "x:windscribe.exe", "OpenVPN GUI", "OpenVPN Connect", "OpenVPN", "WireGuard",
            "x:wireguard.exe", "Cloudflare WARP", "1.1.1.1", "Proton VPN", "ProtonVPN", "NordVPN", "ExpressVPN", "Surfshark", "Mullvad VPN", "CyberGhost",
            "Private Internet Access", "PIA", "IPVanish", "Hotspot Shield", "TunnelBear", "hide.me VPN", "Betternet", "Psiphon", "x:psiphon3.exe", "Outline",
            "Lantern", "Ultrasurf", "Proxifier", "Cisco AnyConnect Secure Mobility Client", "Cisco Secure Client", "FortiClient", "GlobalProtect", "Tailscale",
            "ZeroTier", "Radmin VPN", "Hamachi", "LogMeIn Hamachi", "SoftEther VPN Client", "Speedtest", "Internet Download Manager", "x:idman.exe",
            "Free Download Manager", "x:fdm.exe", "JDownloader 2", "JDownloader", "Xtreme Download Manager", "EagleGet", "Motrix", "x:qbittorrent.exe",
            "qBittorrent", "uTorrent", "µTorrent", "BitTorrent", "Transmission", "Deluge", "Tixati", "Vuze", "BitComet", "x:filezilla.exe", "FileZilla",
            "WinSCP", "PuTTY", "x:putty.exe", "KiTTY", "MobaXterm", "Termius", "Bitvise SSH Client", "AnyDesk", "TeamViewer", "RustDesk", "Parsec",
            "Chrome Remote Desktop", "Remote Desktop Connection", "i:Microsoft.Windows.RemoteDesktop", "x:mstsc.exe", "Windows App", "Quick Assist",
            "i:MicrosoftCorporationII.QuickAssist", "Advanced IP Scanner", "Angry IP Scanner", "NetLimiter", "GlassWire", "Fing", "LocalSend",
        ],
    ),
    (
        SYSTEM,
        &[
            "=Settings", "i:windows.immersivecontrolpanel", "=Control Panel", "i:Microsoft.Windows.ControlPanel", "Task Manager", "x:taskmgr.exe",
            "=Command Prompt", sys!("cmd.exe"), "=Windows PowerShell", "Windows PowerShell (x86)", "Windows PowerShell ISE", sys!("WindowsPowerShell"),
            "PowerShell 7", "PowerShell", "=PowerShell", "x:pwsh.exe", "Registry Editor", "x:regedit.exe", "Device Manager", "Disk Management",
            "Computer Management", "Event Viewer", "Services", sys!("services.msc"), "Task Scheduler", "Performance Monitor", "Resource Monitor", "x:perfmon.exe",
            "System Information", "x:msinfo32.exe", "System Configuration", "x:msconfig.exe", "Windows Tools", "i:Microsoft.Windows.AdministrativeTools",
            "Administrative Tools", "Windows Security", "i:Microsoft.SecHealthUI", "Windows Defender Firewall with Advanced Security", "Disk Cleanup",
            "x:cleanmgr.exe", "Defragment and Optimize Drives", "x:dfrgui.exe", "Recovery Drive", "x:recoverydrive.exe", "Windows Backup", "Windows Memory Diagnostic",
            "x:mdsched.exe", "Local Security Policy", "Print Management", "Component Services", "ODBC Data Sources", "iSCSI Initiator", "Hyper-V Manager",
            "Hyper-V Quick Create", "VirtualBox", "Oracle VM VirtualBox", "VMware Workstation", "VMware Workstation Pro", "VMware Player", "=Run",
            "i:Microsoft.Windows.Shell.RunDialog", "Steps Recorder", "Magnifier", "x:magnify.exe", "Narrator", "x:narrator.exe", "On-Screen Keyboard",
            "x:osk.exe", "Voice access", "Live captions", "Get Help", "i:Microsoft.GetHelp", "Get Started", "Microsoft Store", "i:Microsoft.WindowsStore",
            "CCleaner", "CPU-Z", "GPU-Z", "HWiNFO", "HWiNFO64", "HWMonitor", "CrystalDiskInfo", "CrystalDiskMark", "Process Explorer", "Process Monitor",
            "Process Hacker", "System Informer", "Autoruns", "Revo Uninstaller", "IObit Uninstaller", "Geek Uninstaller", "BCUninstaller", "Driver Booster",
            "Snappy Driver Installer", "Rufus", "Ventoy", "balenaEtcher", "MSI Afterburner", "RivaTuner Statistics Server", "ThrottleStop", "AMD Software",
            "i:AdvancedMicroDevicesInc-2.AMDRadeonSoftware", "NVIDIA App", "NVIDIA Control Panel", "i:NVIDIACorp.NVIDIAControlPanel", "GeForce Experience",
            "Intel Graphics Command Center", "Intel Driver & Support Assistant", "Armoury Crate", "i:B9ECED6F.ArmouryCrate", "MyASUS", "i:B9ECED6F.ASUSPCAssistant",
            "Lenovo Vantage", "Dell SupportAssist", "HP Support Assistant", "Realtek Audio Console", "i:RealtekSemiconductorCorp.RealtekAudioControl",
            "Microsoft PC Manager", "PC Manager", "Baidu PC Faster", "Advanced SystemCare", "Wise Care 365", "Glary Utilities", "Malwarebytes", "Kaspersky",
            "Avast Antivirus", "AVG AntiVirus", "ESET", "Bitdefender", "Norton 360", "McAfee", "Rust Task Manager", "Rust Taskbar on-off", "Stardock Start11",
            "Start11", "Stardock ModernMix", "Fences", "WindowBlinds", "Windhawk", "ExplorerPatcher", "StartAllBack", "Open-Shell", "TranslucentTB", "Rainmeter",
            "Wallpaper Engine", "Lively Wallpaper", "Microsoft Defender",
        ],
    ),
    (
        FILES,
        &[
            "=File Explorer", "i:Microsoft.Windows.Explorer", "Rust File Explorer", "Files", "Everything", "x:everything.exe", "7-Zip File Manager", "7-Zip",
            "x:7zfm.exe", "WinRAR", "x:winrar.exe", "PeaZip", "Bandizip", "NanaZip", "WinZip", "Total Commander", "Directory Opus", "OneCommander", "XYplorer",
            "FreeCommander", "Double Commander", "Q-Dir", "=Notepad", "i:Microsoft.WindowsNotepad", "x:notepad.exe", "=Calculator", "i:Microsoft.WindowsCalculator",
            "Snipping Tool", "i:Microsoft.ScreenSketch", "ShareX", "Greenshot", "Lightshot", "Flameshot", "Snagit", "=Clock", "i:Microsoft.WindowsAlarms",
            "Character Map", "x:charmap.exe", "PowerToys", "AutoHotkey", "Ditto", "Rust Seek & Date", "OneDrive", "Microsoft OneDrive", "Google Drive", "Dropbox",
            "MEGA", "MEGAsync", "pCloud Drive", "Syncthing", "Nextcloud", "TreeSize", "TreeSize Free", "WizTree", "WinDirStat", "TeraCopy", "FastCopy",
            "Bulk Rename Utility", "Recuva", "EaseUS Data Recovery Wizard", "KDE Connect", "HP Smart", "Microsoft Photos Legacy", "Weather", "i:Microsoft.BingWeather",
            "Maps", "i:Microsoft.WindowsMaps", "Microsoft News", "Translator", "Keyboard Manager",
        ],
    ),
];

/// Words in a name that mark a document, a help file or an uninstaller, never the app itself.
const NOT_APPS: &[&str] = &["uninstall", "readme", "read me", "help", "manual", "manuals", "documentation", "docs", "release notes", "license", "faq", "faqs", "website", "what is new", "changelog", "tutorials"];
/// Files a shortcut may point to that are not programs.
const DOC_EXT: &[&str] = &[".txt", ".chm", ".html", ".htm", ".url", ".pdf", ".md", ".rtf", ".hlp"];
/// Windows' own help app: "Get Help" is an app, not a help file
const REAL_HELP: &[&str] = &["get help"];

/// Is this entry of All apps a document, a web link, a help file or an uninstaller (never pinned by topic)?
pub fn is_doc(app: &App) -> bool {
    let name = app.name.to_lowercase();
    let path = app.path.to_lowercase();
    let id = app.id.to_lowercase();
    if REAL_HELP.contains(&name.trim()) {
        return false;
    }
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
            || ["community", "professional", "ultimate", "enterprise", "edition", "preview", "insiders", "beta", "x64", "64-bit", "32-bit", "64 bit", "32 bit", "(x86)", "classic", "studio", "desktop", "app", "browser", "ise", "for windows", "client", "launcher", "pro", "free", "portable", "player"]
                .iter()
                .any(|w| rest.starts_with(w)))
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

/// A game the list does not know by name: it lives in a games library folder.
fn in_games_folder(path: &str) -> bool {
    let p = path.to_lowercase().replace('/', "\\");
    ["\\steamapps\\common\\", "\\epic games\\", "\\gog games\\", "\\gog galaxy\\games\\", "\\ea games\\", "\\ubisoft game launcher\\games\\", "\\riot games\\", "\\games\\"].iter().any(|d| p.contains(d))
}

/// The topic of an installed app, when the list knows it (Other is never given here: it is the rest).
pub fn topic(app: &App) -> Option<&'static str> {
    if is_doc(app) {
        return None;
    }
    if let Some(t) = TOPICS.iter().find(|(_, keys)| keys.iter().any(|k| key_matches(k, &app.name, &app.id, &app.path))).map(|(f, _)| *f) {
        return Some(t);
    }
    in_games_folder(&app.path).then_some(GAMES)
}

/// A web app made by a browser ("Install as app"): the real app with the same name is preferred.
fn is_web_app(app: &App) -> bool {
    let p = app.path.to_lowercase();
    app.id.contains("._crx_") || p.ends_with("chrome_proxy.exe") || p.ends_with("msedge_proxy.exe")
}

/// The folder (topic) each app goes to, by the sort rule (Sajjad 2026-12-01): a topic gets its own folder only from
/// two apps; the app of a topic with one app, and (with `unknown`) an app no topic knows, go to Other. Documents and
/// uninstallers never go anywhere; one app per name (the real program before a browser's web app of that name).
/// Returns (topic, app ids) in the groups' order (Work, Internet, Fun, System), each folder's apps in the order given.
pub fn sort(apps: &[&App], unknown: bool) -> Vec<(&'static str, Vec<String>)> {
    let mut order: Vec<&App> = apps.to_vec();
    // the real program of a name first (stable: else the order given)
    order.sort_by_key(|a| is_web_app(a));
    let mut names: Vec<String> = vec![];
    let mut seen: Vec<String> = vec![];
    let mut picked: Vec<(&App, Option<&'static str>)> = vec![];
    for a in order {
        if is_doc(a) || seen.contains(&a.id) {
            continue;
        }
        let key = a.name.trim().to_lowercase();
        if names.contains(&key) {
            continue;
        }
        let t = topic(a);
        if t.is_none() && !unknown {
            continue;
        }
        names.push(key);
        seen.push(a.id.clone());
        picked.push((a, t));
    }
    // back to the order given
    picked.sort_by_key(|(a, _)| apps.iter().position(|x| x.id == a.id).unwrap_or(usize::MAX));
    let count = |t: &str| picked.iter().filter(|(_, x)| *x == Some(t)).count();
    let mut out: Vec<(&'static str, Vec<String>)> = vec![];
    for t in topic_order() {
        let ids: Vec<String> = picked
            .iter()
            .filter(|(_, x)| match x {
                Some(x) if t != OTHER => *x == t && count(x) >= 2,
                Some(x) => count(x) < 2,
                None => t == OTHER,
            })
            .map(|(a, _)| a.id.clone())
            .collect();
        if !ids.is_empty() {
            out.push((t, ids));
        }
    }
    out
}

/// The installed apps the list knows, sorted into their folders (the Start page of a new profile; `rtb app-topics`).
pub fn group(apps: &[App]) -> Vec<(&'static str, Vec<String>)> {
    let v: Vec<&App> = apps.iter().collect();
    sort(&v, false)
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
        assert!(key_matches(sys!("cmd.exe"), "Eingabeaufforderung", r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe", r"C:\WINDOWS\system32\cmd.exe"));
        // a shortcut that only starts cmd.exe (Node.js command prompt) is not the Command Prompt by its id
        assert!(!key_matches(sys!("cmd.exe"), "Node.js command prompt", "Microsoft.AutoGenerated.{499E}", r"C:\Windows\System32\cmd.exe"));
    }

    #[test]
    fn topics_of_well_known_apps() {
        let t = |name: &str, id: &str, path: &str| topic(&app(name, id, path));
        assert_eq!(t("Google Chrome", "Chrome", r"C:\Program Files\Google\Chrome\Application\chrome.exe"), Some(BROWSERS));
        assert_eq!(t("Microsoft Edge", "MSEdge", r"C:\x\msedge.exe"), Some(BROWSERS));
        assert_eq!(t("Visual Studio Code", "Microsoft.VisualStudioCode", r"C:\x\Code.exe"), Some(PROGRAMMING));
        assert_eq!(t("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", ""), Some(PROGRAMMING));
        assert_eq!(t("Claude", "Claude_pzs8sxrjxfjjc!Claude", ""), Some(AI));
        assert_eq!(t("ChatGPT", "OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!ChatGPT", ""), Some(AI));
        // agentic coding apps are AI, not Programming
        for (n, id) in [("Cursor", "Anysphere.Cursor"), ("ZCode", "dev.zcode.app"), ("Antigravity", "electron.app.Antigravity"), ("Qoder", "AlibabaCloud.Qoder"), ("Windsurf", "w"), ("Kiro", "k"), ("Trae", "t")] {
            assert_eq!(t(n, id, ""), Some(AI), "{n}");
        }
        assert_eq!(t("Telegram", "Telegram.TelegramDesktop", r"C:\x\Telegram.exe"), Some(CHAT));
        assert_eq!(t("Rubika", "r", ""), Some(CHAT));
        assert_eq!(t("Excel", "Microsoft.Office.EXCEL.EXE.15", r"C:\x\EXCEL.EXE"), Some(OFFICE));
        assert_eq!(t("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", ""), Some(FILES));
        assert_eq!(t("Microsoft To Do", "Microsoft.Todos_8wekyb3d8bbwe!App", ""), Some(NOTES));
        assert_eq!(t("Obsidian", "o", ""), Some(NOTES));
        assert_eq!(t("Media Player", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", ""), Some(MEDIA));
        assert_eq!(t("PotPlayer 64 bit", r"{6D80}\DAUM\PotPlayer\PotPlayerMini64.exe", r"C:\Program Files\DAUM\PotPlayer\PotPlayerMini64.exe"), Some(MEDIA));
        assert_eq!(t("Adobe Photoshop 2025", "p", ""), Some(DESIGN));
        assert_eq!(t("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App", ""), Some(DESIGN));
        assert_eq!(t("Snipping Tool", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App", ""), Some(FILES));
        // Windows' own apps in another language are found by their ids
        assert_eq!(t("Explorador de archivos", "Microsoft.Windows.Explorer", ""), Some(FILES));
        assert_eq!(t("Configuración", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", ""), Some(SYSTEM));
        assert_eq!(t("Eingabeaufforderung", r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe", r"C:\WINDOWS\system32\cmd.exe"), Some(SYSTEM));
        assert_eq!(t("Registrierungs-Editor", r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\regedit.exe", r"C:\WINDOWS\regedit.exe"), Some(SYSTEM));
        assert_eq!(t("Dienste", r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\services.msc", r"C:\WINDOWS\system32\services.msc"), Some(SYSTEM));
        assert_eq!(t("v2rayN", r"C:\v2rayN\v2rayN.exe", r"C:\v2rayN\v2rayN.exe"), Some(VPN));
        assert_eq!(t("Internet Download Manager", r"{7C5A}\IDM\IDMan.exe", r"C:\x\IDMan.exe"), Some(VPN));
        assert_eq!(t("Steam", "Steam", r"C:\Program Files (x86)\Steam\steam.exe"), Some(GAMES));
        assert_eq!(t("Gears of War E-Day", r"D:\Games\Gears\GoW.exe", r"D:\Games\Gears\GoW.exe"), Some(GAMES));
        assert_eq!(t("Get Help", "Microsoft.GetHelp_8wekyb3d8bbwe!App", ""), Some(SYSTEM));
        // a shortcut that only starts a host program (Codex runs explorer.exe here) is not File Explorer
        assert_eq!(t("Codex", "Microsoft.AutoGenerated.{CE70}", r"C:\Windows\explorer.exe"), Some(AI));
        assert_eq!(t("claude-sandbox", "Microsoft.AutoGenerated.{4A9C}", r"C:\Windows\System32\wsl.exe"), None);
        assert_eq!(t("Node.js command prompt", "Microsoft.AutoGenerated.{499E}", r"C:\Windows\System32\cmd.exe"), Some(PROGRAMMING));
        // documents and uninstallers are never apps
        assert_eq!(t("Uninstall Windscribe", r"{6D80}\Windscribe\uninstall.exe", r"C:\Program Files\Windscribe\uninstall.exe"), None);
        assert_eq!(t("Python 3.13 Manuals (64-bit)", r"C:\Python313\Doc\html\index.html", r"C:\Python313\Doc\html\index.html"), None);
        assert_eq!(t("Python 3.13 Module Docs (64-bit)", "Microsoft.AutoGenerated.{AA4C}", r"C:\Python313\python.exe"), None);
        assert_eq!(t("Git Release Notes", r"{6D80}\Git\ReleaseNotes.html", r"C:\Program Files\Git\ReleaseNotes.html"), None);
        assert_eq!(t("Unknown Thing", "Unknown.Thing", ""), None);
    }

    #[test]
    fn sorting_makes_folders_from_two_apps_and_an_other_folder() {
        let apps = vec![
            app("Claude", "Chrome._crx_fmpnlaolkdacoja.UserData.Profile1", r"C:\x\chrome_proxy.exe"),
            app("Claude", "com.squirrel.AnthropicClaude.claude", r"C:\x\claude.exe"),
            app("ChatGPT", "OpenAI.Codex_2p2nqsd0c76g0!App", ""),
            app("Google Chrome", "Chrome", r"C:\x\chrome.exe"),
            app("Microsoft Edge", "MSEdge", r"C:\x\msedge.exe"),
            app("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", ""),
            app("Telegram", "Telegram.TelegramDesktop", r"C:\x\Telegram.exe"),
            app("Visual Studio Code", "Microsoft.VisualStudioCode", r"C:\x\Code.exe"),
            app("Weird", "weird", ""),
        ];
        let refs: Vec<&App> = apps.iter().collect();
        // a new profile: unknown apps are not pinned; lone ones (Telegram, Code, Notepad) go to Other
        let g = sort(&refs, false);
        let names: Vec<&str> = g.iter().map(|x| x.0).collect();
        assert_eq!(names, [AI, BROWSERS, OTHER]);
        assert_eq!(g[0].1, ["com.squirrel.AnthropicClaude.claude", "OpenAI.Codex_2p2nqsd0c76g0!App"]);
        assert_eq!(g[1].1, ["Chrome", "MSEdge"]);
        assert_eq!(g[2].1, ["Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Telegram.TelegramDesktop", "Microsoft.VisualStudioCode"]);
        // pinned apps: an app no topic knows goes to Other too
        let g = sort(&refs, true);
        assert!(g.last().is_some_and(|x| x.0 == OTHER && x.1.contains(&"weird".to_string())));
        assert_eq!(group_of(BROWSERS), "Internet");
        assert_eq!(group_of(OTHER), "System");
        assert_eq!(default_size(BROWSERS, 9), LARGE);
        assert_eq!(default_size(AI, 9), MEDIUM);
        assert_eq!(default_size(GAMES, 9), SMALL);
        assert_eq!(default_size(BROWSERS, 2), SMALL);
        assert!(is_topic_name("Internet & Chat") && is_topic_name("chat & social") && !is_topic_name("My stuff"));
        // every topic is in exactly one group, and every group topic has keys (Other is the rest)
        for t in topic_order() {
            assert_eq!(GROUPS.iter().filter(|(_, v)| v.contains(&t)).count(), 1, "{t}");
            assert!(t == OTHER || TOPICS.iter().any(|(n, _)| *n == t), "{t}");
        }
    }
}
