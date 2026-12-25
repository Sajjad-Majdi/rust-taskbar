//! Taskbar hide / restore and the watchdog, against FAKE taskbar windows on a hidden desktop.
//! Nothing here touches the real taskbar or the real work area (the fake target only simulates work areas), and
//! nothing shows on the owner's screen.
use rtbcore::taskbar::{State, Target};
use rtbcore::testdesk::{HiddenDesktop, pump_for, pump_until};
use rtbcore::util::wide;
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

const RTB: &str = env!("CARGO_BIN_EXE_rtb");

unsafe extern "system" fn fake_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn make_fake(class: &str, rect: (i32, i32, i32, i32)) -> HWND {
    unsafe {
        let cw = wide(class);
        let wc = WNDCLASSW { lpfnWndProc: Some(fake_proc), lpszClassName: PCWSTR(cw.as_ptr()), ..Default::default() };
        RegisterClassW(&wc);
        CreateWindowExW(WS_EX_TOOLWINDOW, PCWSTR(cw.as_ptr()), PCWSTR::null(), WS_POPUP | WS_VISIBLE, rect.0, rect.1, rect.2, rect.3, None, None, None, None).unwrap()
    }
}

fn vis(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

struct Env {
    data: PathBuf,
    class: String,
    target: Target,
}

impl Env {
    fn new(tag: &str) -> Env {
        let class = format!("RtbFakeTray{tag}{}", std::process::id());
        let data = std::env::temp_dir().join(format!("rtb-test-{tag}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&data);
        // this process reads the same state file
        unsafe { std::env::set_var("RTB_DATA_DIR", &data) };
        Env { target: Target::fake(&class).unwrap(), data, class }
    }
    fn hold_cmd(&self, extra: &str) -> String {
        format!("\"{RTB}\" taskbar hold --fake {} --data \"{}\" --poll-ms 60000 {extra}", self.class, self.data.display())
    }
    fn state(&self) -> State {
        State::load(&self.target)
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.data.join("guard.log")).unwrap_or_default()
    }
}

fn kill(pid: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
            let _ = TerminateProcess(h, 9);
            WaitForSingleObject(h, 3000);
            let _ = CloseHandle(h);
        }
    }
}

fn owner_window(t: &Target) -> Option<HWND> {
    let c = wide(rtbcore::taskbar::OWNER_CLASS);
    let n = wide(&t.id());
    unsafe { FindWindowW(PCWSTR(c.as_ptr()), PCWSTR(n.as_ptr())).ok() }
}

/// The whole story in one test (one hidden desktop): hide, Explorer restart, guard killed and replaced, owner
/// killed -> guard restores; clean quit restores; owner + guard both gone -> `rtb restore-taskbar` restores.
#[test]
fn fake_taskbar_hide_restore_and_watchdog() {
    let env = Env::new("A");
    let desk = HiddenDesktop::create(&format!("rtb_test_{}", std::process::id())).unwrap();
    desk.enter().unwrap();
    let primary = make_fake(&env.class, (0, 1032, 1920, 48));
    let secondary = make_fake(&format!("{}2", env.class), (1920, 1032, 1920, 48));
    assert!(vis(primary) && vis(secondary));

    // 1. hold hides both windows and starts a guard
    let (hp, owner_pid) = desk.spawn(&env.hold_cmd("")).unwrap();
    assert!(pump_until(8000, || !vis(primary) && !vis(secondary)), "hold did not hide the fake taskbar; log: {}", env.log());
    assert!(pump_until(5000, || env.state().guard_pid != 0), "no guard pid");
    let st = env.state();
    assert!(st.hidden && st.owner_pid == owner_pid);
    assert!(st.orig_abstate.is_some(), "the original auto-hide state is saved before hiding");
    let guard1 = st.guard_pid;
    assert!(rtbcore::taskbar::process_alive(guard1));

    // 2. Explorer restart: a new visible taskbar + the TaskbarCreated broadcast -> hidden again. The owner's
    // show hook hides a taskbar shown again at once (no flash at sign-in), so it may be gone before the broadcast
    unsafe {
        let _ = ShowWindow(primary, SW_SHOWNA);
    }
    assert!(pump_until(5000, || !vis(primary)), "a taskbar shown again was not hidden at once");
    unsafe {
        let _ = ShowWindow(primary, SW_SHOWNA);
    }
    let ow = owner_window(&env.target).expect("owner window");
    let tc = unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) };
    unsafe {
        let _ = PostMessageW(Some(ow), tc, WPARAM(0), LPARAM(0));
    }
    assert!(pump_until(5000, || !vis(primary)), "TaskbarCreated did not hide again");

    // 3. guard killed -> the owner starts a new one
    kill(guard1);
    assert!(pump_until(8000, || { let g = env.state().guard_pid; g != 0 && g != guard1 && rtbcore::taskbar::process_alive(g) }), "guard was not replaced; log: {}", env.log());
    let guard2 = env.state().guard_pid;

    // 4. owner killed (crash / End task) -> the guard restores
    kill(owner_pid);
    unsafe {
        let _ = CloseHandle(hp);
    }
    assert!(pump_until(8000, || vis(primary) && vis(secondary)), "guard did not restore after the owner was killed; log: {}", env.log());
    assert!(pump_until(3000, || !env.state().hidden));
    assert!(env.state().simulated.is_empty());
    assert!(env.state().orig_abstate.is_none(), "restore puts the auto-hide state back and forgets it");
    assert!(pump_until(3000, || !rtbcore::taskbar::process_alive(guard2)), "guard should exit after restoring");
    assert!(env.log().contains(&format!("owner {owner_pid} ended: restored")), "log: {}", env.log());

    // 5. clean quit (WM_CLOSE) restores in process
    let (hp, owner2) = desk.spawn(&env.hold_cmd("")).unwrap();
    assert!(pump_until(8000, || !vis(primary) && !vis(secondary)));
    assert!(pump_until(5000, || env.state().guard_pid != 0 && env.state().owner_pid == owner2));
    let ow = owner_window(&env.target).expect("owner window 2");
    unsafe {
        let _ = PostMessageW(Some(ow), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    assert!(pump_until(8000, || vis(primary) && vis(secondary)), "clean quit did not restore");
    unsafe {
        WaitForSingleObject(hp, 5000);
        let _ = CloseHandle(hp);
    }
    assert!(env.log().contains("owner: restored (quit)"));

    // 6. no guard and the owner killed: windows stay hidden, then `rtb restore-taskbar` brings them back
    let (hp, owner3) = desk.spawn(&env.hold_cmd("--no-guard")).unwrap();
    assert!(pump_until(8000, || !vis(primary) && !vis(secondary)));
    kill(owner3);
    unsafe {
        let _ = CloseHandle(hp);
    }
    pump_for(500);
    assert!(!vis(primary) && env.state().hidden, "without a guard nothing should restore");
    // dry run changes nothing
    let (hd, _) = desk.spawn(&format!("\"{RTB}\" restore-taskbar --fake {} --data \"{}\" --dry-run", env.class, env.data.display())).unwrap();
    unsafe {
        WaitForSingleObject(hd, 5000);
    }
    pump_for(200);
    assert!(!vis(primary) && env.state().hidden, "dry run must not restore");
    let (hr, _) = desk.spawn(&format!("\"{RTB}\" restore-taskbar --fake {} --data \"{}\"", env.class, env.data.display())).unwrap();
    assert!(pump_until(8000, || vis(primary) && vis(secondary)), "restore-taskbar did not restore");
    unsafe {
        WaitForSingleObject(hr, 5000);
        let _ = CloseHandle(hr);
    }
    assert!(!env.state().hidden);

    unsafe {
        let _ = DestroyWindow(primary);
        let _ = DestroyWindow(secondary);
    }

    // 7. started before Explorer (the sign-in task): nothing is asked or saved yet; the taskbar goes when it comes,
    // its broadcast missed, and a quit brings it back
    let (hp, _) = desk.spawn(&env.hold_cmd("").replace("60000", "300")).unwrap();
    assert!(pump_until(8000, || env.log().contains("no Explorer yet")), "log: {}", env.log());
    assert!(env.state().hidden && env.state().orig_abstate.is_none() && env.state().saved.is_empty());
    pump_for(700);
    let late = make_fake(&env.class, (0, 1032, 1920, 48));
    assert!(pump_until(5000, || !vis(late) && env.state().orig_abstate.is_some()), "the late taskbar was not taken; log: {}", env.log());
    let ow = owner_window(&env.target).expect("owner window 3");
    unsafe {
        let _ = PostMessageW(Some(ow), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    assert!(pump_until(8000, || vis(late)), "the late taskbar did not come back");
    unsafe {
        WaitForSingleObject(hp, 5000);
        let _ = CloseHandle(hp);
        let _ = DestroyWindow(late);
    }
    let _ = std::fs::remove_dir_all(&env.data);
}

