//! A program with live taskbar icons, for testing the bar. Run it on a hidden desktop before the bar:
//!   rtb --desktop X run-hidden 60 liveicons.exe LOG
//! "quiet" (as Windscribe does it) sets its overlay icon with a new taskbar object each time, once at the start and once
//! after 20 s; "old object" changes its own after 20 s with the taskbar object it has had from the start (Windows binds
//! that one to the taskbar of that moment); "asked" makes a new object and sets its icon again when it hears
//! TaskbarButtonCreated, as Microsoft's own sample does; "own icon" (minimised) changes its window icon after
//! 20 s and frees the old one. A window like Explorer's taskbar is there first and counts what still goes to it.
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::CreateBitmap;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

static OLD_BAR: AtomicU32 = AtomicU32::new(0);
static ASKED: AtomicU32 = AtomicU32::new(0);
static MSG_CREATED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn app(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == MSG_CREATED.load(Ordering::SeqCst) && m != 0 {
        ASKED.fetch_add(1, Ordering::SeqCst);
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}
unsafe extern "system" fn old_bar(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_USER + 79 {
        OLD_BAR.fetch_add(1, Ordering::SeqCst);
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

/// A 32 px icon of one colour (0xRRGGBB).
fn icon(rgb: u32) -> HICON {
    let px = vec![0xFF00_0000 | rgb; 32 * 32];
    unsafe {
        let color = CreateBitmap(32, 32, 1, 32, Some(px.as_ptr() as *const _));
        let mask = CreateBitmap(32, 32, 1, 1, Some(vec![0u8; 128].as_ptr() as *const _));
        CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmColor: color, hbmMask: mask, ..Default::default() }).unwrap()
    }
}

fn window(cls: PCWSTR, title: PCWSTR, f: WNDPROC, visible: bool) -> HWND {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: f, hInstance: inst.into(), lpszClassName: cls, hIcon: LoadIconW(None, IDI_APPLICATION).unwrap(), ..Default::default() });
        let style = if visible { WS_OVERLAPPEDWINDOW | WS_VISIBLE } else { WS_POPUP };
        CreateWindowExW(WINDOW_EX_STYLE(0), cls, title, style, 100, 100, 500, 300, None, None, Some(inst.into()), None).unwrap()
    }
}

fn main() {
    assert!(!rtbcore::testdesk::current_desktop().eq_ignore_ascii_case("Default"), "only on a hidden desktop");
    let path = std::env::args().nth(1).expect("LOG");
    let t0 = std::time::Instant::now();
    let log = |s: String| {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap();
        let _ = writeln!(f, "{:5.1} s  {s}", t0.elapsed().as_secs_f32());
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let first = window(w!("Shell_TrayWnd"), w!(""), Some(old_bar), false);
        let _ = SetPropW(first, w!("TaskbandHWND"), Some(HANDLE(first.0)));
        let old = window(w!("LiveD"), w!("old object"), Some(app), true);
        let (quiet, asked, own) = (window(w!("LiveA"), w!("quiet"), Some(app), true), window(w!("LiveB"), w!("asked"), Some(app), true), window(w!("LiveC"), w!("own icon"), Some(app), true));
        let _ = ShowWindow(own, SW_SHOWMINNOACTIVE);
        log(format!("old object {} quiet {} asked {} own {}", old.0 as isize, quiet.0 as isize, asked.0 as isize, own.0 as isize));
        MSG_CREATED.store(RegisterWindowMessageW(w!("TaskbarButtonCreated")), Ordering::SeqCst);
        let new = || {
            let l: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).unwrap();
            l.HrInit().unwrap();
            l
        };
        let list = new();
        let (red, green, blue) = (icon(0xFF0000), icon(0x00FF00), icon(0x0000FF));
        list.SetOverlayIcon(old, red, w!("on")).unwrap();
        new().SetOverlayIcon(quiet, red, w!("on")).unwrap();
        new().SetOverlayIcon(asked, blue, w!("on")).unwrap();
        SendMessageW(own, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(red.0 as isize)));
        let read = |what: &str| {
            let id = rtbcore::icons::live_icon(own);
            let c = id.and_then(rtbcore::icons::live_picture).map(|i| i.px[..4].to_vec());
            log(format!("own icon {what}: id {id:?} BGRA {c:?} handle {:?}", rtbcore::icons::dynamic_window_icon(own)));
        };
        read("first");
        log(format!("the taskbar before the bar got {} overlay messages", OLD_BAR.load(Ordering::SeqCst)));
        let (mut heard, mut changed) = (0, false);
        while t0.elapsed().as_secs() < 55 {
            rtbcore::testdesk::pump_for(100);
            let n = ASKED.load(Ordering::SeqCst);
            if n != heard {
                heard = n;
                log(format!("TaskbarButtonCreated heard ({n})"));
                new().SetOverlayIcon(asked, blue, w!("on")).unwrap();
            }
            if !changed && t0.elapsed().as_secs() >= 20 {
                changed = true;
                list.SetOverlayIcon(old, green, w!("changed")).unwrap();
                new().SetOverlayIcon(quiet, green, w!("changed")).unwrap();
                let next = icon(0xFFFF00);
                SendMessageW(own, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(next.0 as isize)));
                let _ = DestroyIcon(red);
                read("changed");
                log(format!("changed; the taskbar before the bar has got {} overlay messages", OLD_BAR.load(Ordering::SeqCst)));
            }
        }
    }
}
