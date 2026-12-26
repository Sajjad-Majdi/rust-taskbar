//! A new version must come up, or the old one comes back (Smooth's self-update rule, 2026-12-26).
//!
//! The setup keeps each file it replaces beside the new one as `NAME.prev`. Then `rtb start-checked` starts the new
//! bar: first `RustTaskbar.exe --version` must answer with a version, then the bar must show its main window within
//! the time given (20 s) and still run a moment later. If not, the new files are put aside as `NAME.bad`, the
//! `.prev` ones go back, the Windows taskbar is brought back, and the old bar starts.
use crate::util::Res;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The files of one version, as the setup puts them.
pub const FILES: [&str; 3] = ["RustTaskbar.exe", "rtb.exe", "rtb-guard.exe"];

/// What a start of the new version came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Came {
    /// it shows its window and keeps running
    Up,
    /// `--version` gave no version (it does not start at all, or is not ours)
    NoVersion,
    /// it ended before its window came
    Ended,
    /// no window within the time
    Late,
}

/// Should the old version come back? Only when there is one to come back to.
pub fn roll_back(came: Came, have_prev: bool) -> bool {
    came != Came::Up && have_prev
}

/// A version answer as `--version` prints it ("Rust Taskbar 0.6.1" or "0.6.1"): the version, when it looks like one.
pub fn version_of(answer: &str) -> Option<String> {
    let v = answer.split_whitespace().last()?.trim();
    let parts: Vec<&str> = v.split('.').collect();
    (parts.len() >= 2 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))).then(|| v.to_string())
}

/// One argument for a Windows command line (quotes when it holds a space).
pub fn quote(a: &str) -> String {
    if a.is_empty() || a.contains(' ') || a.contains('\t') {
        format!("\"{}\"", a.trim_end_matches('\\'))
    } else {
        a.to_string()
    }
}

fn prev(dir: &Path, f: &str) -> PathBuf {
    dir.join(format!("{f}.prev"))
}

/// Ask the exe its version (at most 5 s).
fn ask_version(exe: &Path) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(exe);
    c.arg("--version").creation_flags(0x0800_0000).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let mut child = c.spawn().ok()?;
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if t0.elapsed() > Duration::from_secs(5) => {
                let _ = child.kill();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
    let mut out = String::new();
    use std::io::Read;
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    version_of(&out)
}

/// Start the bar and wait for it (see the module's words).
fn start_and_watch(exe: &Path, args: &[String], run_name: &str, timeout: Duration) -> (Came, Option<std::process::Child>) {
    if ask_version(exe).is_none() {
        return (Came::NoVersion, None);
    }
    let mut c = std::process::Command::new(exe);
    c.args(args);
    let Ok(mut child) = c.spawn() else { return (Came::Ended, None) };
    let t0 = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            return (Came::Ended, None);
        }
        if crate::onoff::find_bar(run_name).is_some() {
            // it stays up a moment (a crash right after the first window is a failed start too)
            std::thread::sleep(Duration::from_millis(1500));
            return if matches!(child.try_wait(), Ok(None)) { (Came::Up, Some(child)) } else { (Came::Ended, None) };
        }
        if t0.elapsed() > timeout {
            return (Came::Late, Some(child));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// `rtb start-checked`: start the bar in `dir` with `args`; roll back to the `.prev` files when it does not come up.
pub fn start_checked(dir: &Path, args: &[String], run_name: &str, timeout: Duration, target: &crate::taskbar::Target) -> Res<Value> {
    let exe = dir.join(FILES[0]);
    if !exe.exists() {
        return Err(format!("{} is missing", exe.display()));
    }
    let (came, child) = start_and_watch(&exe, args, run_name, timeout);
    let have_prev = prev(dir, FILES[0]).exists();
    crate::taskbar::log(&format!("update: the new version {came:?} (old one kept: {have_prev})"));
    if !roll_back(came, have_prev) {
        if let Some(c) = child {
            // (it runs on by itself)
            drop(c);
        }
        return Ok(json!({"came": format!("{came:?}"), "rolled_back": false}));
    }
    if let Some(mut c) = child {
        let _ = c.kill();
        let _ = c.wait();
    }
    // the Windows taskbar first: whatever happens next, the screen is never left without one
    let _ = crate::taskbar::restore(target, false);
    let mut moved = vec![];
    for f in FILES {
        let (cur, old, bad) = (dir.join(f), prev(dir, f), dir.join(format!("{f}.bad")));
        if !old.exists() {
            continue;
        }
        let _ = std::fs::remove_file(&bad);
        if cur.exists() && std::fs::rename(&cur, &bad).is_err() {
            crate::taskbar::log(&format!("update: {f} could not be put aside"));
            continue;
        }
        match std::fs::rename(&old, &cur) {
            Ok(()) => moved.push(f),
            Err(e) => crate::taskbar::log(&format!("update: {f} could not come back: {e}")),
        }
    }
    let back = moved.contains(&FILES[0]) && std::process::Command::new(&exe).args(args).spawn().is_ok();
    crate::taskbar::log(&format!("update: rolled back {moved:?}; the old bar started: {back}"));
    Ok(json!({"came": format!("{came:?}"), "rolled_back": true, "files": moved, "old_started": back}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_the_rule() {
        assert_eq!(version_of("Rust Taskbar 0.6.1\r\n").as_deref(), Some("0.6.1"));
        assert_eq!(version_of("0.7.0").as_deref(), Some("0.7.0"));
        assert_eq!(version_of(""), None);
        assert_eq!(version_of("error"), None);
        assert_eq!(version_of("1."), None);
        assert!(roll_back(Came::Late, true) && roll_back(Came::NoVersion, true) && roll_back(Came::Ended, true));
        assert!(!roll_back(Came::Up, true) && !roll_back(Came::Ended, false));
        assert_eq!(quote(r"C:\Program Files\x\"), "\"C:\\Program Files\\x\"");
        assert_eq!(quote("--real-taskbar"), "--real-taskbar");
    }
}
