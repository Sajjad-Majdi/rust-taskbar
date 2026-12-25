//! The menu's own table of known apps by category. The keys are `catalog`'s (see there): "x:" the program's file,
//! "i:" the start of the app id (the same in every Windows language), "=" exactly this name, else the name with or
//! without a version after it. The first line that knows an app wins, so narrow keys stand before wide ones.
//! What is not here is looked up in `catalog` by topic.
use super::Cat;
use super::Cat::*;
use crate::apps::App;
use crate::catalog;

/// A program in System32 by its file: the id is "{System32 GUID}\file".
macro_rules! sys {
    ($f:literal) => {
        concat!("i:{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\", $f)
    };
}

pub const KNOWN: &[(Cat, &[&str])] = &[
    // names that begin like an app of another category
    (Sound, &["Virtual IO Control Panel", "Realtek Audio Console", "i:RealtekSemiconductorCorp.RealtekAudioControl", "Realtek HD Audio Manager", "Nahimic", "Sonic Studio", "DTS Sound Unbound", "Waves MaxxAudio"]),
    (Dev, &["Developer Command Prompt", "Developer PowerShell", "x64 Native Tools Command Prompt", "x86 Native Tools Command Prompt", "Node.js command prompt", "Install Additional Tools for Node.js", "Anaconda PowerShell Prompt", "Debuggable Package Manager", "Roblox Studio"]),
    (
        Dev,
        &[
            "Visual Studio Code", "i:Microsoft.VisualStudioCode", "x:code.exe", "Visual Studio", "x:devenv.exe", "Visual Studio Installer", "i:Microsoft.VisualStudio.Installer", "Blend for Visual Studio", "i:Blend.", "Android Studio", "x:studio64.exe",
            "=Terminal", "i:Microsoft.WindowsTerminal", "Command Prompt", sys!("cmd.exe"), "Windows PowerShell", "Windows PowerShell (x86)", "Windows PowerShell ISE", sys!("WindowsPowerShell"),
            "i:{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}\\WindowsPowerShell", "PowerShell", "x:pwsh.exe", "Git", "Git Bash", "Git CMD", "Git GUI", "Git Extensions", "GitHub Desktop", "GitHub CLI", "GitLab", "Docker Desktop", "i:Docker.DockerForWindows",
            "Python", "IDLE", "Node.js", "WSL", "i:Microsoft.WSL", "WSL Settings", "Dev Home", "i:Microsoft.Windows.DevHome", "Hyper-V Manager", "Hyper-V Quick Create", "ODBC Data Sources", sys!("odbcad32.exe"),
            "Cursor", "i:Anysphere.Cursor", "Windsurf", "Antigravity", "i:electron.app.Antigravity", "Qoder", "Trae", "Kiro", "ZCode", "Cline", "OpenCode", "Roo Code", "Zed", "Void", "Codex", "Claude Code", "Aider", "Warp",
            "IntelliJ IDEA", "PyCharm", "WebStorm", "CLion", "Rider", "GoLand", "PhpStorm", "RustRover", "DataGrip", "JetBrains Toolbox", "Sublime Text", "Notepad++", "Eclipse", "NetBeans", "Qt Creator", "Arduino IDE", "MCUXpresso", "STM32CubeIDE", "Keil",
            "PlatformIO", "Postman", "Insomnia", "DBeaver", "pgAdmin", "MySQL Workbench", "SQL Server Management Studio", "MongoDB Compass", "Unity Hub", "Unity", "Unreal Engine", "Godot", "MATLAB", "RStudio", "Jupyter Notebook", "Anaconda Navigator",
            "Wireshark", "Ghidra", "x64dbg", "IDA", "Flutter", "Dart", "Go", "Rustup", "CMake", "Vim", "Neovim", "Emacs", "PuTTY", "MobaXterm", "Termius", "Ubuntu", "Debian", "Kali Linux", "VirtualBox", "Oracle VirtualBox", "VMware Workstation",
        ],
    ),
    (
        Work,
        &[
            "=Word", "i:Microsoft.Office.WINWORD", "=Excel", "i:Microsoft.Office.EXCEL", "=PowerPoint", "i:Microsoft.Office.POWERPNT", "=Access", "i:Microsoft.Office.MSACCESS", "=Publisher", "=Visio", "=Project", "OneNote", "i:Microsoft.Office.ONENOTE",
            "Office", "Microsoft 365", "i:Microsoft.MicrosoftOfficeHub", "Office Language Preferences", "Spreadsheet Compare", "Database Compare", "Telemetry Log for Office", "Telemetry Dashboard for Office", "=Notepad", "i:Microsoft.WindowsNotepad", "WordPad",
            "=Calculator", "i:Microsoft.WindowsCalculator", "Character Map", sys!("charmap.exe"), "Microsoft To Do", "i:Microsoft.Todos", "Sticky Notes", "i:Microsoft.MicrosoftStickyNotes", "=Calendar", "Notion", "Obsidian", "Evernote", "Joplin", "Logseq", "Typora",
            "MiKTeX Console", "MiKTeX", "TeXworks", "TeXstudio", "TeX Live", "LyX", "Overleaf", "Adobe Acrobat", "Adobe Reader", "Foxit PDF", "SumatraPDF", "PDF-XChange", "Okular", "LibreOffice", "OnlyOffice", "WPS Office", "Zotero", "Mendeley", "EndNote",
            "Calibre", "Kindle", "Anki", "GoldenDict", "Todoist", "TickTick", "Trello", "Xmind", "Power BI Desktop", "SPSS", "Grammarly", "GeoGebra", "Duolingo", "Quizlet", "Whiteboard", "Microsoft Journal", "دفترچه", "تقویم", "یادداشت",
        ],
    ),
    (
        Net,
        &[
            "Google Chrome", "x:chrome.exe", "Microsoft Edge", "x:msedge.exe", "Firefox", "Mozilla Firefox", "x:firefox.exe", "Opera", "Brave", "x:brave.exe", "Vivaldi", "Tor Browser", "Chromium", "Arc", "Zen Browser", "Comet", "Internet Explorer",
            "Telegram", "Telegram Desktop", "i:Telegram.TelegramDesktop", "Telegram Web", "Unigram", "AyuGram", "Bale", "Bale Web", "بله", "Eitaa", "Eitaa Web", "ایتا", "Rubika", "روبیکا", "Soroush", "سروش", "iGap", "WhatsApp", "i:5319275A.WhatsAppDesktop", "Discord", "Slack",
            "Signal", "Skype", "Zoom", "Microsoft Teams", "i:MSTeams", "Outlook", "i:Microsoft.OutlookForWindows", "i:Microsoft.Office.OUTLOOK", "Thunderbird", "=Mail", "i:microsoft.windowscommunicationsapps", "=People", "Phone Link", "i:Microsoft.YourPhone",
            "Internet Download Manager", "x:idman.exe", "IDM", "Grabber", "Free Download Manager", "x:fdm.exe", "JDownloader", "Motrix", "qBittorrent", "uTorrent", "BitTorrent", "FileZilla", "WinSCP", "AnyDesk", "TeamViewer", "RustDesk", "Quick Assist",
            "i:MicrosoftCorporationII.QuickAssist", "Remote Desktop Connection", "i:Microsoft.Windows.RemoteDesktop", sys!("mstsc.exe"), "Windows App", "Windscribe", "x:windscribe.exe", "v2rayN", "Hiddify", "NekoRay", "Clash Verge", "Psiphon", "OpenVPN",
            "WireGuard", "Cloudflare WARP", "Proton VPN", "NordVPN", "ExpressVPN", "Tailscale", "LocalSend", "Instagram", "X", "LinkedIn", "Facebook",
        ],
    ),
    (
        Media,
        &[
            "PotPlayer", "x:potplayermini64.exe", "x:potplayermini.exe", "VLC media player", "x:vlc.exe", "KMPlayer", "GOM Player", "MPC-HC", "mpv", "RPlayer", "=Media Player", "i:Microsoft.ZuneMusic", "Windows Media Player", "Windows Media Player Legacy",
            "i:Microsoft.Windows.MediaPlayer32", "Movies & TV", "Films & TV", "i:Microsoft.ZuneVideo", "Microsoft Clipchamp", "Clipchamp", "i:Clipchamp.Clipchamp", "=Camera", "i:Microsoft.WindowsCamera", "=Photos", "i:Microsoft.Windows.Photos", "=Paint", "i:Microsoft.Paint",
            "Paint 3D", "i:Microsoft.MSPaint", "Paint.NET", "Snipping Tool", "i:Microsoft.ScreenSketch", "ShareX", "Greenshot", "Lightshot", "Squish", "Open Design", "Adobe Photoshop", "Adobe Premiere Pro", "Adobe After Effects", "Adobe Illustrator", "Adobe Lightroom",
            "Adobe Creative Cloud", "DaVinci Resolve", "CapCut", "Filmora", "Wondershare Filmora", "Camtasia", "OBS Studio", "x:obs64.exe", "HandBrake", "Shotcut", "Kdenlive", "GIMP", "Krita", "Inkscape", "Blender", "Figma", "Canva", "IrfanView", "ImageGlass",
            "FastStone Image Viewer", "HEIF Image Extensions", "3D Viewer", "YouTube", "Netflix", "Aparat", "Filimo", "Namava",
        ],
    ),
    (
        Sound,
        &[
            "Voicemeeter", "Voicemeeter Banana", "Voicemeeter Potato", "Voicemeeter x64", "x:voicemeeter.exe", "15 Bands Graphic EQ", "8x8 Output Matrix", "Macro Buttons", "VBAN-2-MIDI", "VBAN", "VM Streamer View", "Dolby Access", "i:DolbyLaboratories.DolbyAccess", "Dolby Atmos",
            "Sound Recorder", "Voice Recorder", "i:Microsoft.WindowsSoundRecorder", "Spotify", "x:spotify.exe", "iTunes", "Apple Music", "YouTube Music", "SoundCloud", "Deezer", "TIDAL", "foobar2000", "AIMP", "MusicBee", "Winamp", "Audacity", "Adobe Audition", "FL Studio",
            "Ableton Live", "REAPER", "Cubase", "LMMS", "Equalizer APO", "FxSound", "EarTrumpet", "SteelSeries Sonar", "Shazam",
        ],
    ),
    (
        Game,
        &[
            "Steam", "x:steam.exe", "Epic Games Launcher", "=Xbox", "i:Microsoft.GamingApp", "i:Microsoft.XboxApp", "Game Bar", "Xbox Game Bar", "i:Microsoft.XboxGamingOverlay", "Solitaire & Casual Games", "i:Microsoft.MicrosoftSolitaireCollection", "Armoury Crate",
            "i:B9ECED6F.ArmouryCrate", "Gears of War", "قهرمانان", "EA app", "=EA", "Ubisoft Connect", "Battle.net", "GOG GALAXY", "Riot Client", "VALORANT", "League of Legends", "Minecraft", "Minecraft Launcher", "Roblox", "Rockstar Games Launcher", "Playnite",
            "GeForce NOW", "BlueStacks", "Razer Cortex", "RetroArch",
        ],
    ),
    (
        Tool,
        &[
            "=File Explorer", "i:Microsoft.Windows.Explorer", "Rust File Explorer", "Everything", "x:everything.exe", "WinRAR", "Console RAR manual", "7-Zip", "7-Zip File Manager", "Bandizip", "PeaZip", "Total Commander", "Directory Opus", "=Clock",
            "i:Microsoft.WindowsAlarms", "=Weather", "i:Microsoft.BingWeather", "=News", "i:Microsoft.BingNews", "=Maps", "i:Microsoft.WindowsMaps", "Microsoft Store", "i:Microsoft.WindowsStore", "=Get Help", "i:Microsoft.GetHelp", "=Get Started", "=Tips",
            "i:Microsoft.Getstarted", "Feedback Hub", "i:Microsoft.WindowsFeedbackHub", "OneDrive", "Google Drive", "Dropbox", "MEGAsync", "PowerToys", "AutoHotkey", "Ditto", "ChatGPT", "Claude", "Gemini", "Copilot", "Microsoft Copilot", "Perplexity", "TreeSize", "WizTree",
        ],
    ),
    (
        System,
        &[
            "=Settings", "i:windows.immersivecontrolpanel", "=Control Panel", "i:Microsoft.Windows.ControlPanel", "Task Manager", sys!("taskmgr.exe"), "Rust Task Manager", "=Run", "i:Microsoft.Windows.Shell.RunDialog", "Windows Tools", "i:Microsoft.Windows.AdministrativeTools",
            "Computer Management", sys!("compmgmt.msc"), "Component Services", sys!("comexp.msc"), "Event Viewer", sys!("eventvwr"), "Services", sys!("services.msc"), "Task Scheduler", sys!("taskschd.msc"), "Performance Monitor", sys!("perfmon"), "Resource Monitor",
            "Registry Editor", "x:regedit.exe", "Local Security Policy", sys!("secpol.msc"), "Print Management", sys!("printmanagement.msc"), "iSCSI Initiator", sys!("iscsicpl.exe"), "System Configuration", sys!("msconfig.exe"), "System Information", sys!("msinfo32.exe"),
            "Disk Cleanup", sys!("cleanmgr.exe"), "Defragment and Optimize Drives", sys!("dfrgui.exe"), "Recovery Drive", sys!("recoverydrive.exe"), "Windows Memory Diagnostic", sys!("mdsched.exe"), "Windows Defender Firewall with Advanced Security", sys!("wf.msc"),
            "Windows Security", "i:Microsoft.SecHealthUI", "Windows Backup", "Steps Recorder", sys!("psr.exe"), "Live captions", sys!("livecaptions.exe"), "Magnifier", sys!("magnify.exe"), "Narrator", sys!("narrator.exe"), "On-Screen Keyboard", sys!("osk.exe"), "Voice access",
            sys!("voiceaccess.exe"), "Windows Speech Recognition", "Power Automate", "i:Microsoft.PowerAutomateDesktop", "AMD Software", "i:AdvancedMicroDevicesInc-2.AMDRadeonSoftware", "NVIDIA App", "NVIDIA Control Panel", "i:NVIDIACorp.NVIDIAControlPanel", "GeForce Experience",
            "Intel Graphics", "Intel Driver", "MyASUS", "i:B9ECED6F.ASUSPCAssistant", "Lenovo Vantage", "Dell SupportAssist", "HP Support Assistant", "Device Manager", "Disk Management", "CPU-Z", "GPU-Z", "HWiNFO", "MSI Afterburner", "CrystalDiskInfo", "Rufus", "CCleaner",
        ],
    ),
];

/// The category of an app the tables know.
pub fn cat(app: &App) -> Option<Cat> {
    let (id, path) = (app.id.as_str(), app.path.as_str());
    let own = KNOWN.iter().find(|(_, keys)| keys.iter().any(|k| catalog::key_matches(k, &app.name, id, path))).map(|(c, _)| *c);
    own.or_else(|| {
        Some(match catalog::topic(app)? {
            catalog::PROGRAMMING => Dev,
            catalog::OFFICE | catalog::NOTES => Work,
            catalog::BROWSERS | catalog::CHAT | catalog::VPN => Net,
            catalog::DESIGN | catalog::MEDIA => Media,
            // a program in a games folder is found by the next step, which looks closer
            catalog::GAMES => Game,
            catalog::SYSTEM => System,
            _ => Tool,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, id: &str, path: &str) -> Option<Cat> {
        cat(&App { name: name.into(), id: id.into(), path: path.into(), ..Default::default() })
    }

    #[test]
    fn about_three_hundred_entries_and_no_key_twice() {
        let mut keys: Vec<String> = KNOWN.iter().flat_map(|(_, k)| k.iter().map(|x| x.to_lowercase())).collect();
        assert!(keys.len() >= 300, "{}", keys.len());
        keys.sort();
        let twice: Vec<&[String]> = keys.windows(2).filter(|w| w[0] == w[1]).collect();
        assert!(twice.is_empty(), "{twice:?}");
    }

    #[test]
    fn found_by_name_program_or_id() {
        assert_eq!(c("Rechner", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", ""), Some(Work));
        assert_eq!(c("Dienste", r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\services.msc", r"C:\Windows\system32\services.msc"), Some(System));
        assert_eq!(c("Visual Studio Code - Insiders", "x", ""), Some(Dev));
        assert_eq!(c("Developer Command Prompt for VS 2022", "x", r"C:\Windows\System32\cmd.exe"), Some(Dev));
        assert_eq!(c("Virtual IO Control Panel", "x", ""), Some(Sound));
        assert_eq!(c("Control Panel", "x", ""), Some(System));
        assert_eq!(c("Voicemeeter Banana x64", "x", ""), Some(Sound));
        assert_eq!(c("Spotify", "x", ""), Some(Sound));
        // only the bigger catalogue knows it
        assert_eq!(c("Zettlr", "x", ""), Some(Work));
        assert_eq!(c("An unheard of thing", "x", ""), None);
        // "X" and "Go" are whole names only
        assert_eq!(c("XnConvert", "x", ""), None);
        assert_eq!(c("Golf Club", "x", ""), None);
    }
}
