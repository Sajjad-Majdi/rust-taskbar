//! RustTaskbar.exe: the bar (one per monitor), the Start menu and the quick panel.
//!
//! Version:  RustTaskbar.exe --version (prints "Rust Taskbar X.Y.Z" and exits)
//! Run:      RustTaskbar.exe [--real-taskbar | --fake-taskbar CLASS] [--win-key] [--data DIR]
//!           Without --real-taskbar the Windows taskbar is left alone (the bar then sits over it).
//!           [--settings]: open the Settings page (of the running bar, or alone when the bar is off; its on/off
//!           switch starts the bar with the other arguments). [--run-name NAME]: the autostart value (RustTaskbar).
//! Shots:    RustTaskbar.exe --shot out.png [--dark|--light] [--scale 1.5] [--size 1920x1080]
//!           [--panel quick|calendar|tray|settings] [--activity NAME=0.3]
//!           Draws offscreen: no window is made at all.
#![windows_subsystem = "windows"]
mod baropts;
mod barmore;
mod behind;
mod calpage;
mod field;
mod fill;
mod gfx;
mod kbnav;
mod live;
mod model;
mod overflow;
mod preview;
mod qextra;
mod qpages;
mod setpage;
mod shot;
mod showdesk;
mod signs;
mod startmenu;
mod theme;
mod trayui;
mod ui;
mod workspaces;

fn main() {
    if std::env::var("RTB_TRACE_START").is_ok() {
        let _ = std::fs::write(std::env::temp_dir().join("rtb-main-start.log"), format!("main reached, pid {}", std::process::id()));
    }
    let a: Vec<String> = std::env::args().skip(1).collect();
    let val = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let flag = |k: &str| a.iter().any(|x| x == k);
    // an update checks that the new exe starts at all before it lets the old one go (rtb start-checked)
    if flag("--version") {
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), "Rust Taskbar {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Some(d) = val("--data") {
        unsafe { std::env::set_var("RTB_DATA_DIR", d) };
    }
    rtbcore::util::dpi_aware();
    if std::env::var("RTB_TRACE_START").is_ok() {
        let _ = std::fs::write(std::env::temp_dir().join("rtb-main-dpi.log"), "dpi done");
    }
    if let Some(out) = val("--shot") {
        let (w, h) = val("--size").and_then(|s| s.split_once('x').map(|(a, b)| (a.parse().unwrap_or(1920), b.parse().unwrap_or(1080)))).unwrap_or((1920, 1080));
        let o = shot::ShotOpts {
            out: out.clone(),
            dark: if flag("--dark") { Some(true) } else if flag("--light") { Some(false) } else { None },
            scale: val("--scale").and_then(|s| s.parse().ok()).unwrap_or(1.0),
            w,
            h,
            panel: val("--panel").unwrap_or_default(),
            workspaces: val("--workspaces").map(|s| s.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_default(),
            ws_cur: val("--ws-cur").and_then(|s| s.parse().ok()).unwrap_or(0),
            sets: val("--set").map(|s| s.split(',').filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect()).unwrap_or_default(),
            activity: val("--activity").and_then(|s| s.split_once('=').map(|(n, v)| (n.to_string(), v.parse().unwrap_or(0.3)))),
        };
        let r = shot::run(&o);
        // windows subsystem: the result goes to a file next to the picture
        let _ = std::fs::write(format!("{out}.txt"), match &r {
            Ok(s) => format!("ok {s}"),
            Err(e) => format!("error {e}"),
        });
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    // pictures of the Start menu, on a hidden desktop only: --menu-shot DIR --steps "search;text=report;wait=900;shot=a"
    if let Some(dir) = val("--menu-shot") {
        let _com = rtbcore::util::Com::init();
        let r = gfx::Dev::new().map_err(|e| e.message()).and_then(|d| startmenu::shots::run(Box::leak(Box::new(d)), &dir, &val("--steps").unwrap_or_default(), !flag("--light"), val("--scale").and_then(|s| s.parse().ok()).unwrap_or(1.0)));
        if let Err(e) = &r {
            let _ = std::fs::write(format!("{dir}\\shots.log"), e);
        }
        std::process::exit(r.is_err() as i32);
    }
    let target = if flag("--real-taskbar") {
        rtbcore::taskbar::allow_real(true);
        Some(rtbcore::taskbar::Target::Real)
    } else {
        val("--fake-taskbar").and_then(|c| rtbcore::taskbar::Target::fake(&c).ok())
    };
    let quit_after = val("--quit-after").and_then(|s| s.parse::<u64>().ok());
    // Win alone opens the Start menu: a low-level keyboard hook, only when asked for
    let win_key = flag("--win-key");
    // --settings (the Start menu shortcut): the running bar opens its Settings page; with no bar running, only the
    // Settings page opens, and its on/off switch starts the bar with the other arguments given here
    let standalone = flag("--settings");
    let run_name = val("--run-name").unwrap_or_else(|| rtbcore::onoff::DEFAULT_RUN_NAME.to_string());
    if standalone {
        use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, PostMessageW};
        // only the bar of this run name (the test shortcut never opens the real bar's Settings)
        if let Some(h) = rtbcore::onoff::find_bar(&run_name) {
            unsafe {
                let _ = AllowSetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::ASFW_ANY);
                let _ = PostMessageW(Some(h), live::WM_RTB_SETTINGS, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
            }
            return;
        }
    }
    let launch_args: Vec<String> = a.iter().filter(|x| *x != "--settings").cloned().collect();
    let code = match live::run(target, quit_after, win_key, standalone, (launch_args, run_name)) {
        Ok(()) => 0,
        Err(e) => {
            rtbcore::taskbar::log(&format!("bar failed: {e}"));
            1
        }
    };
    // everything is saved and the taskbar restored: end now, without the DLL unload code (a stuck unload kept a
    // process alive, holding the one-copy lock, on 2026-11-28)
    unsafe {
        let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), code);
    }
}
