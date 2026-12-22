//! rtb-guard.exe: brings the Windows taskbar back when the bar process ends in any way (quit, crash, kill).
//!
//! `rtb-guard --owner PID --target real|fake:CLASS --data DIR` waits on the owner process, then restores when the
//! state file still says "hidden". `--detach` first starts that same command as a new process outside our process
//! tree and exits with its PID as the exit code (so "end process tree" on the bar does not take the guard too).
#![windows_subsystem = "windows"]
use rtbcore::taskbar;

fn main() {
    // the saved monitor rectangles are real pixels: this process must read them the same way
    rtbcore::util::dpi_aware();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let val = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    if let Some(d) = val("--data") {
        // set before any other thread exists
        unsafe { std::env::set_var("RTB_DATA_DIR", d) };
    }
    let owner: u32 = val("--owner").and_then(|s| s.parse().ok()).unwrap_or(0);
    let Ok(target) = taskbar::Target::parse(&val("--target").unwrap_or_else(|| "real".into())) else { std::process::exit(2) };
    if owner == 0 {
        std::process::exit(2);
    }
    if a.iter().any(|x| x == "--detach") {
        let rest: Vec<String> = a.iter().filter(|x| *x != "--detach").map(|x| if x.contains(' ') { format!("\"{x}\"") } else { x.clone() }).collect();
        match taskbar::spawn_guard_child(&rest.join(" ")) {
            Ok(pid) => std::process::exit(pid as i32),
            Err(e) => {
                taskbar::log(&format!("guard --detach failed: {e}"));
                std::process::exit(0);
            }
        }
    }
    taskbar::guard_main(&target, owner);
}
