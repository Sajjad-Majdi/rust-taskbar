//! Screenshots without any window: the whole scene (wallpaper, bar, launcher or quick panel) is drawn with the
//! same code into an offscreen bitmap and saved as PNG. The glass blurs the real wallpaper. Data is real and
//! read-only: apps, the windows of the Default desktop, settings, meter, clock.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::*;
use crate::pages::{draw_launcher, draw_start};
use rtbcore::*;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::core::PCWSTR;

pub struct ShotOpts {
    pub out: String,
    pub dark: Option<bool>,
    pub scale: f32,
    pub w: u32,
    pub h: u32,
    pub panel: String,
    pub query: String,
    pub activity: Option<(String, f64)>,
    /// workspace names to show (shots only; the live bar reads bar.json)
    pub workspaces: Vec<String>,
    /// which workspace is current
    pub ws_cur: usize,
    /// search page scope (0 all .. 4 windows)
    pub scope: usize,
    /// selected item
    pub sel: usize,
    /// settings and motion: transp, strength, left, lvis / avis / svis (fold), max, magnify, magx (pointer x),
    /// foldk (0..1)
    pub sets: Vec<(String, String)>,
}

fn load_picture(cv: &Canvas, path: &str, max_w: u32) -> Option<ID2D1Bitmap> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let wp = util::wide(path);
        let dec = f.CreateDecoderFromFilename(PCWSTR(wp.as_ptr()), None, GENERIC_READ_ACCESS, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        let src: IWICBitmapSource = if w > max_w {
            let sc = f.CreateBitmapScaler().ok()?;
            let nh = (h as f64 * max_w as f64 / w as f64).round() as u32;
            sc.Initialize(&frame, max_w, nh, WICBitmapInterpolationModeFant).ok()?;
            windows::core::Interface::cast(&sc).ok()?
        } else {
            windows::core::Interface::cast(&frame).ok()?
        };
        let conv = f.CreateFormatConverter().ok()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        cv.dc.CreateBitmapFromWicBitmap(&conv, None).ok().map(|b| windows::core::Interface::cast(&b).unwrap())
    }
}

const GENERIC_READ_ACCESS: windows::Win32::Foundation::GENERIC_ACCESS_RIGHTS = windows::Win32::Foundation::GENERIC_READ;

pub fn run(o: &ShotOpts) -> Result<String, String> {
    let t0 = std::time::Instant::now();
    let step = |n: &str| {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(format!("{}.log", o.out)) {
            let _ = writeln!(f, "{:>8.1} ms {n}", t0.elapsed().as_secs_f64() * 1000.0);
        }
    };
    step("start");
    let _com = util::Com::init();
    let (mut cfg, found) = Config::load();
    let apps = apps::list().unwrap_or_default();
    if !found || cfg.pins.is_empty() {
        cfg.pins = default_pins(&apps);
    }
    cfg.start_defaults(&apps);
    cfg.init_home(&apps);
    step("apps");
    let mut m = Model::new(cfg);
    m.apps = apps;
    // the real desktop's windows, read from wherever this runs (a hidden desktop included)
    m.windows = if rtbcore::testdesk::current_desktop().eq_ignore_ascii_case("Default") { winlist::snapshot() } else { winlist::snapshot_default_relay() };
    // window messages do not reach another desktop: use exe icons
    m.fg = m.windows.first().map(|w| w.hwnd).unwrap_or(0);
    step("windows");
    m.status = read_status();
    m.thumbs_sync = true;
    step("status");
    let mut met = meter::Meter::new();
    met.refresh(false);
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let smp = met.refresh(true).clone();
        m.push_meter(smp);
    }
    m.clock = datetime::now();
    m.recent = recent_files(crate::pages::RECENT_N);
    m.new_apps = rtbcore::apps::recently_installed(&m.apps, crate::pages::RECENT_N);
    // a PC with nothing new: the newest of the pins stand in, so the shot shows the rows
    if m.new_apps.is_empty() {
        m.new_apps = m.apps.iter().take(3).enumerate().map(|(i, a)| (a.id.clone(), [3600u64, 2 * 86400, 9 * 86400][i])).collect();
    }
    m.searches = load_searches();
    if let Some((name, v)) = &o.activity {
        let now = std::time::Instant::now();
        m.activities.push(progress::Activity { name: name.clone(), value: Some(*v), detail: String::new(), state: progress::State::Running, error: String::new(), log: String::new(), started: now, updated: now, hovered: false });
    }
    if !o.workspaces.is_empty() {
        m.ws = crate::workspaces::Workspaces::new(&o.workspaces);
        m.ws.cur = o.ws_cur.min(m.ws.list.len() - 1);
    }
    if let Some(d) = o.dark {
        m.cfg.theme = if d { ThemeMode::Dark } else { ThemeMode::Light };
    }
    let mut mo = crate::ui::Motion::default();
    let (mut maxed, mut foldk) = (false, None);
    // the maximized test app: 0 a document editor, 1 a photo viewer (the wallpaper as its picture), 2 a dark editor
    let mut maxapp = 0u8;
    let mut ai_fail = 0u8;
    for (k, v) in &o.sets {
        let n: f32 = v.parse().unwrap_or(0.0);
        match k.as_str() {
            "transp" => m.cfg.transp = n as u8,
            // a new profile's Start page: the installed apps in their topic folders
            "fresh" => {
                m.cfg.start_groups = None;
                m.cfg.start_folders.clear();
                m.cfg.folder_size.clear();
                m.cfg.start_hidden = crate::model::default_hidden();
                let apps = m.apps.clone();
                m.cfg.start_defaults(&apps);
            }
            // launch counts for the first apps of the folders (in memory only): Frequent, and most used first
            "freq" => {
                let ids: Vec<String> = m.cfg.start_folders.iter().flat_map(|f| f.1.iter().take(2).cloned()).take(n.max(1.0) as usize).collect();
                let v: Vec<(String, u32)> = ids.into_iter().enumerate().map(|(i, id)| (id, 20u32.saturating_sub(2 * i as u32))).collect();
                crate::usage::seed(&v);
            }
            // nothing installed lately: Recently added is not there
            "norecent" => m.new_apps.clear(),
            // the All apps column at the right
            "allright" => m.cfg.start_all_right = n > 0.0,
            // Start's sections all on, a few apps pinned
            "showall" => {
                m.cfg.start_hidden.clear();
                m.cfg.st.favs = m.cfg.start_folders.iter().filter_map(|f| f.1.first().cloned()).take(n.max(1.0) as usize).collect();
            }
            // Start's choices: icons, density, names, columns, field at the bottom, list over the page, page size
            "icons" => m.cfg.st.icon = n as u8,
            "dense" => m.cfg.st.dense = n as u8,
            "names" => m.cfg.st.names = n > 0.0,
            "cols" => m.cfg.st.cols = n as u8,
            "low" => m.cfg.st.field_low = n > 0.0,
            "groups" => m.browse_groups = n > 0.0,
            "allwide" => m.all_wide = n > 0.0,
            "page" => (m.cfg.st.w, m.cfg.st.h) = PAGE_STEPS[(n as usize).min(2)],
            "wide" => m.cfg.st.wide = vec![SEC_FAVS.to_string()],
            // a colour for the first folders and the first group
            "colours" => {
                let f: Vec<String> = m.cfg.start_folders.iter().map(|f| format!("{FOLDER}{}", f.0)).take(n as usize).collect();
                m.cfg.st.colour = f.into_iter().enumerate().map(|(i, x)| (x, i as u8 % 8 + 1)).collect();
            }
            // one more bar pin by its path (a folder shows its name under it)
            "pinpath" => m.cfg.pins.insert(1.min(m.cfg.pins.len()), format!("{PATH_PIN}{v}")),
            "strength" => m.cfg.strength = n as u8,
            "left" => m.cfg.left = n as u8,
            // the status island dragged to the top edge (the old "status at the top" setting)
            "top" => m.cfg.isl_pos[STATUS] = (n > 0.0).then_some((Edge::Top, 1.0)),
            // an island dragged to a screen edge: "isl0" / "isl1" / "isl2" = "edge:at" (left:0.5 = the middle of the
            // left edge; at = its centre along the edge, a part of its length)
            "isl0" | "isl1" | "isl2" => {
                let k = (k.as_bytes()[3] - b'0') as usize;
                m.cfg.isl_pos[k] = v.split_once(':').and_then(|(e, at)| Some((Edge::from_name(e)?, at.parse::<f32>().ok()?.clamp(0.0, 1.0))));
            }
            // max = a maximized app (Full screen: the bar makes way; Reserve space: it ends above the bar's strip,
            // the strip filled with a blur of its colours); maxmode = 0 Full screen / 1 Reserve space; foldk = how far
            // out the islands that make way are (0 away .. 1 out)
            "max" => maxed = n > 0.0,
            "maxapp" => maxapp = n as u8,
            "maxmode" => m.cfg.max_mode = if n > 0.0 { MAX_RESERVE } else { MAX_FULL },
            "foldk" => foldk = Some(n),
            // Offscreen runs cannot receive taskband messages from the
            // interactive desktop. Exercise a red overlay with the actual
            // Telegram window title and shell icon when explicitly requested.
            "previewbadge" if n > 0.0 => {
                for w in m.windows.iter().filter(|w| telegram_count(w).is_some()) {
                    let red = icons::Image { w: 1, h: 1, px: vec![40, 40, 220, 255] };
                    m.win_badges.insert(w.hwnd, tray::WinBadge {
                        hwnd: w.hwnd, overlay_rgba: Some(std::sync::Arc::new(red)), ..Default::default()
                    });
                }
            }
            "magnify" => m.cfg.magnify = n > 0.0,
            "full" => m.cfg.full = n > 0.0,
            "appsleft" => m.cfg.apps_left = n > 0.0,
            "langpop" => m.lang_pop = std::time::Instant::now().checked_sub(std::time::Duration::from_millis(600)),
            "net" => m.cfg.meter = n > 0.0,
            "cpu" => m.cfg.meter_cpu = n > 0.0,
            "ram" => m.cfg.meter_ram = n > 0.0,
            "gpu" => m.cfg.meter_gpu = n > 0.0,
            // the magnifier with the pointer at x (a row) / y (an upright apps island), in 100 % pixels
            "magx" | "magy" => mo.mag = Some((n * o.scale, 1.0)),
            "desks" => m.vdesks = (1..=(n as usize).max(1)).map(|i| i.to_string()).collect(),
            // the Settings window: the open section; a signed-in AI search account (a Persian test name); an island
            // dragged away (the Reset row); islands kept over a maximized app
            "sec" => m.set_sec = n as u8,
            // account=1: DeepSeek signed in (a Persian test name); account=2: both sites signed in
            "account" => {
                m.ai_accounts = if n > 0.0 { vec![("deepseek".to_string(), "حساب آزمایشی".to_string())] } else { vec![] };
                if n >= 2.0 {
                    m.ai_accounts.push(("mistral".to_string(), "Signed in".to_string()));
                }
            }
            // aifail=1: AI search did not answer (its one plain line under "Ask AI"); 2: nobody signed in
            "aifail" => ai_fail = n as u8,
            "moved" => m.cfg.isl_pos[APPS] = (n > 0.0).then_some((Edge::Top, 0.5)),
            // VPN tiles as if these apps were here (nothing is read or switched): Windscribe on, OpenVPN
            // connecting, WireGuard (opens its app), NordVPN off; "vpn=2" puts the VPN tiles on the first page
            "vpn" => {
                let mk = |id: &'static str, name: &'static str, on: bool, can: bool, detail: &str| rtbcore::settings::Vpn { id, name, installed_running: true, connected: on, detail: detail.into(), can_switch: can, app: String::new() };
                m.status.vpns.retain(|v| v.id == "v2rayn");
                m.status.vpns.extend([mk("windscribe", "Windscribe", true, true, ""), mk("openvpn", "OpenVPN", false, true, ""), mk("wireguard", "WireGuard", false, false, ""), mk("nordvpn", "NordVPN", false, true, "")]);
                if let Ok(mut b) = crate::model::VPN_BUSY.lock() {
                    *b = Some(("OpenVPN", true, std::time::Instant::now() - std::time::Duration::from_millis(700)));
                }
                if n >= 2.0 {
                    m.cfg.quick_order = ["Wi-Fi", "Windscribe", "OpenVPN", "WireGuard", "NordVPN", "Proxy"].map(String::from).to_vec();
                }
            }
            _ => {}
        }
    }
    m.cfg.blur = m.cfg.transp > 0;
    // the left island turned off is away for good
    if m.cfg.left >= 2 {
        mo.fold[LEFT] = 0.0;
    }
    for k in 0..3 {
        if maxed && m.cfg.gives_way(k) {
            mo.fold[k] = foldk.unwrap_or(0.0);
        }
    }
    m.query.set(&o.query);
    m.scope = o.scope;
    m.sel = o.sel;
    if !m.query.text.is_empty() {
        m.run_search(true, true);
        m.sel = o.sel;
    }
    match ai_fail {
        1 => m.results.ai_note = rtbcore::aiweb::NO_ANSWER.into(),
        2 => m.results.ai_note = rtbcore::aiweb::NEEDS_SIGN_IN.into(),
        _ => {}
    }
    let t = Theme::new(m.dark(), m.accent(), m.cfg.strength, m.cfg.transp);
    let s = o.scale;
    let (w, h) = ((o.w as f32 * s).round() as u32, (o.h as f32 * s).round() as u32);
    step("search");
    let dev = Dev::new().map_err(|e| e.message())?;
    step("device");
    let cv = Canvas::new(&dev).map_err(|e| e.message())?;
    // 1. the backdrop: wallpaper (or a calm gradient) at screen size
    let back = Offscreen::new(&cv, w, h).map_err(|e| e.message())?;
    let wall = settings::wallpapers().into_iter().map(|(_, p)| p).find(|p| std::path::Path::new(p).is_file());
    let pic = wall.as_deref().and_then(|p| load_picture(&cv, p, w.max(1920)));
    unsafe {
        cv.dc.BeginDraw();
        cv.clear(if t.dark { C::hex(0x0C1117) } else { C::hex(0xD9E1EA) });
        match &pic {
            Some(b) => cv.bitmap_cover(b, R::new(0.0, 0.0, w as f32, h as f32)),
            None => cv.fill_round_vgrad(R::new(0.0, 0.0, w as f32, h as f32), 0.0, C::hex(0x3A6EA5), C::hex(0x13233A), 1.0),
        }
        cv.dc.EndDraw(None, None).map_err(|e| e.message())?;
    }
    let back_bmp: ID2D1Bitmap = windows::core::Interface::cast(&back.target).map_err(|e: windows::core::Error| e.message())?;
    // a maximized app in Reserve space ends above the bar's strip (its height as the live bar keeps it)
    let strip = if !maxed || !m.cfg.reserves() {
        0.0
    } else if m.cfg.full {
        (crate::baropts::size_metrics(m.cfg.icon_size).full_h * s).ceil()
    } else {
        ((crate::baropts::size_metrics(m.cfg.icon_size).isl_h + EDGE * 2.0) * s).ceil()
    };
    // the strip under the islands as the live bar makes it (fill.rs): the app is drawn alone first, its lowest rows
    // are read back, and the strip's picture is made from them
    let mut strip_bmp: Option<ID2D1Bitmap> = None;
    if maxed && strip > 0.0 && !m.cfg.full {
        let app = Offscreen::new(&cv, w, h).map_err(|e| e.message())?;
        unsafe {
            cv.dc.BeginDraw();
            cv.bitmap(&back_bmp, R::new(0.0, 0.0, w as f32, h as f32), 1.0);
            fake_app(&cv, w as f32, h as f32 - strip, s, maxapp, pic.as_ref());
            cv.dc.EndDraw(None, None).map_err(|e| e.message())?;
        }
        let px = app.read(&cv).map_err(|e| e.message())?;
        let sp = strip as usize;
        let k = crate::fill::SHRINK as usize;
        let (bw, bh) = ((w as usize / k).max(8), (sp / k).max(4));
        let y0 = h as usize - 2 * sp;
        // each small pixel is the mean of its block (as HALFTONE reads the screen)
        let mut band = crate::fill::Band { w: bw, h: bh, px: Vec::with_capacity(bw * bh) };
        for by in 0..bh {
            for bx in 0..bw {
                let (x0, x1) = (bx * w as usize / bw, ((bx + 1) * w as usize / bw).max(bx * w as usize / bw + 1));
                let (ya, yb) = (y0 + by * sp / bh, y0 + ((by + 1) * sp / bh).max(by * sp / bh + 1));
                let (mut acc, mut n) = ([0u32; 3], 0u32);
                for y in ya..yb.min(h as usize) {
                    for x in x0..x1.min(w as usize) {
                        let o = (y * w as usize + x) * 4;
                        acc[0] += px[o + 2] as u32;
                        acc[1] += px[o + 1] as u32;
                        acc[2] += px[o] as u32;
                        n += 1;
                    }
                }
                band.px.push(acc.map(|a| (a / n.max(1)) as u8));
            }
        }
        let pic = crate::fill::render(&band, w as usize, sp);
        strip_bmp = cv.make_bitmap(w, sp as u32, &pic);
    }
    // 2. the scene
    let out = Offscreen::new(&cv, w, h).map_err(|e| e.message())?;
    let blurred = cv.blurred(&back_bmp, 28.0 * s).ok_or("blur effect")?;
    let mut icons = IconCache(HashMap::new());
    let monitor = None; // a shot shows every window on its one bar
    let dock = dock(&m.cfg.pins, &m.apps, &m.windows, m.fg, monitor);
    let lay = layout_bar(&cv, &m, &dock, w as f32, h as f32, s, &mo);
    // a page opens beside the island it belongs to (as the live bar does)
    m.scr_w = w as f32;
    m.scr_h = h as f32;
    let p = o.panel.as_str();
    m.pop_edge = if p.starts_with("quick") || p.starts_with("tray") || p.starts_with("calendar") || p.starts_with("tip") {
        lay.edge[STATUS]
    } else if p == "wsmenu" {
        lay.edge[LEFT]
    } else {
        lay.edge[APPS]
    };
    // the calendar and Quick Settings line up with the status island's end at a screen wall (as the live bar does);
    // the tray's hidden icons open above their own button
    if p.starts_with("quick") || p.starts_with("calendar") {
        m.pop_isl = lay.status_isl;
    }
    unsafe {
        cv.dc.BeginDraw();
        cv.bitmap(&back_bmp, R::new(0.0, 0.0, w as f32, h as f32), 1.0);
        if maxed {
            fake_app(&cv, w as f32, h as f32 - strip, s, maxapp, pic.as_ref());
            if let Some(b) = &strip_bmp {
                cv.bitmap(b, R::new(0.0, h as f32 - strip, w as f32, strip), 1.0);
            }
        }
        // a dim veil behind open panels (the launcher dims the desktop)
        if o.panel == "launcher" || o.panel == "search" {
            cv.fill(R::new(0.0, 0.0, w as f32, h as f32), C(0.0, 0.0, 0.0, if t.dark { 0.28 } else { 0.12 }));
        }
        let hover = match o.panel.as_str() {
            "quick" => Some(Hit::Quick),
            "start" => Some(Hit::Start),
            "menu" | "preview" => dock.iter().position(|d| !d.windows.is_empty()).map(Hit::Dock),
            "search" | "launcher" => Some(Hit::Search),
            _ => None,
        };
        draw_bar(&cv, &t, &mut m, &mut icons, &dock, &lay, s, Some(&blurred), hover);
        if lay.mag_on {
            crate::ui::draw_mag(&cv, &t, &mut m, &mut icons, &dock, &lay, s);
        }
        match o.panel.as_str() {
            "launcher" | "search" => {
                let _ = draw_launcher(&cv, &t, &mut m, &mut icons, w as f32, h as f32, s, if lay.edge[APPS] == Edge::Bottom { lay.apps_isl.y } else { h as f32 }, Some(&blurred));
            }
            "start" | "start-app-menu" | "start-look" | "start-toast" | "start-letters" | "start-power" | "start-menu" | "start-folder" | "start-folder-rename" | "start-search" | "start-search-centre" | "start-edit" | "start-drag" | "start-drag-merge" | "start-drag-new" => {
                // the Start page: groups of folders and apps beside All apps. start-folder = a small folder open over
                // the page (start-folder-rename: its name being typed); start-menu = a folder's menu (its sizes);
                // start-edit = edit mode; start-drag = an app carried into a group (the group makes room),
                // start-drag-merge = resting on a folder (it joins it), start-drag-new = below the last group
                (m.restart_due, m.can_hibernate) = settings::power_state();
                m.face = settings::account_picture();
                if o.panel.starts_with("start-folder") || o.panel.starts_with("start-drag") || o.panel == "start-menu" {
                    m.browse_groups = true;
                }
                if o.panel == "start-letters" {
                    m.all_wide = true;
                }
                if o.panel == "start-toast" {
                    m.toast = Some(("Codex is in Programming".into(), std::time::Instant::now(), true));
                }
                if o.panel == "start-letters" {
                    m.letters = true;
                }
                if o.panel == "start-search" || o.panel == "start-search-centre" {
                    m.start_view = StartView::Search;
                }
                if o.panel == "start-search-centre" {
                    m.page_centre = true;
                    m.scr_h = h as f32;
                }
                if o.panel.starts_with("start-edit") {
                    m.start_edit = true;
                }
                if o.panel.starts_with("start-folder") {
                    // a small folder with a few apps (else the first folder)
                    let pick = m.cfg.start_folders.iter().filter(|f| f.1.len() >= 4 && f.1.len() <= 15).map(|f| f.0.clone()).next().or_else(|| m.cfg.start_folders.first().map(|f| f.0.clone()));
                    m.open_folder = pick.clone();
                    if o.panel == "start-folder-rename" {
                        if let Some(n) = pick {
                            let mut f = crate::field::Field::new(&n);
                            f.select_all();
                            m.rename_key = Some(format!("{FOLDER}{n}"));
                            m.renaming = Some(f);
                            m.caret = true;
                        }
                    }
                }
                if o.panel == "start-drag-new" {
                    m.sec_target = 1e6;
                    m.sec_scroll = 1e6;
                }
                let t = crate::pages::start_theme(&m);
                // first draw lays the page out; the menus and drags anchor to what it drew
                let l = draw_start(&cv, &t, &mut m, &mut icons, w as f32, s, lay.apps_isl, Some(&blurred));
                let anchor = |h: Hit| l.hits.iter().find(|(_, x)| *x == h).map(|(r, _)| *r).unwrap_or_default();
                if o.panel == "start-power" {
                    let r = anchor(Hit::Foot(crate::pages::FOOT_POWER));
                    m.ctx = Some(Ctx { rows: crate::live::power_rows(&m), anchor: r, armed: Some(4) });
                    m.hover = Some(Hit::Ctx(0));
                } else if o.panel == "start-menu" {
                    // the first folder of the first group: its menu (its size ticked)
                    let at = m.start_grps.first().and_then(|g| g.items.iter().position(|x| x.starts_with(FOLDER)).map(|ii| (g.gi, ii, g.items[ii].clone())));
                    if let Some((gi, ii, item)) = at {
                        let name = item.trim_start_matches(FOLDER).to_string();
                        let r = anchor(Hit::GItem(gi, ii));
                        let now = m.cfg.fsize(&name);
                        let mut sizes = vec![("Auto".to_string(), now == AUTO, CtxAct::FolderSize(name.clone(), AUTO)), ("Small".to_string(), now == 0, CtxAct::FolderSize(name.clone(), 0))];
                        sizes.extend((1..=4u8).map(|k| ((k + 1).to_string(), now == k, CtxAct::FolderSize(name.clone(), k))));
                        let rows: Vec<(String, u32, CtxAct)> = vec![
                            ("Width".into(), 0, CtxAct::Chips(sizes)),
                            ("Colour".into(), 0, CtxAct::Chips((0..=8u8).map(|k| (String::new(), k == 0, CtxAct::Colour(item.clone(), k))).collect())),
                            ("Order".into(), 0, CtxAct::Chips(["Use", "Name", "Own"].iter().enumerate().map(|(k, l)| (l.to_string(), k == 0, CtxAct::Order(k as u8))).collect())),
                            (String::new(), 0, CtxAct::Separator),
                            ("Rename".into(), 0xE8AC, CtxAct::RenameFolder(name.clone())),
                            ("Move to a new group".into(), g::ADD, CtxAct::NewGroup(item.clone())),
                            (String::new(), 0, CtxAct::Separator),
                            ("Take the folder apart".into(), 0xE8C6, CtxAct::Ungroup(name.clone())),
                        ];
                        m.ctx = Some(Ctx { rows, anchor: R::new(r.x + 40.0 * s, r.y + 40.0 * s, 0.0, 0.0), armed: None });
                        m.hover = Some(Hit::Ctx(4));
                    }
                } else if o.panel == "start-look" {
                    let x = m.start_nav.iter().find(|x| x.2 == 1 && crate::startlay::hit_app(&m, x.1).is_some()).cloned();
                    if let Some((r, h, _)) = x {
                        let id = crate::startlay::hit_app(&m, h).unwrap_or_default();
                        let mut f = crate::field::Field::new(&m.app_label(&id));
                        f.select_all();
                        m.look_of = Some((id.clone(), r));
                        m.rename_key = Some(format!("app:{id}"));
                        m.renaming = Some(f);
                    }
                }
                if let Some(kind) = o.panel.strip_prefix("start-drag") {
                    // an app of All apps (not on Start) carried over the first group, or below the last one
                    let app = m.apps.iter().find(|a| !m.cfg.on_start(&a.id)).or(m.apps.first()).map(|a| (a.id.clone(), a.name.clone())).unwrap_or_default();
                    let g0 = if kind == "-new" { m.start_grps.last().cloned() } else { m.start_grps.first().cloned() };
                    let now = std::time::Instant::now();
                    let since = now.checked_sub(std::time::Duration::from_secs(1)).unwrap_or(now);
                    let cell = m.start_grps.iter().flat_map(|g| g.rest.iter()).find(|(k, _)| !k.starts_with(FOLDER)).map(|(_, r)| (r.w, r.h)).unwrap_or((100.0 * s, 100.0 * s));
                    let mut d = SDrag { id: app.0, name: app.1, src: None, x0: 0.0, y0: 0.0, x: 0.0, y: 0.0, grab: (cell.0 * 0.5, cell.1 * 0.45), size: cell, moved: true, over: None, at: DropAt::None, since, bar_at: None };
                    if let Some(g) = g0 {
                        let rects: Vec<R> = g.rest.iter().map(|x| x.1).collect();
                        match kind {
                            "-merge" => {
                                // on the middle of the group's first folder
                                if let Some(k) = g.rest.iter().position(|x| x.0.starts_with(FOLDER)) {
                                    let r = rects[k];
                                    (d.x, d.y) = (r.cx(), r.y + r.h * 0.5);
                                }
                            }
                            "-new" => {
                                // a first draw with it carried shows the room below the last group (the column at
                                // its end, the room included)
                                m.sdrag = Some(d.clone());
                                m.sec_target = 1e6;
                                m.sec_scroll = 1e6;
                                let _ = draw_start(&cv, &t, &mut m, &mut icons, w as f32, s, lay.apps_isl, Some(&blurred));
                                if let Some(r) = m.new_group_r {
                                    (d.x, d.y) = (r.cx() + 40.0 * s, r.cy());
                                }
                            }
                            _ => {
                                // on the right part of its second item
                                if let Some(r) = rects.get(1).or(rects.first()) {
                                    (d.x, d.y) = (r.x + r.w * 0.85, r.y + r.h * 0.5);
                                }
                            }
                        }
                        let keys: Vec<String> = g.rest.iter().map(|x| x.0.clone()).collect();
                        let merge = |k: usize| keys.get(k).is_some();
                        if kind == "-new" {
                            d.over = Some("new".into());
                            d.at = DropAt::Gap { at: 0, tail: false };
                        } else {
                            d.over = Some(format!("grp:{}", g.gi));
                            d.at = crate::model::group_drop(&rects, d.x, d.y, &merge, DropAt::None);
                        }
                    }
                    (d.x0, d.y0) = (d.x - 60.0 * s, d.y + 30.0 * s);
                    m.sdrag = Some(d);
                }
                if m.start_view == StartView::Search {
                    // the rows have come in
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    cv.bitmap(&back_bmp, R::new(0.0, 0.0, w as f32, h as f32), 1.0);
                    draw_bar(&cv, &t, &mut m, &mut icons, &dock, &lay, s, Some(&blurred), Some(Hit::Start));
                    let _ = draw_start(&cv, &t, &mut m, &mut icons, w as f32, s, lay.apps_isl, Some(&blurred));
                }
                if m.ctx.is_some() || m.sdrag.is_some() || m.look_of.is_some() {
                    // every mark at its full size (the first draw fixed the resting values)
                    m.fx = Fx::default();
                    m.fxh.replace(Fx::default());
                    cv.bitmap(&back_bmp, R::new(0.0, 0.0, w as f32, h as f32), 1.0);
                    draw_bar(&cv, &t, &mut m, &mut icons, &dock, &lay, s, Some(&blurred), Some(Hit::Start));
                    let _ = draw_start(&cv, &t, &mut m, &mut icons, w as f32, s, lay.apps_isl, Some(&blurred));
                }
            }
            "tray" => {
                // the hidden icons: a few apps' program icons stand in (a shot reads no tray)
                let fakes: Vec<rtbcore::tray::TrayIcon> = m
                    .apps
                    .iter()
                    .filter(|a| !a.path.is_empty() && a.path.to_lowercase().ends_with(".exe"))
                    .take(8)
                    .enumerate()
                    .map(|(i, a)| rtbcore::tray::TrayIcon { owner: 1, uid: i as u32, guid: None, callback: 0, icon: 0, icon_ref: None, rev: 0, tip: a.name.clone(), hidden: true, version: 4, pid: 0, exe: a.path.clone() })
                    .collect();
                m.tray = fakes;
                let anchor = lay.hits.iter().find(|(_, x)| *x == Hit::Tray).map(|(r, _)| *r).unwrap_or(lay.status_isl);
                let _ = crate::trayui::draw_tray(&cv, &t, &mut m, &mut icons, anchor, s);
            }

            "menu" | "preview" => {
                // the first app with an open window (else the first app)
                let i = dock.iter().position(|d| !d.windows.is_empty()).unwrap_or(0);
                let anchor = lay.hits.iter().find(|(_, x)| *x == Hit::Dock(i)).map(|(r, _)| *r).unwrap_or(lay.apps_isl);
                if let Some(d) = dock.get(i) {
                    if o.panel == "menu" {
                        // a sample of what a running desktop app's menu shows
                        if m.jump.is_empty() {
                            m.jump = vec![("Report.docx".into(), String::new()), ("Budget 1405.xlsx".into(), String::new()), ("Notes.txt".into(), String::new())];
                        }
                        m.dmenu = crate::model::DockMenuInfo { startup: Some(true), on_top: false };
                        let rows = dock_menu(d, &m);
                        let _ = draw_menu(&cv, &t, &m, &rows, anchor, w as f32, s, Some(Hit::Menu(0)));
                    } else {
                        let _ = crate::preview::draw_preview_grid(&cv, &t, &mut m, &mut icons, d, anchor, w as f32, h as f32, s, Some(Hit::Thumb(0)));
                    }
                }
            }
            "wsmenu" => {
                let anchor = lay.hits.iter().find(|(_, x)| *x == Hit::Workspace(m.ws.cur)).map(|(r, _)| *r).unwrap_or(lay.ws_isl);
                let rows = ws_menu(&m);
                let _ = draw_menu(&cv, &t, &m, &rows, anchor, w as f32, s, None);
            }
            "calendar" => {
                let (jy, jm, jd) = crate::calpage::today_jalali();
                m.cal_month = (jy, jm);
                m.cal_sel = (jy, jm, jd);
                if let Some(l) = rtbcore::timeir::month(jy, jm) {
                    m.cal_events.insert((jy, jm), l);
                }
                let anchor = lay.hits.iter().find(|(_, x)| *x == Hit::Clock).map(|(r, _)| *r).unwrap_or(lay.status_isl);
                let _ = crate::calpage::draw_calendar(&cv, &t, &m, anchor, w as f32, h as f32, s, None);
            }
            "settings" | "settings-off" | "settings-ai" | "settings-gemini" => {
                // off: the Settings-only window (the bar is off); ai: AI on with the free maker; gemini: own key
                m.standalone = o.panel == "settings-off";
                m.ai_on = matches!(o.panel.as_str(), "settings-ai" | "settings-gemini");
                m.ai_gemini = o.panel == "settings-gemini";
                let _ = crate::setpage::draw_settings(&cv, &t, &mut m, w as f32, h as f32, s, None, Some(&blurred));
            }
            "q-wifi" | "q-wifi-open" | "q-bt" | "q-sound" | "q-project" | "q-a11y" | "q-bg" => {
                // a Quick Settings page with this PC's real data (read only)
                let page = match o.panel.as_str() {
                    "q-bt" => QPage::Bt,
                    "q-sound" => QPage::Sound,
                    "q-project" => QPage::Project,
                    "q-a11y" => QPage::A11y,
                    "q-bg" => QPage::Background,
                    _ => QPage::Wifi,
                };
                m.qpage = page;
                m.qdata = crate::live::q_load(page, false);
                m.qauto = true;
                if o.panel == "q-wifi-open" {
                    let open = m.qdata.wifi.as_ref().and_then(|w| w.networks.iter().find(|n| !n.connected).or(w.networks.first()).map(|n| n.ssid.clone()));
                    m.qopen = Some(open.unwrap_or_else(|| crate::qpages::HIDDEN.to_string()));
                    m.qmsg = m.qopen.clone().map(|k| (k, "Wrong password".to_string(), true));
                }
                if page == QPage::Bt {
                    m.qopen = m.qdata.bt.as_ref().and_then(|v| v.first()).map(|d| d.id.clone());
                }
                let _ = draw_quick(&cv, &t, &mut m, &mut icons, lay.status_isl, s, Some(&blurred));
            }
            "tip-quick" | "tip-clock" => {
                let hh = if o.panel == "tip-clock" { Hit::Clock } else { Hit::Quick };
                let anchor = lay.hits.iter().find(|(_, x)| *x == hh).map(|(r, _)| *r).unwrap_or(lay.status_isl);
                let text = tip_text(&m, hh, &dock).unwrap_or_default();
                let _ = draw_tip(&cv, &t, &m, &text, anchor, w as f32, s);
            }
            "menu-lang" | "menu-bar" | "menu-clock" => {
                let (kind, want) = match o.panel.as_str() {
                    "menu-lang" => (BarMenu::Lang, Some(Hit::Lang)),
                    "menu-clock" => (BarMenu::Clock, Some(Hit::Clock)),
                    _ => (BarMenu::Bar, None),
                };
                m.layouts = rtbcore::settings::keyboard_layouts();
                let rows = bar_menu(kind, &m);
                let anchor = want.and_then(|wh| lay.hits.iter().find(|(_, x)| *x == wh).map(|(r, _)| *r)).unwrap_or(R::new(lay.apps_isl.cx() + 200.0 * s, lay.apps_isl.y, 2.0, 2.0));
                let _ = draw_menu(&cv, &t, &m, &rows, anchor, w as f32, s, None);
            }
            "quick" | "quick-p2" | "quick-drag" | "quick-bg" | "quick-bt" | "quick-ai-done" | "quick-ai-working" | "quick-ai-error" => {
                // a page of the panel (pictures of the header and of the Background page)
                if o.panel == "quick-bg" {
                    m.qpage = QPage::Background;
                    m.qpage_prev = QPage::Background;
                }
                if o.panel == "quick-bt" {
                    m.qpage = QPage::Bt;
                    m.qpage_prev = QPage::Bt;
                }
                m.ai_prompt = "Misty mountains at dawn, soft light".into();
                m.ai = match o.panel.as_str() {
                    "quick-ai-done" => AiState::Done(m.status.background.current.clone()),
                    "quick-ai-working" => AiState::Working(std::time::Instant::now() - std::time::Duration::from_millis(500)),
                    "quick-ai-error" => AiState::Failed("Add your Gemini key in Settings".into()),
                    _ => AiState::Idle,
                };
                if !o.panel.starts_with("quick-ai") {
                    m.ai_prompt.clear();
                }
                // the second tile page, or the first tile carried over the grid (the others made room)
                if o.panel == "quick-p2" {
                    m.qtpage = 1;
                }
                if o.panel == "quick-drag" {
                    let panel = quick_rect(&m, lay.status_isl, s);
                    let tiles = quick_tiles(&m);
                    let g = quick_grid_at(&m, panel, tiles.len(), s);
                    let (x, y) = (g.r.x + g.tw * 1.85 + g.gap, g.r.y + g.th * 1.4 + g.gap);
                    if let Some(t0) = tiles.first() {
                        m.qdrag = Some(QDrag { name: t0.name.into(), to: g.slot_at(x, y, 0), x0: g.r.x, y0: g.r.y, x, y, grab: (g.tw * 0.45, g.th * 0.5), moved: true, turn: None });
                    }
                }
                let _ = draw_quick(&cv, &t, &mut m, &mut icons, lay.status_isl, s, Some(&blurred));
            }
            _ => {}
        }
        cv.dc.EndDraw(None, None).map_err(|e| e.message())?;
    }
    step("drawn");
    let px = out.read(&cv).map_err(|e| e.message())?;
    let img = icons::Image { w, h, px };
    icons::save_png(&img, &o.out)?;
    let _ = (D2D1_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, D2D_SIZE_U::default());
    Ok(format!("{} ({}x{}, {} dock items, {} windows, theme {})", o.out, w, h, dock.len(), m.windows.len(), if t.dark { "dark" } else { "light" }))
}

/// A maximized test app up to `h` (the wallpaper shows nowhere above it): 0 a document editor with a dark side
/// list, 1 a photo viewer (the wallpaper as its picture, down to its last row), 2 a dark code editor.
fn fake_app(cv: &Canvas, w: f32, h: f32, s: f32, kind: u8, pic: Option<&ID2D1Bitmap>) {
    let bar_h = (40.0 * s).round();
    if kind == 1 {
        cv.fill(R::new(0.0, 0.0, w, h), C::hex(0x14181D));
        cv.clip(R::new(0.0, bar_h, w, h - bar_h));
        match pic {
            Some(b) => cv.bitmap_cover(b, R::new(0.0, bar_h - h * 0.35, w, h * 1.35)),
            None => cv.fill_round_vgrad(R::new(0.0, bar_h, w, h - bar_h), 0.0, C::hex(0x3A6EA5), C::hex(0x7A3E2E), 1.0),
        }
        cv.unclip();
        cv.fill(R::new(0.0, 0.0, w, bar_h), C::hex(0x1B2027));
        cv.text("Meadow.jpg - Photos", R::new(16.0 * s, 0.0, 400.0 * s, bar_h), 13.0 * s, 500, Align::Left, C::hex(0xE6EAF0));
        return;
    }
    if kind == 2 {
        let side = (w * 0.16).round();
        cv.fill(R::new(0.0, 0.0, w, h), C::hex(0x161B26));
        cv.fill(R::new(0.0, 0.0, side, h), C::hex(0x10141D));
        cv.fill(R::new(0.0, 0.0, w, bar_h), C::hex(0x1E2533));
        cv.text("main.rs - Editor", R::new(16.0 * s, 0.0, 400.0 * s, bar_h), 13.0 * s, 500, Align::Left, C::hex(0xD8DEE9));
        let cols = [0x7AA2F7u32, 0x9ECE6A, 0xE0AF68, 0xBB9AF7, 0x7DCFFF];
        for i in 0..((h - bar_h) / (22.0 * s)) as usize {
            let y = bar_h + 16.0 * s + i as f32 * 22.0 * s;
            let ind = ((i * 3) % 4) as f32 * 28.0 * s;
            let lw = (120.0 + ((i * 53) % 9) as f32 * 70.0) * s;
            cv.fill_round(R::new(side + 40.0 * s + ind, y, lw, 9.0 * s), 4.0 * s, C::hex(cols[i % cols.len()]).a(0.75));
        }
        // a status line at the very bottom, as editors have
        cv.fill(R::new(0.0, h - 24.0 * s, w, 24.0 * s), C::hex(0x3D59A1));
        return;
    }
    let side = (w * 0.22).round();
    cv.fill(R::new(0.0, 0.0, w, h), C::hex(0xEEF2F7));
    cv.fill(R::new(0.0, 0.0, side, h), C::hex(0x25324A));
    cv.fill(R::new(0.0, 0.0, w, bar_h), C::hex(0x1F5FAF));
    cv.text("Report.docx - Editor", R::new(16.0 * s, 0.0, 400.0 * s, bar_h), 13.0 * s, 500, Align::Left, C::hex(0xFFFFFF));
    for i in 0..9 {
        let y = (70.0 + i as f32 * 34.0) * s;
        cv.fill_round(R::new(20.0 * s, y, side - 40.0 * s, 20.0 * s), 6.0 * s, C::hex(0x33415C));
    }
    let page = R::new(side + 60.0 * s, 70.0 * s, w - side - 120.0 * s, h - 70.0 * s);
    cv.fill(page, C::hex(0xFFFFFF));
    for i in 0..((page.h / (28.0 * s)) as usize).saturating_sub(2) {
        let lw = page.w - 120.0 * s - ((i * 37) % 5) as f32 * 60.0 * s;
        cv.fill_round(R::new(page.x + 60.0 * s, page.y + 50.0 * s + i as f32 * 28.0 * s, lw, 10.0 * s), 5.0 * s, C::hex(0xD5DCE6));
    }
}
