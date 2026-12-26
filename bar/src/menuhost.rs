//! Between the bar and its Start menu: where the menu opens, what it is told, what it asks for.
//!
//! The menu (`crate::startmenu`) and its data (`rtbcore::startmenu`) know nothing of the bar. What they say comes from
//! a worker or from inside a call into the menu, so it waits in a queue and is handled on WM_MENU.
//!
//! Child module of `live`: it works on the bar's own state, on the UI thread.
use super::*;
use crate::startmenu::{self as menu, Look, Place, Tell};
use rtbcore::startmenu::service::Service;
use rtbcore::startmenu::{News, Snapshot};
use std::rc::Rc;

pub(super) const WM_MENU: u32 = WM_APP + 35;

enum Msg {
    News(News),
    Tell(Tell),
}

static QUEUE: Mutex<Vec<Msg>> = Mutex::new(vec![]);

thread_local! {
    static SERVICE: RefCell<Option<Rc<Service>>> = const { RefCell::new(None) };
    /// the last finished data (a lost graphics device makes the menu again)
    static LAST: RefCell<Option<Arc<Snapshot>>> = const { RefCell::new(None) };
    static LOOK: std::cell::Cell<Option<Look>> = const { std::cell::Cell::new(None) };
}

fn put(m: Msg) {
    if let Ok(mut q) = QUEUE.lock() {
        q.push(m);
    }
    let h = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(h), WM_MENU, WPARAM(0), LPARAM(0));
    }
}

fn service() -> Option<Rc<Service>> {
    SERVICE.with(|s| s.borrow().clone())
}

fn look(m: &Model) -> Look {
    Look { dark: m.dark(), accent: m.accent(), blur: blur_now(m.cfg.clear()), motion: settings::animations_on(), liquid: m.cfg.liquid }
}

/// Make the menu, hidden. `dry`: a test bar; nothing it is asked for is really done.
pub(super) fn start(dev: &'static Dev, m: &Model, dry: bool) {
    if service().is_none() {
        let s = Rc::new(Service::new(dry, |n| put(Msg::News(n))));
        SERVICE.with(|x| *x.borrow_mut() = Some(s));
    }
    make(dev, look(m));
    menu::set_bar_pins(m.cfg.pins.clone());
    CONF.set(None);
    follow_conf(m);
}

fn make(dev: &'static Dev, l: Look) {
    LOOK.set(Some(l));
    let act = |a| {
        if let Some(s) = service() {
            s.act(a);
        }
    };
    let files = |a| {
        if let Some(s) = service() {
            s.search_files(a);
        }
    };
    if let Err(e) = menu::create(dev, l, act, files, |t| put(Msg::Tell(t))) {
        taskbar::log(&format!("start menu: could not be made: {}", e.message()));
    }
}

/// The graphics device was lost: the menu is made again on the new one.
pub(super) fn remake(dev: &'static Dev, m: &Model) {
    if service().is_none() {
        return;
    }
    menu::destroy();
    make(dev, look(m));
    menu::set_bar_pins(m.cfg.pins.clone());
    CONF.set(None);
    follow_conf(m);
    if let Some(d) = LAST.with(|x| x.borrow().clone()) {
        menu::news(News::Data(d));
    }
}

/// Explorer came or started again: what it could not give before is read again.
pub(super) fn refresh() {
    if let Some(s) = service() {
        s.refresh();
    }
}

/// An app was started from the bar itself.
pub(super) fn started(id: &str) {
    if let Some(s) = service() {
        s.started(id);
    }
}

pub(super) fn stop() {
    menu::destroy();
    SERVICE.with(|s| *s.borrow_mut() = None);
}

thread_local! {
    static CONF: std::cell::Cell<Option<menu::BarConf>> = const { std::cell::Cell::new(None) };
}

/// The taskbar's settings as the menu's settings page shows them.
fn conf(m: &Model) -> menu::BarConf {
    let c = &m.cfg;
    let mut b = menu::BarConf { transp: c.transp as f32 / 100.0, strength: c.strength as f32 / 100.0, win_accent: m.status.accent.unwrap_or(0x4CC2FF), ..Default::default() };
    let mut put = |o: usize, v: u8| b.v[o] = v;
    put(0, match c.theme {
        ThemeMode::Auto => 0,
        ThemeMode::Dark => 1,
        ThemeMode::Light => 2,
    });
    // (0: Windows' own colour; one that is none of them: nothing is chosen)
    put(1, c.accent.map_or(0, |a| ACCENTS.iter().position(|x| *x == a).map_or(255, |i| i as u8 + 1)));
    put(12, c.left.min(2));
    put(37, if c.isl_pos[APPS].is_some() { 2 } else { c.isl_pos.iter().any(Option::is_some) as u8 });
    put(39, c.max_mode);
    put(44, c.icon_size.min(2));
    let x = &c.more;
    for (o, on) in [
        (2, c.meter),
        (3, c.meter_gpu),
        (7, m.ai_on),
        (8, true),
        (9, m.ai_gemini),
        (14, c.magnify),
        (20, c.meter_cpu),
        (21, c.meter_ram),
        (35, c.full),
        (36, c.apps_left),
        (40, c.show_desktop),
        (41, c.auto_hide),
        (42, c.full_top),
        (43, c.never_combine),
        (45, x.clock_12h),
        (46, x.clock_latin),
        (47, x.clock_greg),
        (48, x.clock_secs),
        (70, x.sign_notifs),
        (71, x.sign_usb),
        (72, x.sign_restart),
        (73, x.sign_print),
        (74, x.sign_dnd),
        (75, x.call_shows),
        (76, x.sign_media),
        (77, x.clip_list),
        (78, x.switcher),
        (79, x.codes),
        (80, x.shot_linger),
        (81, c.liquid),
        (90, m.ai_key),
    ] {
        put(o, on as u8);
    }
    b
}

/// The bar's settings changed: the menu's settings page is told (only what is new).
pub(super) fn follow_conf(m: &Model) {
    let c = conf(m);
    if CONF.get() != Some(c) {
        CONF.set(Some(c));
        menu::set_bar_conf(c);
    }
}

/// Light or dark, the accent colour, transparency or Windows' animations changed.
pub(super) fn follow_look(m: &Model) {
    let l = look(m);
    if LOOK.get().is_some_and(|x| x != l) {
        LOOK.set(Some(l));
        menu::set_look(l);
    }
}

/// WM_MENU: everything that was said since the last time, in order. Not inside `with_app`: the menu may answer at once.
pub(super) fn said() {
    let all = QUEUE.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    for m in all {
        match m {
            Msg::News(n) => {
                if let News::Data(d) = &n {
                    LAST.with(|x| *x.borrow_mut() = Some(d.clone()));
                }
                if let News::Failed { act, why } = &n {
                    taskbar::log(&format!("start menu: {act:?}: {why}"));
                }
                menu::news(n);
            }
            Msg::Tell(Tell::Opened) => {
                if let Some(s) = service() {
                    s.opened();
                }
                // (the settings page shows them: they may have been changed from outside)
                with_app(|a| {
                    a.m.ai_on = rtbcore::aiwall::enabled();
                    a.m.ai_key = rtbcore::aiwall::has_key();
                    a.m.ai_gemini = rtbcore::aiwall::use_gemini();
                    follow_conf(&a.m);
                });
            }
            Msg::Tell(Tell::Closed) => {
                // (it may stand open again already, on another bar: then that one stays)
                if !menu::is_open() {
                    with_app(|a| {
                        if a.menu_on.take().is_some() {
                            a.mark_page_buttons();
                            a.fold_check();
                        }
                    });
                }
            }
            Msg::Tell(Tell::Launched(id)) => {
                let at = with_app(|a| a.tile_on_screen(&id)).flatten();
                menu::fly_to(at);
            }
            Msg::Tell(Tell::Window(h)) => unsafe {
                let h = HWND(h as *mut _);
                if IsIconic(h).as_bool() {
                    let _ = ShowWindowAsync(h, SW_RESTORE);
                }
                SwitchToThisWindow(h, true);
            },
            Msg::Tell(Tell::Calendar) => {
                with_app(|a| {
                    let i = a.menu_on.unwrap_or(0);
                    a.open_panel(PanelKind::Calendar, i)
                });
            }
            Msg::Tell(Tell::BarOpt(o, v)) => {
                with_app(|a| a.set_option(o, v));
            }
            Msg::Tell(Tell::BarSlide(i, v)) => {
                with_app(|a| {
                    let p = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
                    if i == 0 {
                        // 0 % is solid: no blur behind any window (and back on above 0)
                        a.m.cfg.transp = p;
                        a.blur_changed();
                    } else {
                        a.m.cfg.strength = p;
                    }
                    a.m.cfg.save();
                    a.paint_all();
                });
            }
            Msg::Tell(Tell::PinBar(id, pin)) => {
                let updated = with_app(|a| {
                    if pin {
                        if !a.m.cfg.pins.iter().any(|p| p == &id) {
                            a.m.cfg.pins.push(id);
                            a.m.cfg.pins_set = true;
                            a.m.cfg.save();
                        }
                    } else if a.m.cfg.pins.iter().any(|p| p == &id) {
                        a.m.cfg.pins.retain(|p| p != &id);
                        a.m.cfg.pins_set = true;
                        a.m.cfg.save();
                    }
                    a.paint_all();
                    a.m.cfg.pins.clone()
                });
                if let Some(pins) = updated {
                    menu::set_bar_pins(pins);
                }
            }
        }
    }
}

impl App {
    /// The magnifier: the menu opens as a search of everything, or closes.
    pub(super) fn search_menu(&mut self, i: usize, key: bool) {
        if menu::is_open() && self.menu_on == Some(i) && !menu::is_seeking() {
            return menu::seek();
        }
        self.menu(i, key, true);
    }
    /// The Start button, the Windows key: the menu opens on this bar, or closes.
    pub(super) fn toggle_menu(&mut self, i: usize, key: bool) {
        self.menu(i, key, false);
    }
    /// The taskbar's settings are a page of the Start menu; the same button again closes it. `tab`: a part of the page.
    /// While the bar is switched off there is no menu, only a small window to switch it on.
    pub(super) fn settings_menu(&mut self, i: usize, tab: Option<usize>) {
        if self.m.standalone {
            return self.open_panel(PanelKind::Settings, i);
        }
        if menu::is_open() && self.menu_on != Some(i) {
            menu::close_to_move();
        } else if menu::is_settings() && tab.is_none() {
            return menu::close();
        }
        let Some(place) = self.menu_place(i) else { return };
        self.unfocus_bar();
        self.menu_on = Some(i);
        menu::set_bar_pins(self.m.cfg.pins.clone());
        self.reveal(i, APPS);
        menu::open_settings(place, tab);
        self.close_panel();
        self.fold_check();
    }
    fn menu(&mut self, i: usize, key: bool, search: bool) {
        let here = self.menu_on == Some(i);
        if menu::is_open() {
            if here {
                menu::close();
                return;
            }
            menu::close_to_move();
        }
        let Some(place) = self.menu_place(i) else { return };
        self.unfocus_bar();
        self.menu_on = Some(i);
        menu::set_bar_pins(self.m.cfg.pins.clone());
        // the island comes out first: the menu grows out of its button
        self.reveal(i, APPS);
        if search { menu::open_search(place, key) } else { menu::open(place, key) }
        self.close_panel();
        self.fold_check();
    }

    fn menu_place(&self, i: usize) -> Option<Place> {
        let b = self.bars.get(i)?;
        let (ox, oy) = b.origin;
        let on = |r: R| RECT { left: ox + r.x.round() as i32, top: oy + r.y.round() as i32, right: ox + r.r().round() as i32, bottom: oy + r.b().round() as i32 };
        // it stands over the middle of the whole island, not over the Start button in it
        let isl = on(b.lay.rest[APPS]);
        let mon = b.mon.rect;
        let mut work = mon;
        match b.lay.edge[APPS] {
            Edge::Bottom => work.bottom = isl.top,
            Edge::Top => work.top = isl.bottom,
            Edge::Left => work.left = isl.right,
            Edge::Right => work.right = isl.left,
        }
        Some(Place { mon, work, scale: b.mon.scale(), start: isl })
    }

    /// The tile of an app on the bar the menu is (or was) open on.
    fn tile_on_screen(&self, id: &str) -> Option<RECT> {
        let b = self.bars.get(self.menu_on.unwrap_or(0))?;
        let app = self.m.apps.iter().find(|a| a.id == id).map(|a| a.group_key());
        let d = b.dock.iter().position(|d| d.app_id.as_deref() == Some(id) || app.as_deref() == Some(d.key.as_str()))?;
        let r = b.lay.rest_hit(Hit::Dock(d))?;
        let (ox, oy) = b.origin;
        Some(RECT { left: ox + r.x.round() as i32, top: oy + r.y.round() as i32, right: ox + r.r().round() as i32, bottom: oy + r.b().round() as i32 })
    }
}
