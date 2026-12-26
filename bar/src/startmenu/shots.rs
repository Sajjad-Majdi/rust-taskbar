//! Pictures of the menu for looking at it: `RustTaskbar.exe --menu-shot DIR --steps "..."`, only on a hidden desktop
//! (`rtb run-hidden`). Real data, read only: the service runs dry, nothing is opened or changed.
//!
//! Steps, one after the other, parted by ";": `open`, `search` (as the magnifier opens it), `text=..`, `kind=N` (the
//! filter's place), `wait=ms`, `key=name*n` (down, up, left, right, plus, minus, pgdn, pgup, home, end, tab, esc; `^` in
//! front: with Ctrl, `^+`: and Shift), `wheel=n`, `menu`, `shot=name`; `mouse=x,y` (from the menu's corner), `down`,
//! `up`, `right`; `settings=part` (the settings page), `conf=option:value,..`; `tiles` writes where the favourites stand and what the pointer
//! looks like.
use super::{Look, Place, Tell};
use crate::gfx::Dev;
use rtbcore::startmenu::service::Service;
use rtbcore::startmenu::{News, files::Ask};
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn run(dev: &'static Dev, dir: &str, steps: &str, dark: bool, scale: f32) -> Result<(), String> {
    if rtbcore::testdesk::current_desktop().eq_ignore_ascii_case("Default") {
        return Err("only on a hidden desktop".into());
    }
    let (tx, rx) = channel::<News>();
    let service = Rc::new(Service::new(true, move |n| {
        let _ = tx.send(n);
    }));
    let (s1, s2) = (service.clone(), service.clone());
    let look = Look { dark, accent: 0x4C8DD6, blur: true, motion: true, liquid: std::env::var("RTB_LIQUID").is_ok() };
    super::create(dev, look, move |a| s1.act(a), move |a: Ask| s2.search_files(a), |_: Tell| {}).map_err(|e| e.message())?;
    let (w, h) = ((1920.0 * scale) as i32, (1080.0 * scale) as i32);
    let bar = (50.0 * scale) as i32;
    let place = Place { mon: RECT { left: 0, top: 0, right: w, bottom: h }, work: RECT { left: 0, top: 0, right: w, bottom: h - bar }, scale, start: RECT { left: w / 2 - 20, top: h - 45, right: w / 2 + 20, bottom: h - 5 } };
    let mut log = String::new();
    let pump = |ms: u64| {
        let t = Instant::now();
        loop {
            while let Ok(n) = rx.try_recv() {
                super::news(n);
            }
            let mut m = MSG::default();
            unsafe {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            if t.elapsed() >= Duration::from_millis(ms) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let t = Instant::now();
    while super::win::read(|m| m.data.apps.is_empty()).unwrap_or(true) && t.elapsed() < Duration::from_secs(20) {
        pump(50);
    }
    pump(600);
    for st in steps.split(';') {
        let (k, v) = st.split_once('=').unwrap_or((st, ""));
        match k.trim() {
            "open" => super::open(place, false),
            "search" => super::open_search(place, false),
            "settings" => super::open_settings(place, v.parse().ok()),
            // options of the bar as the settings page is told them: conf=35:1,41:1
            "conf" => super::win::with(|m| {
                let mut c = m.bar_conf;
                (c.transp, c.strength) = (0.76, 1.0);
                for (o, x) in v.split(',').filter_map(|x| x.split_once(':')).filter_map(|(o, x)| Some((o.parse::<usize>().ok()?, x.parse().ok()?))) {
                    c.v[o.min(95)] = x;
                }
                m.set_bar_conf(c);
            }),
            "text" => super::win::with(|m| {
                m.act(&super::menu::Key::Clear);
                m.letter(v);
            }),
            "kind" => super::win::with(|m| m.act(&super::menu::Key::Chip(v.parse().unwrap_or(0)))),
            "wait" => pump(v.parse().unwrap_or(500)),
            "wheel" => super::win::with(|m| {
                let z = m.cx.z;
                m.wheel(z.w / 2.0, z.by + z.bh / 2.0, v.parse().unwrap_or(-1.0), true, false)
            }),
            "mouse" => {
                let (x, y) = v.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))).unwrap_or((0.0f32, 0.0f32));
                // on the way like a hand, so what waits for a move gets some
                let (x0, y0) = super::win::read(|m| m.mouse).filter(|p| p.0 > -1e3).unwrap_or((x, y));
                for i in 1..=8 {
                    let p = i as f32 / 8.0;
                    super::win::with(|m| m.mouse_move(x0 + (x - x0) * p, y0 + (y - y0) * p));
                    pump(16);
                }
            }
            "down" => super::win::with(|m| m.mouse_down(m.mouse.0, m.mouse.1, 1, false)),
            "up" => super::win::with(|m| m.mouse_up(m.mouse.0, m.mouse.1)),
            "right" => super::win::with(|m| m.right_up(m.mouse.0, m.mouse.1, false)),
            "tiles" => {
                let all = super::win::read(|m| {
                    let w = m.window(super::menu::List::Fav);
                    m.s.home.tiles.iter().map(|t| format!("{} {} {} {} {}\n", t.key, w.x + t.x, w.y + t.y - m.s.home.fav.y.to, t.w, t.h)).collect::<String>()
                });
                let hand = super::win::read(|m| format!("pointer {:?} light {:?}\n", m.pointer(), m.cur)).unwrap_or_default();
                log.push_str(&(all.unwrap_or_default() + &hand));
            }
            "menu" => super::win::with(|m| {
                m.key(0x5D, false, false, false);
            }),
            "key" => {
                let (name, n) = v.split_once('*').unwrap_or((v, "1"));
                let (name, shift) = name.strip_prefix("^+").map_or((name, false), |n| (n, true));
                let (name, ctrl) = name.strip_prefix('^').map_or((name, shift), |n| (n, true));
                let vk = match name { "down" => 0x28, "up" => 0x26, "left" => 0x25, "right" => 0x27, "plus" => 0xBB, "minus" => 0xBD, "pgdn" => 0x22, "pgup" => 0x21, "home" => 0x24, "end" => 0x23, "tab" => 0x09, "esc" => 0x1B, "back" => 0x08, _ => 0 };
                for _ in 0..n.parse().unwrap_or(1) {
                    super::win::with(|m| {
                        m.key(vk, ctrl, shift, false);
                    });
                    pump(16);
                }
            }
            "shot" => {
                let r = super::win::read(|m| (m.at, m.cx.z.w, m.cx.z.h, m.said_now()));
                let Some((at, pw, ph, said)) = r else { continue };
                let pad = (40.0 * scale) as i32;
                let r = RECT { left: (at.0 as i32 - pad).max(0), top: (at.1 as i32 - pad).max(0), right: (at.0 + pw) as i32 + pad, bottom: ((at.1 + ph) as i32 + pad).min(h) };
                let done = super::win::view().ok_or("no window").and_then(|v| save(v, r, &format!("{dir}\\{v2}.png", v2 = v_name(st))).map_err(|_| "no picture"));
                log.push_str(&format!("{}: {done:?} {said}\n", v_name(st)));
            }
            _ => {}
        }
        pump(1);
    }
    let _ = std::fs::write(format!("{dir}\\shots.log"), log);
    Ok(())
}

fn v_name(st: &str) -> &str {
    st.split_once('=').map(|x| x.1).unwrap_or("shot")
}

fn save(h: HWND, r: RECT, path: &str) -> Result<(), String> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn PrintWindow(h: HWND, dc: HDC, flags: u32) -> i32;
    }
    unsafe {
        let mut all = RECT::default();
        GetWindowRect(h, &mut all).map_err(|e| e.message())?;
        let (w, hh) = (all.right - all.left, all.bottom - all.top);
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(screen), &bi, DIB_RGB_COLORS, &mut bits, None, 0).map_err(|e| e.message())?;
        let old = SelectObject(dc, bmp.into());
        // 2: what the compositor shows
        let ok = PrintWindow(h, dc, 2) != 0;
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts(bits as *const u8, (w * hh * 4) as usize);
        let (x0, y0, cw, ch) = (r.left - all.left, r.top - all.top, r.right.min(all.right) - r.left, r.bottom.min(all.bottom) - r.top);
        let mut out = Vec::with_capacity((cw * ch * 4) as usize);
        for y in 0..ch {
            let o = (((y + y0) * w + x0) * 4) as usize;
            for p in px[o..o + (cw * 4) as usize].chunks_exact(4) {
                out.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        if !ok {
            return Err("PrintWindow".into());
        }
        rtbcore::icons::save_png(&rtbcore::icons::Image { w: cw as u32, h: ch as u32, px: out }, path)
    }
}
