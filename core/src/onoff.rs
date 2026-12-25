//! The one-click on/off switch (Sajjad, 2026-11-28: «با یه کلیک باید بتونه اینو وصل و قطع کنه», in Settings).
//! On = the bar runs and starts with Windows (a sign-in task, see logon.rs; the HKCU Run value where no task can be
//! made). Off = the bar quits (the Windows taskbar comes back) and both go, so it stays off after a restart. The
//! installer writes the Run value; the bar turns it into the task at its first start (`upgrade_autostart`).
use crate::util::*;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::core::PCWSTR;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const SERIALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize";
pub const DEFAULT_RUN_NAME: &str = "RustTaskbar";
/// The class of a running bar's hidden main window.
pub const MAIN_CLASS: &str = "RustTaskbarMain";

/// The title of a bar's hidden main window: its class and its run name, so a test copy (RustTaskbarTest) and the
/// real bar never answer for each other.
pub fn main_title(run_name: &str) -> String {
    format!("{MAIN_CLASS} {run_name}")
}

/// The main window of the bar started with `run_name`, on this desktop. The real bar's name also finds a bar from
/// before 0.4.2, whose title was the bare class; a test name never does.
pub fn find_bar(run_name: &str) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let cls = wide(MAIN_CLASS);
    let find = |t: &str| {
        let w = wide(t);
        unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR(w.as_ptr())) }.ok().filter(|h| !h.is_invalid())
    };
    find(&main_title(run_name)).or_else(|| if run_name == DEFAULT_RUN_NAME { find(MAIN_CLASS) } else { None })
}

/// The command line Windows runs at sign-in, or None.
pub fn autostart(name: &str) -> Option<String> {
    crate::logon::get(name).or_else(|| run_value(name))
}

fn run_value(name: &str) -> Option<String> {
    crate::settings::reg_string(HKEY_CURRENT_USER, RUN_KEY, name)
}

/// Some(command): the sign-in task, or the Run value when Windows does not let us make one; never both. None: both go.
pub fn set_autostart(name: &str, cmd: Option<&str>) -> Res<()> {
    match cmd {
        Some(c) => match crate::logon::set(name, c) {
            Ok(()) => set_run_value(name, None),
            Err(e) => {
                crate::taskbar::log(&format!("autostart: no sign-in task ({e}); the Run key instead"));
                set_run_value(name, Some(c))
            }
        },
        None => {
            let (a, b) = (crate::logon::remove(name), set_run_value(name, None));
            a.and(b)
        }
    }
}

/// A Run value of an older version or of the installer becomes the sign-in task. One that was switched off in Task
/// Manager stays as it is: that was the user's word.
pub fn upgrade_autostart(name: &str) {
    let Some(cmd) = run_value(name) else { return };
    if !crate::settings::run_approved(name) {
        return;
    }
    let r = set_autostart(name, Some(&cmd));
    crate::taskbar::log(&format!("autostart: from the Run key to a sign-in task: {}", if crate::logon::get(name).is_some() { "done".into() } else { format!("not possible ({r:?})") }));
}

/// Some(command) writes the Run value, clears any stale StartupApproved disable flag, and removes Windows 11's
/// 15-30 s HKCU\Run startup delay (`Explorer\Serialize`); None removes the value.
fn set_run_value(name: &str, cmd: Option<&str>) -> Res<()> {
    let (k, n) = (wide(RUN_KEY), wide(name));
    let r = unsafe {
        match cmd {
            Some(c) => {
                let w = wide(c);
                let r = RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()), REG_SZ.0, Some(w.as_ptr() as *const _), (w.len() * 2) as u32);
                if r == ERROR_SUCCESS {
                    // Clear any stale Task Manager / Settings StartupApproved disable entry for this app
                    let ak = wide(APPROVED_KEY);
                    let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(ak.as_ptr()), PCWSTR(n.as_ptr()));
                    // Remove Windows 11's artificial HKCU\Run logon delay (only for real bar, never test runs)
                    if name == DEFAULT_RUN_NAME {
                        let sk = wide(SERIALIZE_KEY);
                        let zero = 0u32.to_le_bytes();
                        let d1 = wide("StartupDelayInMSec");
                        let d2 = wide("WaitForIdleState");
                        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(sk.as_ptr()), PCWSTR(d1.as_ptr()), REG_DWORD.0, Some(zero.as_ptr() as *const _), 4);
                        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(sk.as_ptr()), PCWSTR(d2.as_ptr()), REG_DWORD.0, Some(zero.as_ptr() as *const _), 4);
                    }
                }
                r
            }
            None => {
                let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr()));
                if r == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND { ERROR_SUCCESS } else { r }
            }
        }
    };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("autostart {name}: {}", r.0)) }
}

/// One command line from an exe and its arguments (quotes where needed).
pub fn command_line(exe: &str, args: &[String]) -> String {
    let q = |s: &str| if s.is_empty() || s.contains([' ', '\t']) { format!("\"{s}\"") } else { s.to_string() };
    std::iter::once(format!("\"{exe}\"")).chain(args.iter().map(|a| q(a))).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_lines() {
        let a = vec!["--fake-taskbar".to_string(), "X".into(), "--data".into(), r"C:\a b\data".into()];
        assert_eq!(command_line(r"C:\p\RustTaskbar.exe", &a), r#""C:\p\RustTaskbar.exe" --fake-taskbar X --data "C:\a b\data""#);
    }
    #[test]
    fn run_value_round_trip() {
        let name = format!("RtbTestRun{}", std::process::id());
        let cmd = r#""C:\x.exe" --a"#;
        set_autostart(&name, Some(cmd)).unwrap();
        assert_eq!(autostart(&name).as_deref(), Some(cmd));
        // one way only, or two copies would start
        assert!(crate::logon::get(&name).is_some() != run_value(&name).is_some());
        set_autostart(&name, None).unwrap();
        assert_eq!(autostart(&name), None);
        set_autostart(&name, None).unwrap();
        // what the installer writes becomes the task
        set_run_value(&name, Some(cmd)).unwrap();
        upgrade_autostart(&name);
        assert_eq!(autostart(&name).as_deref(), Some(cmd));
        let as_task = crate::logon::get(&name).is_some() && run_value(&name).is_none();
        set_autostart(&name, None).unwrap();
        assert_eq!(autostart(&name), None);
        assert!(as_task, "Windows refused a sign-in task without administrator rights");
    }
}

#[cfg(test)]
mod find_tests {
    use super::*;
    #[test]
    fn test_and_real_bars_have_their_own_titles() {
        assert_eq!(main_title("RustTaskbar"), "RustTaskbarMain RustTaskbar");
        assert_ne!(main_title("RustTaskbarTest"), main_title(DEFAULT_RUN_NAME));
        // no bar with this name runs: nothing is found (and the bare old title is never tried for it)
        assert!(find_bar("RustTaskbarNoSuchRun").is_none());
    }
}
