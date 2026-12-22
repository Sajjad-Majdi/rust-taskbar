//! VPN apps found on this PC beyond v2rayN and Windscribe (settings.rs keeps those two): OpenVPN GUI, WireGuard,
//! Cloudflare WARP, Proton VPN and NordVPN. Each one found gets its own Quick Settings tile (Sajjad 2026-11-29:
//! «فیلتر شکن‌های معروف ... پیداش کنه ... دکمه‌شو به همین پنل تنظیمات سریع اضافه بکنه»).
//!
//! Found = its program is installed (a known place). Connected = its tunnel adapter is up (read every few seconds,
//! so the tile follows the app itself). Switched through the app's own command line where it has one that needs no
//! administrator (OpenVPN GUI, WARP, NordVPN); the others open their app.
//!
//! SAFETY: every switch takes `Mode`; tests run DryRun only and never connect or disconnect anything.
use crate::settings::{Mode, Vpn};
use crate::util::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    /// openvpn-gui.exe --command connect <config> / disconnect_all
    OpenVpnGui,
    /// the app's own command line: (exe in the app's folder, connect args, disconnect args)
    Cli(&'static str, &'static [&'static str], &'static [&'static str]),
    /// no switch without administrator rights: the tile opens the app
    OpenApp,
}

pub struct Kind {
    pub id: &'static str,
    /// its Quick Settings tile name
    pub name: &'static str,
    /// where its program is (first found wins); %PF% = Program Files, %PF86% = Program Files (x86), %LA% = LocalAppData
    pub exes: &'static [&'static str],
    /// processes that run while it is connected (lower case; empty = the adapter alone tells)
    pub procs: &'static [&'static str],
    /// words in its tunnel adapter's name or description (lower case)
    pub adapters: &'static [&'static str],
    pub control: Control,
}

pub const KINDS: &[Kind] = &[
    Kind { id: "openvpn", name: "OpenVPN", exes: &[r"%PF%\OpenVPN\bin\openvpn-gui.exe", r"%PF%\OpenVPN Connect\OpenVPNConnect.exe"], procs: &["openvpn.exe", "ovpnagent.exe", "openvpnconnect.exe"], adapters: &["openvpn", "tap-windows", "ovpn-dco"], control: Control::OpenVpnGui },
    Kind { id: "wireguard", name: "WireGuard", exes: &[r"%PF%\WireGuard\wireguard.exe"], procs: &[], adapters: &["wireguard tunnel"], control: Control::OpenApp },
    Kind { id: "warp", name: "Cloudflare WARP", exes: &[r"%PF%\Cloudflare\Cloudflare WARP\Cloudflare WARP.exe"], procs: &[], adapters: &["cloudflare warp", "cloudflarewarp"], control: Control::Cli("warp-cli.exe", &["connect"], &["disconnect"]) },
    Kind { id: "protonvpn", name: "Proton VPN", exes: &[r"%PF%\Proton\VPN\ProtonVPN.Launcher.exe", r"%PF86%\Proton Technologies\ProtonVPN\ProtonVPN.exe", r"%PF%\Proton Technologies\ProtonVPN\ProtonVPN.exe"], procs: &[], adapters: &["protonvpn", "proton vpn"], control: Control::OpenApp },
    Kind { id: "nordvpn", name: "NordVPN", exes: &[r"%PF%\NordVPN\NordVPN.exe"], procs: &[], adapters: &["nordlynx", "nordvpn"], control: Control::Cli("NordVPN.exe", &["-c"], &["-d"]) },
];

/// Every process name the detection looks at (for one process walk).
pub fn proc_names() -> Vec<&'static str> {
    KINDS.iter().flat_map(|k| k.procs.iter().copied()).collect()
}

/// A path of the table with its folders filled in.
pub fn expand(p: &str) -> String {
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    p.replace("%PF86%", &env("ProgramFiles(x86)", r"C:\Program Files (x86)")).replace("%PF%", &env("ProgramFiles", r"C:\Program Files")).replace("%LA%", &env("LOCALAPPDATA", ""))
}

/// The pure part: which apps are here and connected, from what was read (`exists` asks the disk, `procs` = the
/// running process names in lower case, `adapters` = (name, description) of every adapter that is up).
pub fn detect(exists: &dyn Fn(&str) -> bool, procs: &[String], adapters: &[(String, String)]) -> Vec<Vpn> {
    let mut out = vec![];
    for k in KINDS {
        let Some(exe) = k.exes.iter().map(|p| expand(p)).find(|p| exists(p)) else { continue };
        let adapter = adapters.iter().find(|(n, d)| {
            let (n, d) = (n.to_lowercase(), d.to_lowercase());
            k.adapters.iter().any(|w| n.contains(w) || d.contains(w))
        });
        let running = k.procs.is_empty() || k.procs.iter().any(|p| procs.iter().any(|x| x == p));
        let connected = adapter.is_some() && running;
        out.push(Vpn {
            id: k.id,
            name: k.name,
            installed_running: true,
            connected,
            detail: adapter.filter(|_| connected).map(|(n, _)| n.clone()).unwrap_or_default(),
            can_switch: k.control != Control::OpenApp,
            app: exe,
        });
    }
    out
}

/// The OpenVPN profiles of this user (config folder in the profile, then the program's): relative paths preserved.
fn openvpn_configs() -> Vec<String> {
    let mut v = vec![];
    let dirs = [std::env::var("USERPROFILE").map(|u| format!(r"{u}\OpenVPN\config")).unwrap_or_default(), expand(r"%PF%\OpenVPN\config")];
    for d in dirs.iter().filter(|d| !d.is_empty()) {
        let root = std::path::PathBuf::from(d);
        let mut stack = vec![root.clone()];
        while let Some(p) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&p) else { continue };
            for e in rd.flatten() {
                let q = e.path();
                if q.is_dir() {
                    stack.push(q);
                } else if q.extension().is_some_and(|x| x.eq_ignore_ascii_case("ovpn")) {
                    let rel = q.strip_prefix(&root).unwrap_or(&q).to_string_lossy().into_owned();
                    if !rel.is_empty() {
                        v.push(rel);
                    }
                }
            }
        }
    }
    v
}

/// What runs for a switch (program and its arguments), or None = open the app. Pure, so tests see it without
/// running anything.
pub fn command(k: &Kind, app: &str, on: bool, configs: &[String]) -> Option<(String, Vec<String>)> {
    let dir = std::path::Path::new(app).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    match k.control {
        Control::OpenVpnGui => {
            // OpenVPN Connect uses a different CLI than openvpn-gui.exe: open the app cleanly instead of passing wrong flags.
            if app.to_lowercase().ends_with("openvpnconnect.exe") {
                return None;
            }
            // the GUI passes the command to its running copy (or starts and then connects)
            let args = if on {
                let cfg = configs.first()?.clone();
                vec!["--command".into(), "connect".into(), cfg]
            } else {
                vec!["--command".into(), "disconnect_all".into()]
            };
            Some((app.to_string(), args))
        }
        Control::Cli(exe, c, d) => Some((format!(r"{dir}\{exe}"), (if on { c } else { d }).iter().map(|s| s.to_string()).collect())),
        Control::OpenApp => None,
    }
}

/// Connect or disconnect one of these apps (or open it, when it has no switch of its own).
pub fn set(id: &str, on: bool, mode: Mode) -> Res<Value> {
    let k = KINDS.iter().find(|k| k.id == id).ok_or("unknown VPN")?;
    let app = k.exes.iter().map(|p| expand(p)).find(|p| std::path::Path::new(p).is_file()).ok_or_else(|| format!("{} is not installed", k.name))?;
    let cmd = command(k, &app, on, &if k.control == Control::OpenVpnGui { openvpn_configs() } else { vec![] });
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": match &cmd { Some((p, a)) => format!("run {p} {}", a.join(" ")), None => format!("open {app}") }}));
    }
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    match cmd {
        Some((p, a)) => {
            let mut ch = std::process::Command::new(&p).args(&a).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).creation_flags(CREATE_NO_WINDOW).spawn().map_err(|e| format!("{}: {e}", k.name))?;
            let is_gui_daemon = p.to_lowercase().ends_with("openvpn-gui.exe") || p.to_lowercase().ends_with("nordvpn.exe");
            // a command line that waits for an answer is stopped after 30 s (never kill persistent GUI daemons)
            let t0 = std::time::Instant::now();
            while t0.elapsed().as_secs() < if is_gui_daemon { 3 } else { 30 } {
                if let Ok(Some(_)) = ch.try_wait() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            if !is_gui_daemon {
                let _ = ch.kill();
            }
            // the adapter needs a moment: wait up to 20 s for the state to follow
            for _ in 0..40 {
                let ups = crate::settings::adapters_up();
                let now = ups.iter().any(|(n, d)| {
                    let (n, d) = (n.to_lowercase(), d.to_lowercase());
                    k.adapters.iter().any(|w| n.contains(w) || d.contains(w))
                });
                if now == on {
                    return Ok(json!({"vpn": id, "on": on}));
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(format!("{} did not {}", k.name, if on { "connect" } else { "disconnect" }))
        }
        None => {
            let w = wide(&app);
            let r = unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, windows::core::w!("open"), windows::core::PCWSTR(w.as_ptr()), windows::core::PCWSTR::null(), windows::core::PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
            if r.0 as isize > 32 { Ok(json!({"opened": app})) } else { Err(format!("could not open {}", k.name)) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn found_and_connected_from_what_was_read() {
        let pf = expand("%PF%");
        let have = [format!(r"{pf}\OpenVPN\bin\openvpn-gui.exe"), format!(r"{pf}\WireGuard\wireguard.exe"), format!(r"{pf}\NordVPN\NordVPN.exe")];
        let exists = |p: &str| have.iter().any(|h| h == p);
        let ups = vec![("Wi-Fi".to_string(), "Intel Wi-Fi 6".to_string()), ("OpenVPN Data Channel Offload".to_string(), "OpenVPN Data Channel Offload".to_string()), ("home".to_string(), "WireGuard Tunnel".to_string())];
        // openvpn.exe runs: OpenVPN is connected; WireGuard's tunnel is up; NordVPN's adapter is down
        let v = detect(&exists, &["openvpn.exe".to_string()], &ups);
        let get = |id: &str| v.iter().find(|x| x.id == id).unwrap();
        assert_eq!(v.len(), 3, "WARP and Proton are not installed");
        assert!(get("openvpn").connected && get("openvpn").can_switch);
        assert!(get("wireguard").connected && !get("wireguard").can_switch);
        assert_eq!(get("wireguard").detail, "home");
        assert!(!get("nordvpn").connected);
        // the OpenVPN adapter left up after openvpn.exe ended is not a connection
        assert!(!detect(&exists, &[], &ups).iter().find(|x| x.id == "openvpn").unwrap().connected);
        // nothing installed: no tiles
        assert!(detect(&|_| false, &[], &ups).is_empty());
    }
    #[test]
    fn switch_commands() {
        let ovpn = &KINDS[0];
        let app = r"C:\Program Files\OpenVPN\bin\openvpn-gui.exe";
        assert_eq!(command(ovpn, app, true, &["work.ovpn".into()]), Some((app.into(), vec!["--command".into(), "connect".into(), "work.ovpn".into()])));
        assert_eq!(command(ovpn, app, false, &[]), Some((app.into(), vec!["--command".into(), "disconnect_all".into()])));
        // no profile: nothing to connect to
        assert_eq!(command(ovpn, app, true, &[]), None);
        let warp = KINDS.iter().find(|k| k.id == "warp").unwrap();
        assert_eq!(command(warp, r"C:\Program Files\Cloudflare\Cloudflare WARP\Cloudflare WARP.exe", true, &[]).unwrap(), (r"C:\Program Files\Cloudflare\Cloudflare WARP\warp-cli.exe".to_string(), vec!["connect".to_string()]));
        let wg = KINDS.iter().find(|k| k.id == "wireguard").unwrap();
        assert_eq!(command(wg, r"C:\x\wireguard.exe", true, &[]), None);
    }
    #[test]
    fn dry_run_changes_nothing() {
        // DryRun never runs anything; an app that is not here is an error
        for k in KINDS {
            match set(k.id, true, Mode::DryRun) {
                Ok(v) => assert_eq!(v["dry_run"], true),
                Err(e) => assert!(e.contains("not installed"), "{e}"),
            }
        }
        assert!(set("nothing", true, Mode::DryRun).is_err());
    }
}
