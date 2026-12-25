//! Start at sign-in through a task of the Task Scheduler (this user only, no administrator rights).
//!
//! Why not only the Run key: Explorer works through that key long after the desktop is there. Measured 2026-12-25:
//! the first program of the Run key ran 11.8 s after sign-in although the start delay was set to 0 (20 to 39 s in
//! the weeks before), programs of sign-in tasks after 0.5 s.
use crate::util::*;
use windows::Win32::Foundation::{HANDLE, VARIANT_TRUE};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::BSTR;

fn task_name(run_name: &str) -> String {
    format!("{run_name} at sign-in")
}

fn folder() -> Res<ITaskFolder> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        let v = VARIANT::default();
        s.Connect(&v, &v, &v, &v).map_err(|e| e.message())?;
        s.GetFolder(&BSTR::from("\\")).map_err(|e| e.message())
    }
}

/// The SID of the user this process runs as: a task may start at the sign-in of its own user without
/// administrator rights, not at everybody's.
fn user_sid() -> Res<String> {
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).map_err(|e| e.message())?;
        // aligned for TOKEN_USER (a pointer comes first)
        let mut buf = [0u64; 64];
        let mut n = 0u32;
        let r = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as *mut _), size_of_val(&buf) as u32, &mut n);
        let _ = windows::Win32::Foundation::CloseHandle(tok);
        r.map_err(|e| e.message())?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut p = windows::core::PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut p).map_err(|e| e.message())?;
        let s = p.to_string().map_err(|e| e.to_string());
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(p.0 as *mut _)));
        s
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unesc(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// What stands between `<tag>` and `</tag>` (the first one).
fn between(xml: &str, tag: &str) -> Option<String> {
    let a = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let b = xml[a..].find(&format!("</{tag}>"))? + a;
    Some(unesc(&xml[a..b]))
}

/// `"C:\a b\x.exe" --y z` as (program, arguments).
pub fn split_command(cmd: &str) -> (String, String) {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some(e) = rest.find('"') {
            return (rest[..e].to_string(), rest[e + 1..].trim().to_string());
        }
    }
    match c.split_once(' ') {
        Some((p, a)) => (p.to_string(), a.trim().to_string()),
        None => (c.to_string(), String::new()),
    }
}

/// Priority 4 is a normal program's; the default 7 would give the bar and all it starts low disk and memory
/// priority. No time limit (the default ends a task after three days), and it also runs on battery.
fn xml(sid: &str, exe: &str, args: &str) -> String {
    let args = if args.is_empty() { String::new() } else { format!("<Arguments>{}</Arguments>", esc(args)) };
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-16"?><Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">"#,
            r#"<Triggers><LogonTrigger><UserId>{sid}</UserId></LogonTrigger></Triggers>"#,
            r#"<Principals><Principal id="Author"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>"#,
            r#"<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"#,
            r#"<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority></Settings>"#,
            r#"<Actions Context="Author"><Exec><Command>{exe}</Command>{args}</Exec></Actions></Task>"#
        ),
        sid = esc(sid),
        exe = esc(exe),
        args = args
    )
}

/// The command line the sign-in task runs, or None (no task, or it is switched off).
pub fn get(run_name: &str) -> Option<String> {
    let _c = Com::init();
    unsafe {
        let t = folder().ok()?.GetTask(&BSTR::from(task_name(run_name))).ok()?;
        if t.Enabled().ok()? != VARIANT_TRUE {
            return None;
        }
        let x = t.Xml().ok()?.to_string();
        let exe = between(&x, "Command")?;
        let args = between(&x, "Arguments").unwrap_or_default();
        Some(if args.is_empty() { format!("\"{exe}\"") } else { format!("\"{exe}\" {args}") })
    }
}

/// Make or replace the sign-in task.
pub fn set(run_name: &str, cmd: &str) -> Res<()> {
    let _c = Com::init();
    let (exe, args) = split_command(cmd);
    let x = xml(&user_sid()?, &exe, &args);
    let v = VARIANT::default();
    unsafe { folder()?.RegisterTask(&BSTR::from(task_name(run_name)), &BSTR::from(x), TASK_CREATE_OR_UPDATE.0, &v, &v, TASK_LOGON_INTERACTIVE_TOKEN, &v) }
        .map(|_| ())
        .map_err(|e| e.message())
}

/// Remove it. A task that is not there is no error. The program it started goes on.
pub fn remove(run_name: &str) -> Res<()> {
    let _c = Com::init();
    let f = folder()?;
    let n = BSTR::from(task_name(run_name));
    unsafe {
        if f.GetTask(&n).is_err() {
            return Ok(());
        }
        f.DeleteTask(&n, 0).map_err(|e| e.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_split_and_survive_xml() {
        assert_eq!(split_command(r#""C:\a b\x.exe" --y "z w""#), (r"C:\a b\x.exe".to_string(), r#"--y "z w""#.to_string()));
        assert_eq!(split_command(r"C:\x.exe --a"), (r"C:\x.exe".to_string(), "--a".to_string()));
        assert_eq!(split_command(r#""C:\x.exe""#), (r"C:\x.exe".to_string(), String::new()));
        let x = xml("S-1-5-21-1", r"C:\A & B\x.exe", r#"--data "C:\d<1>""#);
        assert_eq!(between(&x, "Command").as_deref(), Some(r"C:\A & B\x.exe"));
        assert_eq!(between(&x, "Arguments").as_deref(), Some(r#"--data "C:\d<1>""#));
        assert!(x.contains("<Priority>4</Priority>") && x.contains("<UserId>S-1-5-21-1</UserId>"));
        assert!(!xml("s", "x", "").contains("Arguments"));
    }
}
