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
    let mut ai_fail = 0u8;
    for (k, v) in &o.sets {
        let n: f32 = v.parse().unwrap_or(0.0);
        match k.as_str() {
            "transp" => m.cfg.transp = n as u8,
            // a new profile's Start page: the installed apps in their topic folders
            "fresh" => {
                m.cfg.start_pins = None;
                m.cfg.start_folders.clear();
                let apps = m.apps.clone();
                m.cfg.start_defaults(&apps);
            }
            // Start's Frequent row: launch counts for the first apps of the groups (in memory only)
            "freq" => {
                let score = HashMap::new();
                let ids: Vec<String> = m.cfg.start_sections().iter().filter(|k| is_group(k)).flat_map(|k| m.cfg.group_shown(k, &score)).take(n.max(1.0) as usize).collect();
                let v: Vec<(String, u32)> = ids.into_iter().enumerate().map(|(i, id)| (id, 20 - 2 * i as u32)).collect();
                crate::usage::seed(&v);
            }
            // nothing installed lately: Recently added is not there
            "norecent" => m.new_apps.clear(),
            // the All apps column at the right
            "allright" => m.cfg.start_all_right = n > 0.0,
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
            // islands hidden at their edge: fold (old name) / svis = status, lvis = left, avis = apps; max = a
            // maximized app (all away); foldk = how far out every hidden one is (0 away .. 1 out)
            "fold" | "svis" => m.cfg.autohide[STATUS] = n > 0.0,
            "lvis" => m.cfg.autohide[LEFT] = n > 0.0,
            "avis" => m.cfg.autohide[APPS] = n > 0.0,
            "max" => maxed = n > 0.0,
            "foldk" => foldk = Some(n),
            "magnify" => m.cfg.magnify = n > 0.0,
            "full" => m.cfg.full = n > 0.0,
            "fullauto" => m.cfg.full_autohide = n > 0.0,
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
            "keep" => m.cfg.hide_on_max = n <= 0.0,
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
        if m.cfg.hides(k) || (maxed && m.cfg.hide_on_max && !m.cfg.full) {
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
    // the status island's pages line up with its end at a screen wall (as the live bar does)
    if p.starts_with("quick") || p.starts_with("tray") || p.starts_with("calendar") {
        m.pop_isl = lay.status_isl;
    }
    unsafe {
        cv.dc.BeginDraw();
        cv.bitmap(&back_bmp, R::new(0.0, 0.0, w as f32, h as f32), 1.0);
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
            "start" | "start-letters" | "start-power" | "start-menu" | "start-search" | "start-search-centre" | "start-expand" | "start-edit" | "start-edit-hidden" | "start-drag" | "start-drag-merge" => {
                // the two-column Start page: start-expand = its first group open ("Show all"); start-edit = edit mode
                // (start-edit-hidden: Recently added and a group hidden); start-drag = a pinned app carried into a
                // group, start-drag-merge = on another pinned app (a new group)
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
                if o.panel == "start-edit-hidden" {
                    m.cfg.hide_section(SEC_RECENT);
                    if let Some(k) = m.cfg.start_sections().into_iter().filter(|k| k.starts_with(FOLDER)).last() {
                        m.cfg.hide_section(&k);
                    }
                }
                if o.panel == "start-expand" {
                    let score = crate::usage::scores();
                    let k = m.cfg.start_shown().into_iter().find(|k| is_group(k) && m.cfg.group_shown(k, &score).len() > 5);
                    if let Some(k) = k {
                        m.sec_open.insert(k);
                    }
                }
                // a pinned app or two for the drag pictures (in memory only: shots never write bar.json)
                if o.panel.starts_with("start-drag") && m.cfg.group_ids(SEC_PINNED).len() < 2 {
                    let extra: Vec<String> = m.apps.iter().filter(|a| !m.cfg.on_start(&a.id)).take(3).map(|a| a.id.clone()).collect();
                    m.cfg.start_pins.get_or_insert_with(Vec::new).extend(extra);
                }
                // first draw lays the page out; the menus anchor to what it drew
                let l = draw_start(&cv, &t, &mut m, &mut icons, w as f32, s, lay.apps_isl, Some(&blurred));
                let anchor = |h: Hit| l.hits.iter().find(|(_, x)| *x == h).map(|(r, _)| *r).unwrap_or_default();
                let sec_of = |m: &Model, key: &str| m.start_secs.iter().position(|x| x.key == key);
                if o.panel == "start-power" {
                    let r = anchor(Hit::Foot(2));
                    m.ctx = Some(Ctx { rows: crate::live::power_rows(), anchor: r, armed: Some(4) });
                    m.hover = Some(Hit::Ctx(0));
                } else if o.panel == "start-menu" {
                    let si = m.start_secs.iter().position(|x| x.key.starts_with(FOLDER)).unwrap_or(0);
                    let r = anchor(Hit::Tile(si, 1));
                    let id = m.start_secs.get(si).and_then(|x| x.ids.get(1)).cloned().unwrap_or_default();
                    let mut rows = vec![("Open".into(), g::OPEN_EXT, CtxAct::Launch(id.clone())), ("Run as administrator".into(), g::ADMIN, CtxAct::RunAdmin(id.clone())), ("Open file location".into(), g::FOLDER, CtxAct::Locate(id.clone())), (String::new(), 0, CtxAct::Separator), ("Unpin from Start".into(), g::UNPIN, CtxAct::UnpinStart(id.clone())), (String::new(), 0, CtxAct::Separator), ("New group".into(), 0xE8F4, CtxAct::NewFolder(id.clone()))];
                    rows.push(("Move to Pinned".into(), g::PIN, CtxAct::RemoveFromFolder(id.clone(), String::new())));
                    m.ctx = Some(Ctx { rows, anchor: R::new(r.x + 40.0 * s, r.y + 50.0 * s, 0.0, 0.0), armed: None });
                }
                if let (Some(kind), Some(pi)) = (o.panel.strip_prefix("start-drag"), sec_of(&m, SEC_PINNED)) {
                    let pins = m.start_secs[pi].ids.clone();
                    let app = |id: &str| (id.to_string(), m.apps.iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_default());
                    let it = app(pins.first().map(String::as_str).unwrap_or(""));
                    // over a group's second tile (its right quarter), or on the Pinned row's second tile
                    let gi = m.start_secs.iter().position(|x| x.key.starts_with(FOLDER) && x.ids.len() > 2);
                    let (key_i, on, fx) = match (kind, gi) {
                        ("-merge", _) | (_, None) => (pi, anchor(Hit::Tile(pi, 1)), 0.5),
                        (_, Some(gi)) => (gi, anchor(Hit::Tile(gi, 1)), 0.9),
                    };
                    let (x, y) = (on.x + on.w * fx, on.y + on.h * 0.55);
                    let sec = m.start_secs[key_i].clone();
                    let g = sec.grid.unwrap_or_default();
                    let hole = if key_i == pi { Some(0) } else { None };
                    let at = g.drop_at(x, y, hole, key_i == pi, DropAt::None);
                    let now = std::time::Instant::now();
                    let since = now.checked_sub(std::time::Duration::from_secs(1)).unwrap_or(now);
                    m.sdrag = Some(SDrag { id: it.0, name: it.1, src: Some(SEC_PINNED.to_string()), x0: x, y0: y, x, y, grab: (on.w * 0.5, on.h * 0.45), size: (on.w, on.h), moved: true, over: Some(sec.key.clone()), at, since, bar_at: None });
                    // every mark at its full size (the first draw fixed the resting values)
                    m.fx = Fx::default();
                    if m.start_edit {
                        m.fx.snap("st:edit", 1.0);
                    }
                }
                if m.ctx.is_some() || m.sdrag.is_some() {
                    cv.bitmap(&back_bmp, R::new(0.0, 0.0, w as f32, h as f32), 1.0);
                    draw_bar(&cv, &t, &mut m, &mut icons, &dock, &lay, s, Some(&blurred), Some(Hit::Start));
                    let _ = draw_start(&cv, &t, &mut m, &mut icons, w as f32, s, lay.apps_isl, Some(&blurred));
                }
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
                        let _ = draw_preview(&cv, &t, &mut m, &mut icons, d, anchor, w as f32, s, Some(Hit::Thumb(0)));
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
