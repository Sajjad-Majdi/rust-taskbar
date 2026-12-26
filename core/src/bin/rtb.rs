//! rtb.exe: Rust Taskbar CLI. Probes print JSON; nothing that changes the PC runs without an explicit flag.
use rtbcore::*;
use serde_json::{Value, json};

const HELP: &str = r#"rtb - Rust Taskbar command line (JSON output)

Global: --data DIR   use DIR as the data folder (tests use their own)

Taskbar
  start-checked [--dir D] [--timeout 20] [--run-name N] -- BAR ARGS
                                                start the bar after an update; the old files come back when it
                                                does not come up in time (the setup runs this)
  quit                                          ask the running bar to quit cleanly (taskbar comes back)
  restore-taskbar [--fake CLASS] [--dry-run]   bring the Windows taskbar back (always safe; no-op when shown)
  taskbar status [--fake CLASS]                 taskbar windows, state file, work areas
  taskbar hold --fake CLASS [--no-guard] [--poll-ms N]
  taskbar hold --real-taskbar                   hide the REAL taskbar until closed (the bar app does this)
Monitors
  monitors                                      monitors, work areas, DPI, bar rectangles
  fullscreen                                    is the foreground window full screen, on which monitor
Windows
  windows [--watch SECONDS]                     app windows (taskbar rules); --watch prints live changes
  groups                                        windows grouped by app (AUMID / exe)
  icon (--hwnd H | --app ID | --file PATH) [--size N] --out FILE.png
Search helpers
  layout-fix TEXT                               the text as typed on the other layout (FA <-> EN)
  calc EXPR                                     calculator answer
  clock                                         12-hour time, Persian and Gregorian dates
Search
  apps                                          installed apps (shell:AppsFolder)
  app-topics                                    the Start page's default topic folders for the installed apps
  search TEXT [--no-files]                      the bar's search: apps, windows, settings, calculator, files
  files TEXT [--max N]                          files through Everything
  launch APP_ID [--apply]                       start an app (dry run unless --apply)
  settings-pages TEXT                           Windows settings pages, tools and switches for TEXT
AI search (the user's own sign-in to DeepSeek or Le Chat; the Gemini key of AI wallpapers is the last fallback)
  ai-status                                     who is signed in, what is ready
  ai-login deepseek|mistral                     the sign-in window (WebView2, the site's own page)
  ai-login selftest                             the sign-in window's plumbing on a local page (use with --data DIR)
  ai-logout deepseek|mistral                    forget the kept session and the window's cookies
  ai-test deepseek|mistral|gemini|any [TEXT]    one question (default: a tiny check) through the app's own code;
                                                --profile DIR: Le Chat with another WebView2 profile folder (a copy)
  ai-web mistral [--profile DIR] [--url URL]    the hidden page that runs Le Chat's calls (used by AI search itself)
  ai-ask TEXT                                   AI search: queries, Everything, then the AI's picks
Settings (read; every change is a dry run unless --apply)
  settings                                      everything the status island and quick panel show
  set dark on|off | volume N | mute on|off | output NAME | brightness N | wifi on|off | bluetooth on|off
      proxy on|off | vpn v2rayn|windscribe on|off | plan NAME | resolution WxH | wallpaper FILE
      keyboard next | power lock|sleep|restart|shutdown|signout | open ms-settings:PAGE      [--apply]
  wifi-networks                                 visible Wi-Fi networks
Media
  media                                         the track playing now and all sessions
  media play_pause|play|pause|next|previous [--apply]
Live activities (other programs report progress to the bar)
  progress NAME VALUE [--detail TEXT]           VALUE: 0.3, 30%, 3/10
  done NAME [--detail TEXT]  |  fail NAME [--error TEXT] [--log FILE]  |  dismiss NAME  |  activities
  progress-server [--seconds N]                 serve the pipe without the bar (tests)
Meter
  meter [--gpu] [--seconds N]                   net down/up, CPU, RAM, GPU
"#;

fn print(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn fail(e: impl std::fmt::Display) -> ! {
    print(&json!({"error": e.to_string()}));
    std::process::exit(1);
}

struct Args {
    pos: Vec<String>,
    all: Vec<String>,
}

impl Args {
    fn flag(&self, k: &str) -> bool {
        self.all.iter().any(|a| a == k)
    }
    fn val(&self, k: &str) -> Option<String> {
        self.all.iter().position(|a| a == k).and_then(|i| self.all.get(i + 1)).cloned()
    }
}

/// Options that take a value; their values are not positional arguments.
const VALUED: &[&str] = &["--profile", "--url", "--data", "--desktop", "--watch", "--file", "--fake", "--poll-ms", "--seconds", "--size", "--out", "--hwnd", "--app", "--max", "--pipe", "--detail", "--log", "--error", "--run-name", "--dir", "--timeout"];

fn parse() -> Args {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let mut pos = vec![];
    let mut i = 0;
    while i < all.len() {
        // (what follows "--" belongs to another program: start-checked passes it to the bar)
        if all[i] == "--" {
            break;
        }
        if VALUED.contains(&all[i].as_str()) {
            i += 2;
            continue;
        }
        if !all[i].starts_with("--") {
            pos.push(all[i].clone());
        }
        i += 1;
    }
    Args { pos, all }
}

fn target(a: &Args) -> taskbar::Target {
    match a.val("--fake") {
        Some(c) => taskbar::Target::fake(&c).unwrap_or_else(|e| fail(e)),
        None => taskbar::Target::Real,
    }
}

fn main() {
    let a = parse();
    if let Some(d) = a.val("--data") {
        unsafe { std::env::set_var("RTB_DATA_DIR", d) };
    }
    util::dpi_aware();
    let p: Vec<&str> = a.pos.iter().map(|s| s.as_str()).collect();
    match p.as_slice() {
        ["restore-taskbar"] => {
            let t = target(&a);
            match taskbar::restore(&t, a.flag("--dry-run")) {
                Ok(v) => print(&v),
                Err(e) => fail(e),
            }
        }
        ["windows-of", name] => {
            // top-level windows of processes named NAME on this desktop (tests of the bar's own windows)
            use windows::Win32::Foundation::*;
            use windows::Win32::UI::WindowsAndMessaging::*;
            unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows::core::BOOL {
                let v = unsafe { &mut *(lp.0 as *mut Vec<HWND>) };
                v.push(h);
                windows::core::BOOL(1)
            }
            let mut hs: Vec<HWND> = vec![];
            unsafe {
                let _ = EnumWindows(Some(cb), LPARAM(&mut hs as *mut _ as isize));
            }
            let mut out = vec![];
            for h in hs {
                let mut pid = 0u32;
                unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                let exe = util::process_path(pid);
                if !exe.to_lowercase().ends_with(&name.to_lowercase()) {
                    continue;
                }
                let mut r = RECT::default();
                unsafe {
                    let _ = GetWindowRect(h, &mut r);
                }
                out.push(json!({"class": util::class_name(h), "visible": unsafe { IsWindowVisible(h).as_bool() }, "rect": [r.left, r.top, r.right, r.bottom]}));
            }
            match a.val("--out") {
                Some(f) => {
                    let _ = std::fs::write(f, serde_json::to_string_pretty(&json!(out)).unwrap_or_default());
                }
                None => print(&json!(out)),
            }
        }
        ["occasions"] => {
            // time.ir's occasions: --refresh fetches the page again; prints today's month from the cache
            let refreshed = if a.flag("--refresh") { Some(timeir::refresh()) } else { None };
            let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let (jy, jm, _) = datetime::to_jalali(t.wYear as i64, t.wMonth as i64, t.wDay as i64).unwrap_or((0, 1, 1));
            let list: Vec<Value> = timeir::month(jy, jm).unwrap_or_default().iter().map(|e| json!({"day": e.jd, "title": e.title, "holiday": e.holiday})).collect();
            print(&json!({"refresh": refreshed.map(|r| match r { Ok(n) => json!({"events": n}), Err(e) => json!({"error": e}) }), "month": format!("{jy}-{jm:02}"), "events": list}));
        }
        ["quit"] => {
            // ask a running bar to quit cleanly (it restores the Windows taskbar on the way out); only the bar of this
            // run name (default the real one): the test setup passes --run-name RustTaskbarTest and never reaches
            // the real bar
            use windows::Win32::UI::WindowsAndMessaging::*;
            let name = a.val("--run-name").unwrap_or_else(|| onoff::DEFAULT_RUN_NAME.to_string());
            match onoff::find_bar(&name) {
                Some(h) => {
                    let _ = unsafe { PostMessageW(Some(h), WM_APP + 20, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0)) };
                    // --wait: until the bar is gone (it restores the taskbar first), at most 15 s (installer, uninstaller)
                    if a.flag("--wait") {
                        let t0 = std::time::Instant::now();
                        let gone = loop {
                            if onoff::find_bar(&name) != Some(h) {
                                break true;
                            }
                            if t0.elapsed().as_secs() >= 15 {
                                break false;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        };
                        print(&json!({"quit": if gone { "done" } else { "timeout" }, "ms": t0.elapsed().as_millis() as u64}));
                    } else {
                        print(&json!({"quit": "sent"}));
                    }
                }
                _ => print(&json!({"quit": "no bar running"})),
            }
        }
        ["start-checked"] => {
            // the setup, after it put a new version in place: the new bar must come up within --timeout seconds
            // (20), else the files it replaced (NAME.prev) come back and the old bar starts. The bar's own
            // arguments follow "--"
            let dir = a.val("--dir").map(std::path::PathBuf::from).or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))).unwrap_or_default();
            let rest: Vec<String> = a.all.iter().skip_while(|x| *x != "--").skip(1).cloned().collect();
            let name = a.val("--run-name").unwrap_or_else(|| onoff::DEFAULT_RUN_NAME.to_string());
            let secs = a.val("--timeout").and_then(|s| s.parse().ok()).unwrap_or(20u64);
            let t = match rest.iter().position(|x| x == "--fake-taskbar").and_then(|i| rest.get(i + 1)) {
                Some(c) => taskbar::Target::fake(c).unwrap_or_else(|e| fail(e)),
                None => taskbar::Target::Real,
            };
            match update::start_checked(&dir, &rest, &name, std::time::Duration::from_secs(secs), &t) {
                Ok(v) => print(&v),
                Err(e) => fail(e),
            }
        }
        ["autostart", "off"] => {
            // the uninstaller: the sign-in task and the Run value of this run name go
            let name = a.val("--run-name").unwrap_or_else(|| onoff::DEFAULT_RUN_NAME.to_string());
            match onoff::set_autostart(&name, None) {
                Ok(()) => print(&json!({"autostart": "off"})),
                Err(e) => fail(e),
            }
        }
        ["taskbar", "status"] => print(&taskbar::status(&target(&a))),
        ["taskbar", "hold"] => {
            let t = target(&a);
            if t.is_real() {
                if !a.flag("--real-taskbar") {
                    fail("hold needs --fake CLASS, or --real-taskbar to hide the real Windows taskbar");
                }
                taskbar::allow_real(true);
            }
            let poll = a.val("--poll-ms").and_then(|s| s.parse().ok()).unwrap_or(1500);
            if let Err(e) = taskbar::hold(taskbar::HoldOpts { target: t, guard: !a.flag("--no-guard"), poll_ms: poll }) {
                fail(e);
            }
        }
        ["windows"] => cmd_windows(&a),
        // does Windows ask our shell hook where a window minimizes to (off-screen probe, nothing shows)
        ["minrect-probe"] => match rtbcore::winlist::probe_minrect() {
            Ok(v) => print(&v),
            Err(e) => print(&json!({"error": e})),
        },
        ["groups"] => {
            let ws = winlist::snapshot();
            let g: Vec<Value> = winlist::groups(&ws)
                .iter()
                .map(|(k, v)| json!({"group": k, "count": v.len(), "titles": v.iter().map(|w| w.title.clone()).collect::<Vec<_>>()}))
                .collect();
            print(&json!(g));
        }
        ["icon"] => cmd_icon(&a),
        ["layout-fix", rest @ ..] => {
            let t = rest.join(" ");
            print(&json!({"typed": t, "other_layout": layout::convert(&t), "table": layout::convert_table(&t), "installed": {"persian": layout::installed().0.is_some(), "english": layout::installed().1.is_some()}}));
        }
        ["calc", rest @ ..] => {
            let t = rest.join(" ");
            match calc::eval(&t) {
                Some(x) => print(&json!({"expr": x.expr, "value": x.value, "text": x.text})),
                None => print(&json!({"expr": t, "value": null})),
            }
        }
        ["clock"] => print(&datetime::now().json()),
        // makes the picture only (Pictures\AI wallpapers); never sets it. Without --apply: what would be asked
        ["ai-wallpaper", rest @ ..] => {
            let (w, h) = a.val("--size").and_then(|s| s.split_once('x').map(|(x, y)| (x.parse().unwrap_or(1920), y.parse().unwrap_or(1080)))).unwrap_or((1920, 1080));
            let _c = rtbcore::util::Com::init();
            let t0 = std::time::Instant::now();
            match rtbcore::aiwall::generate(&rest.join(" "), w, h, !a.flag("--apply")) {
                Ok(p) => print(&json!({"result": p, "seconds": t0.elapsed().as_secs_f64(), "maker": if rtbcore::aiwall::use_gemini() { "gemini" } else { "free" }})),
                Err(e) => fail(e),
            }
        }
        ["fullscreen"] => print(&fullscreen::probe()),
        ["settings-pages", rest @ ..] => print(&json!(setcat::search(&rest.join(" "), 12).iter().map(|h| h.json()).collect::<Vec<_>>())),
        ["ai-status"] => print(&aiweb::status()),
        ["ai-login", "selftest"] => {
            let dir = util::data_dir().join("ai-login-selftest");
            let _ = std::fs::create_dir_all(&dir);
            let r = ailogin::run(None, Some(dir.clone())).unwrap_or_else(|e| json!({"error": e}));
            // a hidden-desktop run has no console to read: the answer goes to a file too
            let _ = std::fs::write(util::data_dir().join("ai-login-selftest.json"), r.to_string());
            print(&r);
        }
        ["ai-login", who] => {
            let p = aiweb::Provider::parse(who).unwrap_or_else(|| fail("deepseek or mistral"));
            match ailogin::run(Some(p), None) {
                Ok(v) => print(&v),
                Err(e) => fail(e),
            }
        }
        ["ai-logout", who] => {
            let p = aiweb::Provider::parse(who).unwrap_or_else(|| fail("deepseek or mistral"));
            match ailogin::forget(p) {
                Ok(()) => print(&json!({"signed_out": p.id()})),
                Err(e) => fail(e),
            }
        }
        ["ai-web", who] => {
            let p = aiweb::Provider::parse(who).unwrap_or_else(|| fail("mistral"));
            let profile = a.val("--profile").map(std::path::PathBuf::from).unwrap_or_else(|| ailogin::profile_dir(p));
            let url = a.val("--url").unwrap_or_else(|| p.home_url().to_string());
            if let Err(e) = rtbcore::aibrowser::serve(&profile, &url, &[]) {
                print(&json!({"error": e}));
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        ["ai-test", who, rest @ ..] => {
            let t0 = std::time::Instant::now();
            let text = rest.join(" ");
            let ask = if text.trim().is_empty() { "Reply only with JSON {\"ok\": true}." } else { text.as_str() };
            let r = match *who {
                "deepseek" => aiweb::session(aiweb::Provider::DeepSeek).ok_or("DeepSeek: not signed in".to_string()).and_then(|t| deepseek::complete(&t, ask)).map(|t| (t, "DeepSeek")),
                "mistral" => {
                    let profile = a.val("--profile").map(std::path::PathBuf::from);
                    rtbcore::mistral::complete_in(profile.as_deref(), ask, rtbcore::mistral::TIMEOUT, &|| false).map(|t| (t, "Mistral"))
                }
                _ => aiweb::complete("You check a connection.", ask),
            };
            match r {
                Ok((t, by)) => print(&json!({"ok": true, "by": by, "answer": t, "seconds": t0.elapsed().as_secs_f64()})),
                Err(e) => fail(e),
            }
        }
        ["ai-ask", rest @ ..] => {
            let _c = util::Com::init();
            let t0 = std::time::Instant::now();
            let apps = apps::list().unwrap_or_default();
            match aisearch::ask(&rest.join(" "), &apps) {
                Ok(a) => print(&json!({"by": a.by, "note": a.note, "hits": a.hits.iter().map(|h| h.json()).collect::<Vec<_>>(), "seconds": t0.elapsed().as_secs_f64()})),
                Err(e) => fail(e),
            }
        }
        ["run-hidden", secs, ..] => {
            // everything after SECS, options included, is the command line
            let i = a.all.iter().position(|x| x == "run-hidden").unwrap_or(0);
            let cmd: Vec<&str> = a.all[(i + 2).min(a.all.len())..].iter().map(|s| s.as_str()).collect();
            // start a program on a new hidden desktop (nothing shows on the screen), wait up to SECS, report
            use windows::Win32::System::Threading::*;
            let secs: u32 = secs.parse().unwrap_or(30);
            // --desktop NAME (given before run-hidden) reuses one hidden desktop for several runs
            let dname = a.all[..i].iter().position(|x| x == "--desktop").and_then(|k| a.all.get(k + 1).cloned()).unwrap_or_else(|| format!("rtb_run_{}", std::process::id()));
            let desk = testdesk::HiddenDesktop::create(&dname).unwrap_or_else(|e| fail(e));
            let line = cmd.iter().map(|x| if x.contains(' ') { format!("\"{x}\"") } else { x.to_string() }).collect::<Vec<_>>().join(" ");
            let (h, pid) = desk.spawn(&line).unwrap_or_else(|e| fail(e));
            let t0 = std::time::Instant::now();
            let done = unsafe { WaitForSingleObject(h, secs * 1000) } == windows::Win32::Foundation::WAIT_OBJECT_0;
            let mut code = 0u32;
            unsafe {
                if !done {
                    let _ = TerminateProcess(h, 1);
                }
                let _ = GetExitCodeProcess(h, &mut code);
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
            print(&json!({"desktop": desk.name, "pid": pid, "exit_code": code, "finished": done, "ms": t0.elapsed().as_millis() as u64}));
        }
        ["apps"] => {
            let _c = util::Com::init();
            let t0 = std::time::Instant::now();
            match apps::list() {
                Ok(v) => print(&json!({"ms": t0.elapsed().as_secs_f64() * 1000.0, "count": v.len(), "apps": v.iter().map(|a| a.json()).collect::<Vec<_>>()})),
                Err(e) => fail(e),
            }
        }
        ["app-topics"] => {
            let _c = util::Com::init();
            match apps::list() {
                Ok(v) => {
                    let name = |id: &str| v.iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_default();
                    // the Start page of a new profile: the groups, their topic folders (size) and apps
                    use rtbcore::catalog as cat;
                    let g = cat::group(&v);
                    let size = |s: u8| ["small", "medium", "large"][s.min(2) as usize];
                    let groups: Vec<_> = cat::GROUPS
                        .iter()
                        .filter_map(|(gn, topics)| {
                            let folders: Vec<_> = g.iter().filter(|(f, _)| topics.contains(f)).map(|(f, ids)| json!({"folder": f, "size": size(cat::default_size(f, ids.len())), "apps": ids.iter().map(|i| name(i)).collect::<Vec<_>>()})).collect();
                            (!folders.is_empty()).then(|| json!({"group": gn, "folders": folders}))
                        })
                        .collect();
                    print(&json!({"groups": groups}))
                }
                Err(e) => fail(e),
            }
        }
        ["search", rest @ ..] => {
            let _c = util::Com::init();
            let q = rest.join(" ");
            let t0 = std::time::Instant::now();
            let apps = apps::list().unwrap_or_default();
            let t1 = std::time::Instant::now();
            let wins = winlist::snapshot();
            let r = search::run(&q, &apps, &wins, !a.flag("--no-files"));
            let mut v = r.json();
            v["ms"] = json!({"load_apps": (t1 - t0).as_secs_f64() * 1000.0, "search": t1.elapsed().as_secs_f64() * 1000.0});
            print(&v);
        }
        ["files", rest @ ..] => {
            let q = rest.join(" ");
            let max = a.val("--max").and_then(|s| s.parse().ok()).unwrap_or(20);
            let t0 = std::time::Instant::now();
            match search::search_files(&q, max) {
                Ok((total, hits)) => print(&json!({"ms": t0.elapsed().as_secs_f64() * 1000.0, "total": total, "files": hits.iter().map(|h| h.json()).collect::<Vec<_>>()})),
                Err(e) => fail(e),
            }
        }
        ["ev-raw", q, max, req, sort, mp, rest @ ..] => {
            // relay for a caller on another desktop: hex UTF-16 query in, raw reply bytes out
            use std::io::Write;
            let units: Vec<u16> = (0..q.len() / 4).filter_map(|i| u16::from_str_radix(&q[i * 4..i * 4 + 4], 16).ok()).collect();
            let qs = String::from_utf16_lossy(&units);
            let n = |s: &str| s.parse::<u32>().unwrap_or(0);
            if let Ok(b) = evipc::query_raw(&qs, rest.first().map(|s| n(s)).unwrap_or(0), n(max), n(req), n(sort), *mp == "1", std::time::Duration::from_secs(3)) {
                let _ = std::io::stdout().write_all(&b);
            }
        }
        ["launch", id] => match apps::launch(id, !a.flag("--apply")) {
            Ok(s) => print(&json!({"result": s})),
            Err(e) => fail(e),
        },
        ["settings"] => {
            let _c = util::Com::init();
            print(&settings::probe());
        }
        ["wifi-networks"] => print(&json!(settings::wifi_networks().iter().map(|(s, q, sec, c)| json!({"ssid": s, "signal": q, "secured": sec, "connected": c})).collect::<Vec<_>>())),
        ["set", what, rest @ ..] => {
            let _c = util::Com::init();
            let mode = settings::Mode::from_flag(a.flag("--apply"));
            let arg = rest.first().copied().unwrap_or("");
            let on = matches!(arg, "on" | "1" | "true" | "yes");
            let num = || arg.trim_end_matches('%').parse::<u32>().unwrap_or_else(|_| fail("a number is needed"));
            let r = match *what {
                "dark" => settings::set_dark_mode(on, mode),
                "volume" => audio::set_volume(num(), mode),
                "mute" => audio::set_mute(on, mode),
                "output" => audio::set_default_output(&rest.join(" "), mode),
                "brightness" => settings::set_brightness(num(), mode),
                "wifi" | "bluetooth" => settings::set_radio(what, on, mode),
                "proxy" => settings::set_proxy(on, rest.get(1).copied(), mode),
                // Windscribe switches only on the user's own click in the bar (hub rule: never from a tool)
                "vpn" if arg == "windscribe" => settings::set_vpn(arg, matches!(rest.get(1).copied(), Some("on")), settings::Mode::DryRun),
                "vpn" => settings::set_vpn(arg, matches!(rest.get(1).copied(), Some("on")), mode),
                "plan" => settings::set_power_plan(&rest.join(" "), mode),
                "resolution" => {
                    let (w, h) = arg.split_once(['x', 'X', '*']).unwrap_or_else(|| fail("WxH"));
                    let dev = monitors::list().into_iter().next().map(|m| m.device).unwrap_or_default();
                    settings::set_resolution(&dev, w.parse().unwrap_or(0), h.parse().unwrap_or(0), mode)
                }
                "wallpaper" => settings::set_wallpaper(&rest.join(" "), mode),
                "keyboard" => settings::next_keyboard_language(mode),
                "power" => settings::power_action(arg, mode),
                "open" => settings::open_uri(arg, mode),
                _ => Err(format!("unknown setting {what}")),
            };
            match r {
                Ok(v) => print(&v),
                Err(e) => fail(e),
            }
        }
        ["media"] => {
            let _c = util::Com::init();
            let cur = media::current();
            let all = media::all();
            print(&json!({
                "current": cur.as_ref().map(|t| t.as_ref().map(|t| t.json())).unwrap_or_else(|e| Some(json!({"error": e}))),
                "sessions": all.map(|v| v.iter().map(|t| t.json()).collect::<Vec<_>>()).unwrap_or_default(),
            }));
        }
        ["media", cmd] => {
            let _c = util::Com::init();
            match media::command(cmd, settings::Mode::from_flag(a.flag("--apply"))) {
                Ok(v) => print(&v),
                Err(e) => fail(e),
            }
        }
        ["progress", name, value] => send_activity(json!({"cmd": "progress", "name": name, "value": value, "detail": a.val("--detail")})),
        ["done", name] => send_activity(json!({"cmd": "done", "name": name, "detail": a.val("--detail")})),
        ["fail", name] => send_activity(json!({"cmd": "fail", "name": name, "error": a.val("--error").unwrap_or_default(), "log": a.val("--log").unwrap_or_default()})),
        ["dismiss", name] => send_activity(json!({"cmd": "dismiss", "name": name})),
        ["activities"] => send_activity(json!({"cmd": "list"})),
        ["progress-server"] => {
            use std::sync::{Arc, Mutex, atomic::AtomicBool};
            let secs: u64 = a.val("--seconds").and_then(|s| s.parse().ok()).unwrap_or(30);
            let store = Arc::new(Mutex::new(progress::Activities::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let (s2, st2) = (store.clone(), stop.clone());
            let th = std::thread::spawn(move || progress::serve(s2, st2, || {}));
            std::thread::sleep(std::time::Duration::from_secs(secs));
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
            progress::wake();
            let _ = th.join();
            let s = store.lock().unwrap();
            print(&json!({"activities": s.sorted().iter().map(|a| a.json()).collect::<Vec<_>>()}));
        }
        ["meter"] => {
            let secs: u64 = a.val("--seconds").and_then(|s| s.parse().ok()).unwrap_or(1);
            let mut m = meter::Meter::new();
            m.refresh(a.flag("--gpu"));
            std::thread::sleep(std::time::Duration::from_secs(secs.max(1)));
            let t0 = std::time::Instant::now();
            let s = m.refresh(a.flag("--gpu")).clone();
            let mut v = s.json();
            v["sample_ms"] = json!(t0.elapsed().as_secs_f64() * 1000.0);
            print(&v);
        }
        ["monitors"] => print(&json!(monitors::list().iter().map(|m| m.json()).collect::<Vec<_>>())),
        [] | ["help"] => print!("{HELP}"),
        _ => {
            eprint!("{HELP}");
            fail(format!("unknown command: {}", p.join(" ")));
        }
    }
}

fn cmd_windows(a: &Args) {
    let secs: u64 = a.val("--seconds").or_else(|| a.val("--watch")).and_then(|s| s.parse().ok()).unwrap_or(0);
    if !a.flag("--watch") {
        let t0 = std::time::Instant::now();
        let ws = winlist::snapshot();
        print(&json!({"ms": t0.elapsed().as_secs_f64() * 1000.0, "count": ws.len(), "windows": ws.iter().map(|w| w.json()).collect::<Vec<_>>()}));
        return;
    }
    // live: one JSON line per change (passive event hooks; changes nothing)
    let t0 = std::time::Instant::now();
    if let Err(e) = winlist::start(move |c| println!("{}", json!({"t_ms": t0.elapsed().as_millis() as u64, "change": c.json()}))) {
        fail(e);
    }
    testdesk::pump_for(secs.max(1) * 1000);
    winlist::stop();
}

fn cmd_icon(a: &Args) {
    let size: u32 = a.val("--size").and_then(|s| s.parse().ok()).unwrap_or(32);
    let out = a.val("--out").unwrap_or_else(|| fail("--out FILE.png is needed"));
    let _com = util::Com::init();
    let img = if let Some(h) = a.val("--hwnd") {
        let h: isize = h.parse().unwrap_or_else(|_| fail("bad --hwnd"));
        let hw = windows::Win32::Foundation::HWND(h as *mut _);
        icons::window_icon(hw).and_then(|i| icons::hicon_to_image(i, size))
    } else if let Some(id) = a.val("--app") {
        icons::shell_icon(&format!("shell:AppsFolder\\{id}"), size)
    } else if let Some(p) = a.val("--file") {
        icons::file_icon(&p, size)
    } else {
        fail("--hwnd, --app or --file is needed")
    };
    let Some(img) = img else { fail("no icon") };
    // --light: as a light bar draws it (a plain white glyph turns dark)
    let img = if a.flag("--light") { img.for_light_bar() } else { img };
    match icons::save_png(&img, &out) {
        Ok(()) => print(&json!({"out": out, "w": img.w, "h": img.h, "opaque_pixels": img.opaque_pixels()})),
        Err(e) => fail(e),
    }
}

fn send_activity(msg: Value) {
    match progress::send(&msg) {
        Ok(v) => print(&v),
        Err(e) => fail(e),
    }
}
