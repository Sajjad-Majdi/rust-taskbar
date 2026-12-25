//! Real (OLE) drag and drop for the apps island.
//!
//! - In: a file, folder, shortcut or program dragged from the desktop or an Explorer window onto the apps island is
//!   pinned at the drop place. The mark and the sliding tiles are the ones the in-bar reorder uses (`m.dock_drop`).
//!   A shortcut or program of a known app pins that app; anything else is pinned by its path (`PATH_PIN`).
//! - Out: a pinned icon carried off the island becomes a real drag with a shell data object. Dropped on the
//!   desktop or in a folder, Windows makes a shortcut there and the pin goes (a move). Dropped on nothing, the pin
//!   goes as before. Dropped back on the bar, it takes the place under the pointer. Esc: nothing changes.
//!
//! Child module of `live` (it works on the bar's own state). All of it runs on the UI thread. DoDragDrop runs its
//! own message loop, so it is never called while the app is borrowed (`with_app`).
use super::*;
use std::cell::{Cell, RefCell};
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::*;
use windows::core::{HRESULT, Ref, implement};

thread_local! {
    /// drop targets by window (kept so a test can call them, and to let go of them with the window)
    static TARGETS: RefCell<Vec<(isize, IDropTarget)>> = const { RefCell::new(Vec::new()) };
    /// a pinned icon has just left the island: (bar, its pin id). `drag_out` takes it.
    static LEFT: RefCell<Option<(usize, String)>> = const { RefCell::new(None) };
    /// the pin our own drag carries now (it may come back onto the bar)
    static OWN: RefCell<Option<String>> = const { RefCell::new(None) };
    /// the carried pin's island on the screen and how far counts as pulled away (while our drag runs)
    static KEEP: Cell<Option<(R, f32)>> = const { Cell::new(None) };
    /// a bar of ours takes the drop where the pointer is now
    static OVER: Cell<bool> = const { Cell::new(false) };
    /// our own drag ended on our bar
    static CAME_BACK: Cell<bool> = const { Cell::new(false) };
    /// a pin whose data object could not be made: it keeps the plain in-bar drag
    static NO_OLE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// RAII guard for OLE on the UI thread (calls OleUninitialize on drop).
pub struct OleGuard(bool);

impl Drop for OleGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { OleUninitialize() };
        }
    }
}

/// OLE on the UI thread (COM is already apartment-threaded there; drag and drop needs OleInitialize).
pub fn init() -> OleGuard {
    let ok = unsafe { OleInitialize(None).is_ok() };
    OleGuard(ok)
}

/// A bar window takes drops.
pub fn register(h: HWND) {
    let t: IDropTarget = Target { hwnd: h.0 as isize, files: Cell::new(false) }.into();
    if unsafe { RegisterDragDrop(h, &t) }.is_ok() {
        TARGETS.with(|v| v.borrow_mut().push((h.0 as isize, t)));
    }
}

/// A preview window takes file drops (hover activates the target window; drop hands files to that window's app).
pub fn register_preview(h: HWND) {
    let t: IDropTarget = PreviewTarget { hwnd: h.0 as isize, files: Cell::new(false) }.into();
    if unsafe { RegisterDragDrop(h, &t) }.is_ok() {
        TARGETS.with(|v| v.borrow_mut().push((h.0 as isize, t)));
    }
}

/// Pure routing decision for an external file drop on the bar (never pins when dropped over a running app).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarDrop {
    HandToApp(usize, usize),
    Pin,
    None,
}

pub fn classify_bar_drop(own_drag: bool, running_hit: Option<(usize, usize)>, has_pin_slot: bool) -> BarDrop {
    if !own_drag {
        if let Some((bar, i)) = running_hit {
            return BarDrop::HandToApp(bar, i);
        }
    }
    if has_pin_slot { BarDrop::Pin } else { BarDrop::None }
}

/// A program that hosts other things (file manager, shell, terminal, script runner): a file on its command line is
/// opened or run, not viewed, so a drop on its button only brings it forward.
fn is_host_program(exe: &str) -> bool {
    let l = exe.to_lowercase();
    let name = l.rsplit(['\\', '/']).next().unwrap_or(&l);
    let stem = name.strip_suffix(".exe").unwrap_or(name);
    const HOSTS: [&str; 33] = ["explorer", "cmd", "powershell", "pwsh", "windowsterminal", "wt", "conhost", "openconsole", "mintty", "bash", "git-bash", "sh", "wsl", "conemu", "conemu64", "alacritty", "wezterm-gui", "tabby", "node", "deno", "bun", "ruby", "rubyw", "perl", "php", "java", "javaw", "wscript", "cscript", "mshta", "rundll32", "py", "pyw"];
    // python.exe, pythonw.exe, python3.13.exe
    HOSTS.contains(&stem) || (name.ends_with(".exe") && stem.starts_with("python"))
}

/// Hand dropped files to a running application executable off the UI thread (never blocks, never pins).
fn hand_files_to_app(exe: String, paths: Vec<String>) {
    // a test copy starts nothing
    if exe.is_empty() || paths.is_empty() || std::env::var_os("RTB_SELFTEST").is_some() {
        return;
    }
    std::thread::spawn(move || {
        // "aumid:<id>": a Store app
        let r = match exe.strip_prefix("aumid:") {
            Some(id) => {
                let _c = rtbcore::util::Com::init();
                rtbcore::apps::open_files_with(id, &paths)
            }
            None => std::process::Command::new(&exe).args(&paths).spawn().map(|_| ()).map_err(|e| e.to_string()),
        };
        if let Err(e) = r {
            rtbcore::taskbar::log(&format!("files for {exe}: {e}"));
        }
    });
}

/// Reorder unpinned running dock items according to session order `run_order` (pinned items stay first).
pub fn apply_run_order(dock: &mut [DockItem], order: &[String]) {
    if order.is_empty() {
        return;
    }
    let split = dock.iter().position(|d| !d.pinned).unwrap_or(dock.len());
    let unpinned = &mut dock[split..];
    unpinned.sort_by_key(|d| order.iter().position(|k| k == &d.key).unwrap_or(usize::MAX));
}

/// Move unpinned running dock item `key` to `target_key`'s slot in `order`.
pub fn move_run_item(dock: &[DockItem], order: &mut Vec<String>, key: &str, target_key: &str) {
    if key == target_key {
        return;
    }
    // Seed order with all current unpinned keys so relative order stays stable
    for d in dock.iter().filter(|d| !d.pinned) {
        if !order.contains(&d.key) {
            order.push(d.key.clone());
        }
    }
    if let (Some(from), Some(to)) = (order.iter().position(|k| k == key), order.iter().position(|k| k == target_key)) {
        if from != to {
            let v = order.remove(from);
            order.insert(to, v);
        }
    }
}

/// Before the window goes.
pub fn revoke(h: HWND) {
    unsafe {
        let _ = RevokeDragDrop(h);
    }
    TARGETS.with(|v| v.borrow_mut().retain(|x| x.0 != h.0 as isize));
}

// ---------------------------------------------------------------------------------------------------------------
// what a dropped thing pins

/// File paths in a data object (CF_HDROP).
pub fn paths_of(data: &IDataObject) -> Vec<String> {
    let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    let mut out = vec![];
    unsafe {
        let Ok(mut med) = data.GetData(&fmt) else { return out };
        let drop = HDROP(med.u.hGlobal.0);
        let n = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut b = vec![0u16; len + 1];
            let got = DragQueryFileW(drop, i, Some(&mut b)) as usize;
            out.push(String::from_utf16_lossy(&b[..got.min(len)]));
        }
        ReleaseStgMedium(&mut med);
    }
    out
}

fn has_files(data: &IDataObject) -> bool {
    let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0 as u32, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    unsafe { data.QueryGetData(&fmt) == S_OK }
}

/// The pin for a dropped path: the app it is (a program of a known app, or a shortcut to one), else the path.
pub fn pin_for(path: &str, apps: &[apps::App]) -> String {
    let lower = path.to_lowercase();
    let program = if lower.ends_with(".lnk") { apps::lnk_target(path) } else if lower.ends_with(".exe") { Some(path.to_string()) } else { None };
    if let Some(p) = program {
        if let Some(a) = apps.iter().find(|a| !a.path.is_empty() && a.path.eq_ignore_ascii_case(&p)) {
            return a.id.clone();
        }
    }
    format!("{PATH_PIN}{path}")
}

/// Put `ids` into the pins before the pin `before` (None: at the end), each once.
pub fn insert_pins(pins: &mut Vec<String>, ids: &[String], before: Option<&str>) {
    pins.retain(|p| !ids.contains(p));
    let mut at = before.and_then(|b| pins.iter().position(|p| p == b)).unwrap_or(pins.len());
    for id in ids {
        if !pins.contains(id) {
            pins.insert(at, id.clone());
            at += 1;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// in: the drop target of a bar window

impl App {
    /// A drag over the bar window `h` at a screen point: the place among the pins it would take (the pinned item
    /// it lands before, None = after the last), and the mark's x. None: not over the apps island.
    fn dnd_place(&self, h: HWND, sx: i32, sy: i32, carried: Option<&str>) -> Option<(usize, Option<String>, f32)> {
        let (bar, ox, oy) = self.bar_of(h)?;
        let mut p = POINT { x: sx, y: sy };
        unsafe {
            let _ = ScreenToClient(h, &mut p);
        }
        let (x, y) = (p.x as f32 + ox, p.y as f32 + oy);
        let b = &self.bars[bar];
        let s = b.mon.scale();
        if !b.lay.apps_zone(4.0 * s, 14.0 * s).has(x, y) {
            return None;
        }
        let pinned: Vec<(R, String)> = b
            .lay
            .hits
            .iter()
            .filter_map(|(r, hit)| match hit {
                Hit::Dock(i) => b.dock.get(*i).filter(|d| d.pinned && d.app_id.as_deref() != carried).and_then(|d| d.app_id.clone()).map(|id| (*r, id)),
                _ => None,
            })
            .collect();
        let rects: Vec<R> = pinned.iter().map(|p| p.0).collect();
        let (at, mark) = b.lay.pin_slot(&rects, x, y, s);
        Some((bar, pinned.get(at).map(|(_, id)| id.clone()), mark))
    }

    /// Check if an external file drag is hovering over the middle of a running dock app icon (to bring its window
    /// to the front after 550 ms, just like Windows' taskbar).
    fn dnd_running_dock(&self, h: HWND, sx: i32, sy: i32) -> Option<(usize, usize)> {
        let (bar, ox, oy) = self.bar_of(h)?;
        let mut p = POINT { x: sx, y: sy };
        unsafe {
            let _ = ScreenToClient(h, &mut p);
        }
        let (x, y) = (p.x as f32 + ox, p.y as f32 + oy);
        let b = &self.bars[bar];
        let av = b.lay.edge[APPS].vertical();
        for (r, hit) in &b.lay.hits {
            if let Hit::Dock(i) = *hit {
                // middle 72% of the tile activates the window; outer edges stay available for pin insertion
                let core = if av { r.inset(0.0, r.h * 0.14) } else { r.inset(r.w * 0.14, 0.0) };
                if core.has(x, y) && b.dock.get(i).is_some_and(|d| !d.windows.is_empty()) {
                    return Some((bar, i));
                }
            }
        }
        None
    }

    /// Resolve executable path for a running dock item (app path or first running window's exe).
    fn running_exe(&self, bar: usize, i: usize) -> Option<String> {
        let d = self.bars.get(bar)?.dock.get(i)?;
        if let Some(id) = &d.app_id {
            if let Some(p) = self.m.apps.iter().find(|a| &a.id == id && !a.path.is_empty()).map(|a| a.path.clone()) {
                return Some(p);
            }
            if let Some(p) = id.strip_prefix(PATH_PIN) {
                let resolved = crate::model::pin_exe(p);
                if std::path::Path::new(&resolved).is_file() && !resolved.to_lowercase().ends_with(".lnk") {
                    return Some(resolved);
                }
            }
            if self.m.apps.iter().any(|a| &a.id == id && a.packaged) {
                return Some(format!("aumid:{id}"));
            }
        }
        d.windows
            .iter()
            .find_map(|&hw| self.m.windows.iter().find(|w| w.hwnd == hw && !w.exe.is_empty()).map(|w| w.exe.clone()))
    }

    /// Show (or take away) the drop mark. Returns the DROPEFFECT to display.
    fn dnd_over(&mut self, h: HWND, sx: i32, sy: i32, carried: Option<&str>) -> DROPEFFECT {
        // a drag at the apps island's handle brings the island out; the drag (or the pointer in it) keeps it out
        if let Some((bar, ox, oy)) = self.bar_of(h) {
            let mut p = POINT { x: sx, y: sy };
            unsafe {
                let _ = ScreenToClient(h, &mut p);
            }
            let s = self.bars[bar].mon.scale();
            let z = if self.bars[bar].lay.edge[APPS].vertical() { self.bars[bar].lay.isl(APPS).inset(-14.0 * s, -4.0 * s) } else { self.bars[bar].lay.isl(APPS).inset(-4.0 * s, -14.0 * s) };
            if z.has(p.x as f32 + ox, p.y as f32 + oy) {
                self.reveal(bar, APPS);
            }
        }
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        // External file dragged over a running app: highlight, hover raises it (550 ms), dropping hands files to it (never pins!)
        if carried.is_none() {
            if let Some(target) = self.dnd_running_dock(h, sx, sy) {
                let changed = self.m.dnd_hover_dock != Some(target) || self.m.dock_drop.is_some();
                self.m.dock_drop = None;
                if self.m.dnd_hover_dock != Some(target) {
                    self.m.dnd_hover_dock = Some(target);
                    unsafe {
                        SetTimer(Some(main), T_DND_HOVER, 550, None);
                    }
                }
                if changed {
                    self.paint_all();
                }
                return DROPEFFECT_COPY;
            }
        }
        let mut dirty = false;
        if self.m.dnd_hover_dock.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(main), T_DND_HOVER);
            }
            dirty = true;
        }
        let place = self.dnd_place(h, sx, sy, carried);
        let mark = place.as_ref().map(|p| p.2);
        if self.m.dock_drop != mark {
            self.m.dock_drop = mark;
            start_anim();
            dirty = true;
        }
        if dirty {
            self.paint_all();
        }
        if place.is_some() { DROPEFFECT_LINK } else { DROPEFFECT_NONE }
    }

    fn dnd_leave(&mut self) {
        let mut dirty = self.m.dock_drop.take().is_some();
        if self.m.dnd_hover_dock.take().is_some() {
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = KillTimer(Some(main), T_DND_HOVER);
            }
            dirty = true;
        }
        if dirty {
            self.paint_all();
        }
    }

    /// Dropped on bar: hand files to a running app if dropped on one (never pinning!), else pin at the drop slot.
    fn dnd_drop(&mut self, h: HWND, sx: i32, sy: i32, paths: &[String], carried: Option<&str>) -> DROPEFFECT {
        let prev_hover = self.m.dnd_hover_dock.take();
        if prev_hover.is_some() {
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = KillTimer(Some(main), T_DND_HOVER);
            }
        }
        let running_hit = if carried.is_none() { self.dnd_running_dock(h, sx, sy).or(prev_hover) } else { None };
        let place = self.dnd_place(h, sx, sy, carried);
        self.m.dock_drop = None;
        let effect = match classify_bar_drop(carried.is_some(), running_hit, place.is_some()) {
            BarDrop::HandToApp(bar, i) => {
                // Raise the app window and pass the dropped files to it — never pin!
                let wins = self.bars.get(bar).and_then(|b| b.dock.get(i)).map(|d| d.windows.clone()).unwrap_or_default();
                let host = self.m.windows.iter().any(|w| wins.contains(&w.hwnd) && is_host_program(&w.exe));
                if let Some(&hw) = wins.get(newest_used(&wins, &self.m.windows)) {
                    let target = HWND(hw as *mut _);
                    unsafe {
                        if IsIconic(target).as_bool() {
                            let _ = ShowWindowAsync(target, SW_RESTORE);
                        }
                        if !IsHungAppWindow(target).as_bool() {
                            force_foreground(target);
                        }
                    }
                }
                if let Some(exe) = self.running_exe(bar, i).filter(|e| !host && !is_host_program(e)) {
                    hand_files_to_app(exe, paths.to_vec());
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                }
            }
            BarDrop::Pin => {
                let ids: Vec<String> = if carried.is_some() {
                    paths.to_vec()
                } else {
                    paths.iter().map(|p| pin_for(p, &self.m.apps)).collect()
                };
                match place {
                    Some((_, before, _)) if !ids.is_empty() => {
                        insert_pins(&mut self.m.cfg.pins, &ids, before.as_deref());
                        self.m.cfg.pins_set = true;
                        self.m.cfg.save();
                        DROPEFFECT_LINK
                    }
                    _ => DROPEFFECT_NONE,
                }
            }
            BarDrop::None => DROPEFFECT_NONE,
        };
        start_anim();
        self.paint_all();
        effect
    }

    /// External file drag over a preview window: highlight the hovered window card and raise it after 450 ms.
    fn dnd_preview_over(&mut self, h: HWND, sx: i32, sy: i32) -> DROPEFFECT {
        let Some(p) = self.panel.as_mut().filter(|p| p.surf.hwnd == h) else { return DROPEFFECT_NONE };
        let PanelKind::Preview(dock_i) = p.kind else { return DROPEFFECT_NONE };
        let bar = p.bar;
        let mut pt = POINT { x: sx, y: sy };
        unsafe {
            let _ = ScreenToClient(h, &mut pt);
        }
        let (x, y) = (pt.x as f32 + p.rect.x, pt.y as f32 + p.rect.y);
        let hit = p.hits.iter().find(|(r, hh)| matches!(hh, Hit::Thumb(_)) && r.has(x, y)).map(|(_, hh)| *hh);
        let hw = hit.and_then(|hh| match hh {
            Hit::Thumb(k) => self.bars.get(bar).and_then(|b| b.dock.get(dock_i)).and_then(|d| d.windows.get(k).copied()),
            _ => None,
        });
        let changed = p.hover != hit;
        p.hover = hit;
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        if self.m.dnd_hover_preview != hw {
            self.m.dnd_hover_preview = hw;
            unsafe {
                if hw.is_some() {
                    SetTimer(Some(main), T_DND_HOVER, 450, None);
                } else {
                    let _ = KillTimer(Some(main), T_DND_HOVER);
                }
            }
        }
        if changed {
            self.paint_panel();
        }
        if hw.is_some() { DROPEFFECT_COPY } else { DROPEFFECT_NONE }
    }

    fn dnd_preview_leave(&mut self) {
        if self.m.dnd_hover_preview.take().is_some() {
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = KillTimer(Some(main), T_DND_HOVER);
            }
        }
    }

    /// External file dropped onto a preview card: raise that window and hand files to its app (never pins).
    fn dnd_preview_drop(&mut self, h: HWND, sx: i32, sy: i32, paths: &[String]) -> DROPEFFECT {
        let _ = self.dnd_preview_over(h, sx, sy);
        let hw = self.m.dnd_hover_preview.take();
        let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
        unsafe {
            let _ = KillTimer(Some(main), T_DND_HOVER);
        }
        let Some(hw) = hw else { return DROPEFFECT_NONE };
        let exe = self
            .m
            .windows
            .iter()
            .find(|w| w.hwnd == hw)
            .and_then(|w| {
                if !w.aumid.is_empty() {
                    Some(format!("aumid:{}", w.aumid))
                } else if !w.exe.is_empty() && !w.exe.to_lowercase().ends_with("applicationframehost.exe") {
                    Some(w.exe.clone())
                } else {
                    None
                }
            })
            .or_else(|| {
                let (bar, i) = self.panel.as_ref().and_then(|p| match p.kind { PanelKind::Preview(i) => Some((p.bar, i)), _ => None })?;
                self.running_exe(bar, i)
            });
        let host = self.m.windows.iter().any(|w| w.hwnd == hw && is_host_program(&w.exe));
        let exe = exe.filter(|e| !host && !is_host_program(e));
        self.close_panel();
        let target = HWND(hw as *mut _);
        unsafe {
            if IsIconic(target).as_bool() {
                let _ = ShowWindowAsync(target, SW_RESTORE);
            }
            if !IsHungAppWindow(target).as_bool() {
                force_foreground(target);
            }
        }
        if let Some(exe) = exe {
            hand_files_to_app(exe, paths.to_vec());
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }

    /// While a pinned icon is carried along the bar: has it left the island? Then the real drag takes over
    /// (`drag_out`, called by the window procedure once the app is free again).
    pub(super) fn dnd_left(&mut self, bar: usize, id: &str, x: f32, y: f32) -> bool {
        let b = &self.bars[bar];
        let s = b.mon.scale();
        if b.lay.apps_zone(6.0 * s, 20.0 * s).has(x, y) || NO_OLE.with(|n| n.borrow().as_deref() == Some(id)) {
            return false;
        }
        LEFT.with(|l| *l.borrow_mut() = Some((bar, id.to_string())));
        true
    }
}

#[implement(IDropTarget)]
struct Target {
    hwnd: isize,
    /// the drag over us holds files (or is our own pin)
    files: Cell<bool>,
}

impl Target {
    fn over(&self, pt: &POINTL, effect: *mut DROPEFFECT) {
        let own = OWN.with(|o| o.borrow().clone());
        let h = HWND(self.hwnd as *mut _);
        let eff = if self.files.get() {
            with_app(|a| a.dnd_over(h, pt.x, pt.y, own.as_deref())).unwrap_or(DROPEFFECT_NONE)
        } else {
            DROPEFFECT_NONE
        };
        OVER.set(eff != DROPEFFECT_NONE);
        if !effect.is_null() {
            unsafe { *effect = eff };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let own = OWN.with(|o| o.borrow().is_some());
        self.files.set(own || data.as_ref().is_some_and(has_files));
        self.over(pt, effect);
        Ok(())
    }
    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.over(pt, effect);
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        OVER.set(false);
        with_app(|a| a.dnd_leave());
        Ok(())
    }
    fn Drop(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let h = HWND(self.hwnd as *mut _);
        let own = OWN.with(|o| o.borrow().clone());
        let eff = match &own {
            // our own pin came back: it takes the new place
            Some(id) => with_app(|a| a.dnd_drop(h, pt.x, pt.y, std::slice::from_ref(id), Some(id.as_str()))).unwrap_or(DROPEFFECT_NONE),
            None => {
                let paths = data.as_ref().map(paths_of).unwrap_or_default();
                with_app(|a| a.dnd_drop(h, pt.x, pt.y, &paths, None)).unwrap_or(DROPEFFECT_NONE)
            }
        };
        if own.is_some() && eff != DROPEFFECT_NONE {
            CAME_BACK.set(true);
        }
        if !effect.is_null() {
            unsafe { *effect = eff };
        }
        Ok(())
    }
}

#[implement(IDropTarget)]
struct PreviewTarget {
    hwnd: isize,
    files: Cell<bool>,
}

impl PreviewTarget {
    fn over(&self, pt: &POINTL, effect: *mut DROPEFFECT) {
        let h = HWND(self.hwnd as *mut _);
        let eff = if self.files.get() {
            with_app(|a| a.dnd_preview_over(h, pt.x, pt.y)).unwrap_or(DROPEFFECT_NONE)
        } else {
            DROPEFFECT_NONE
        };
        if !effect.is_null() {
            unsafe { *effect = eff };
        }
    }
}

impl IDropTarget_Impl for PreviewTarget_Impl {
    fn DragEnter(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.files.set(data.as_ref().is_some_and(has_files));
        self.over(pt, effect);
        Ok(())
    }
    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.over(pt, effect);
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        with_app(|a| a.dnd_preview_leave());
        Ok(())
    }
    fn Drop(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let h = HWND(self.hwnd as *mut _);
        let paths = data.as_ref().map(paths_of).unwrap_or_default();
        let eff = with_app(|a| a.dnd_preview_drop(h, pt.x, pt.y, &paths)).unwrap_or(DROPEFFECT_NONE);
        if !effect.is_null() {
            unsafe { *effect = eff };
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// out: a pinned icon dragged off the bar

#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, esc: windows::core::BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if esc.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            // let go only a little off the island: nothing happens (no shortcut on the desktop, the pin stays)
            if !OVER.get() && released_near() { DRAGDROP_S_CANCEL } else { DRAGDROP_S_DROP }
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Is the pointer still close to the island the carried pin came from?
fn released_near() -> bool {
    let mut pt = POINT::default();
    KEEP.get().is_some_and(|(isl, d)| unsafe { GetCursorPos(&mut pt) }.is_ok() && !crate::model::pulled_away(isl, pt.x as f32, pt.y as f32, d))
}

/// The shell's own data object of a pin: the app (an item of the Apps folder) or the pinned file / folder.
/// Windows makes a shortcut from it where it is dropped (only "link" is offered).
pub fn data_object(id: &str) -> Option<IDataObject> {
    let name = match id.strip_prefix(PATH_PIN) {
        Some(p) => p.to_string(),
        None => format!("shell:AppsFolder\\{id}"),
    };
    let w = util::wide(&name);
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        item.BindToHandler(None, &BHID_DataObject).ok()
    }
}

/// The icon that follows the pointer (the shell draws it; 32-bit, premultiplied).
fn drag_image(data: &IDataObject, id: &str, px: u32) {
    let name = match id.strip_prefix(PATH_PIN) {
        Some(p) => p.to_string(),
        None => format!("shell:AppsFolder\\{id}"),
    };
    let Some(img) = icons::shell_icon(&name, px) else { return };
    unsafe {
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: img.w as i32, biHeight: -(img.h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
        if bits.is_null() {
            let _ = DeleteObject(bmp.into());
            return;
        }
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (img.w * img.h * 4) as usize);
        for (d, s) in dst.chunks_exact_mut(4).zip(img.px.chunks_exact(4)) {
            let a = s[3] as u32;
            d[0] = (s[0] as u32 * a / 255) as u8;
            d[1] = (s[1] as u32 * a / 255) as u8;
            d[2] = (s[2] as u32 * a / 255) as u8;
            d[3] = s[3];
        }
        let shdi = SHDRAGIMAGE { sizeDragImage: SIZE { cx: img.w as i32, cy: img.h as i32 }, ptOffset: POINT { x: img.w as i32 / 2, y: img.h as i32 / 2 }, hbmpDragImage: bmp, crColorKey: COLORREF(0xFFFF_FFFF) };
        let helper: windows::core::Result<IDragSourceHelper> = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER);
        // the helper owns the bitmap when it takes it
        if helper.and_then(|h| h.InitializeFromBitmap(&shdi, data)).is_err() {
            let _ = DeleteObject(bmp.into());
        }
    }
}

/// How a drag out ended.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Out {
    /// Esc: nothing changes
    Cancelled,
    /// back on our bar: the pin took its new place there
    CameBack,
    /// a shortcut was made where it was dropped, or it was dropped on nothing: the pin goes
    Gone,
}

fn out_result(hr: HRESULT, came_back: bool) -> Out {
    if came_back {
        Out::CameBack
    } else if hr == DRAGDROP_S_DROP {
        Out::Gone
    } else {
        Out::Cancelled
    }
}

/// Run the real drag for the pin that just left the island (no-op when none did). `h`: the bar window that had the
/// mouse. Called from the window procedure with the app NOT borrowed: DoDragDrop pumps messages until the drop.
pub fn drag_out(h: HWND) {
    let Some((bar, id)) = LEFT.with(|l| l.borrow_mut().take()) else { return };
    let Some(data) = data_object(&id) else {
        // no shell item (the file is gone): the plain in-bar drag goes on, dropping above the bar unpins
        NO_OLE.with(|n| *n.borrow_mut() = Some(id));
        return;
    };
    // the in-bar drag ends here; its tile stays away while the icon is out
    let px = with_app(|a| {
        a.drag_pin = None;
        a.m.ddrag = Some((id.clone(), f32::NAN, true));
        a.paint_bar(bar);
        let b = &a.bars[bar];
        let r = b.lay.rest[APPS];
        KEEP.set(Some((R { x: b.origin.0 as f32 + r.x, y: b.origin.1 as f32 + r.y, ..r }, crate::model::PULL_AWAY * b.mon.scale())));
        OVER.set(false);
        a.bars[bar].lay.icon().round() as u32
    })
    .unwrap_or(32);
    unsafe {
        let _ = ReleaseCapture();
    }
    drag_image(&data, &id, px.max(16));
    let src: IDropSource = Source.into();
    OWN.with(|o| *o.borrow_mut() = Some(id.clone()));
    CAME_BACK.set(false);
    let mut effect = DROPEFFECT_NONE;
    let hr = unsafe { DoDragDrop(&data, &src, DROPEFFECT_LINK, &mut effect) };
    OWN.with(|o| *o.borrow_mut() = None);
    KEEP.set(None);
    let out = out_result(hr, CAME_BACK.get());
    with_app(|a| a.dnd_out_done(bar, &id, out));
    let _ = h;
}

impl App {
    fn dnd_out_done(&mut self, bar: usize, id: &str, out: Out) {
        self.drag_pin = None;
        self.m.ddrag = None;
        self.m.dock_drop = None;
        // let go only a little off its island: the pin stays
        let near = self.bars.get(bar).is_some_and(|b| {
            let mut pt = POINT::default();
            let (x, y) = unsafe {
                if GetCursorPos(&mut pt).is_err() {
                    return false;
                }
                ((pt.x - b.origin.0) as f32, (pt.y - b.origin.1) as f32)
            };
            !crate::model::pulled_away(b.lay.rest[APPS], x, y, crate::model::PULL_AWAY * b.mon.scale())
        });
        if out == Out::Gone && !near {
            self.m.cfg.pins.retain(|p| p != id);
            self.m.cfg.pins_set = true;
            self.m.cfg.save();
        }
        start_anim();
        self.paint_all();
    }
}

/// A new in-bar drag starts: forget the pin that could not leave.
pub fn reset() {
    NO_OLE.with(|n| *n.borrow_mut() = None);
    LEFT.with(|l| *l.borrow_mut() = None);
}

// ---------------------------------------------------------------------------------------------------------------
// test on a hidden desktop (RTB_DND_TEST = a folder with things to drop): drives the registered drop target of the
// apps island with real shell data objects and writes what happened to dnd-test.log in the data folder

fn test_log(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(util::data_dir().join("dnd-test.log")) {
        let _ = writeln!(f, "{line}");
    }
}

pub fn selftest() {
    let Ok(dir) = std::env::var("RTB_DND_TEST") else { return };
    // the apps island's window, and screen points: on the island's first pinned tile, after its last one, off it
    let Some((h, on_first, at_end, off)) = with_app(|a| {
        let b = a.bars.first()?;
        let s = b.mon.scale();
        let isl = b.lay.apps_isl;
        let win = b.isl.iter().find(|w| w.rect.has(isl.cx(), isl.cy()))?;
        let pinned: Vec<R> = b.lay.hits.iter().filter_map(|(r, hit)| match hit {
            Hit::Dock(i) if b.dock.get(*i).is_some_and(|d| d.pinned) => Some(*r),
            _ => None,
        }).collect();
        let scr = |x: f32, y: f32| {
            let mut p = POINT { x: (x - win.rect.x) as i32, y: (y - win.rect.y) as i32 };
            unsafe {
                let _ = ClientToScreen(win.surf.hwnd, &mut p);
            }
            POINTL { x: p.x, y: p.y }
        };
        let first = pinned.first().map(|r| scr(r.x + 2.0, r.cy())).unwrap_or(scr(isl.cx(), isl.cy()));
        Some((win.surf.hwnd, first, scr(isl.r() - 2.0 * s, isl.cy()), scr(isl.x, isl.y - 200.0 * s)))
    })
    .flatten() else {
        test_log("no apps island");
        return;
    };
    let pins = || with_app(|a| a.m.cfg.pins.clone()).unwrap_or_default();
    let Some(target) = TARGETS.with(|v| v.borrow().iter().find(|x| x.0 == h.0 as isize).map(|x| x.1.clone())) else {
        test_log("the apps island has no drop target");
        return;
    };
    test_log(&format!("pins at start: {:?}", pins()));
    let drop_at = |name: &str, pt: POINTL| -> Option<DROPEFFECT> {
        let data = data_object(&format!("{PATH_PIN}{dir}\\{name}"))?;
        let mut eff = DROPEFFECT_LINK;
        unsafe {
            target.DragEnter(&data, MK_LBUTTON, pt, &mut eff).ok()?;
            let mark = with_app(|a| a.m.dock_drop).flatten();
            test_log(&format!("over with {name}: effect {} mark {:?}", eff.0, mark.map(|x| x.round())));
            let mut eff2 = DROPEFFECT_LINK;
            target.Drop(&data, MODIFIERKEYS_FLAGS(0), pt, &mut eff2).ok()?;
            Some(eff2)
        }
    };
    // 1. a folder dropped after the last pin, a file dropped on the first pin's left half (it goes first)
    let e1 = drop_at("Dropped folder", at_end);
    test_log(&format!("folder dropped at the end: effect {:?}; pins {:?}", e1.map(|e| e.0), pins()));
    let e2 = drop_at("note.txt", on_first);
    test_log(&format!("file dropped on the first tile: effect {:?}; pins {:?}", e2.map(|e| e.0), pins()));
    // 2. over, then away: the mark goes and nothing is pinned
    if let Some(data) = data_object(&format!("{PATH_PIN}{dir}\\note.txt")) {
        let mut eff = DROPEFFECT_LINK;
        unsafe {
            let _ = target.DragEnter(&data, MK_LBUTTON, off, &mut eff);
        }
        test_log(&format!("off the island: effect {} mark {:?}", eff.0, with_app(|a| a.m.dock_drop).flatten()));
        unsafe {
            let _ = target.DragEnter(&data, MK_LBUTTON, at_end, &mut eff);
            let _ = target.DragLeave();
        }
        test_log(&format!("left: mark {:?}", with_app(|a| a.m.dock_drop).flatten()));
    }
    // 3. the dock shows them (name, icon key, pinned)
    let items = with_app(|a| a.bars[0].dock.iter().filter(|d| d.app_id.as_deref().is_some_and(|i| i.starts_with(PATH_PIN))).map(|d| format!("{} [{}]", d.name, d.icon)).collect::<Vec<_>>()).unwrap_or_default();
    test_log(&format!("path items on the bar: {items:?}"));
    // 4. out: the real DoDragDrop. No mouse button is down here, so OLE drops at once, on nothing: the pin goes
    let id = format!("{PATH_PIN}{dir}\\note.txt");
    LEFT.with(|l| *l.borrow_mut() = Some((0, id.clone())));
    drag_out(h);
    test_log(&format!("dragged out and dropped on nothing: pinned still {}; pins {:?}", pins().contains(&id), pins()));
    test_log("done");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("rtb-dnd-{}-{name}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn pins_go_in_at_the_drop_place() {
        let mut p: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        insert_pins(&mut p, &["x".into(), "y".into()], Some("b"));
        assert_eq!(p, ["a", "x", "y", "b", "c"]);
        // one that is pinned already moves; no place = the end; never twice
        insert_pins(&mut p, &["a".into(), "a".into()], None);
        assert_eq!(p, ["x", "y", "b", "c", "a"]);
        insert_pins(&mut p, &["c".into()], Some("x"));
        assert_eq!(p, ["c", "x", "y", "b", "a"]);
    }

    #[test]
    fn a_program_of_a_known_app_pins_the_app() {
        let apps = vec![apps::App { name: "Tool".into(), id: "Vendor.Tool".into(), path: r"C:\Tools\Tool.exe".into(), packaged: false, desktop: false }];
        assert_eq!(pin_for(r"c:\tools\tool.EXE", &apps), "Vendor.Tool");
        assert_eq!(pin_for(r"C:\Tools\other.exe", &apps), format!(r"{PATH_PIN}C:\Tools\other.exe"));
        assert_eq!(pin_for(r"C:\Work\plan.docx", &apps), format!(r"{PATH_PIN}C:\Work\plan.docx"));
        assert_eq!(pin_for(r"C:\Work", &apps), format!(r"{PATH_PIN}C:\Work"));
    }

    #[test]
    fn a_pin_is_unpinned_only_well_away_from_its_island() {
        let isl = R { x: 100.0, y: 1000.0, w: 400.0, h: 56.0 };
        assert!(!crate::model::pulled_away(isl, 300.0, 1020.0, 96.0));
        assert!(!crate::model::pulled_away(isl, 300.0, 940.0, 96.0));
        assert!(crate::model::pulled_away(isl, 300.0, 880.0, 96.0));
        assert!(crate::model::pulled_away(isl, 700.0, 1020.0, 96.0));
    }

    #[test]
    fn how_a_drag_out_ends() {
        assert_eq!(out_result(DRAGDROP_S_DROP, false), Out::Gone);
        assert_eq!(out_result(DRAGDROP_S_DROP, true), Out::CameBack);
        assert_eq!(out_result(DRAGDROP_S_CANCEL, false), Out::Cancelled);
    }

    /// The data object of a pinned file holds its path (what a drop from Explorer gives us), a shortcut to a known
    /// app pins the app, and dropped on a folder with "link" Windows makes a shortcut there (what a drag out of
    /// the bar onto the desktop or an Explorer window does). Temp folders only.
    #[test]
    fn shell_objects_in_and_out() {
        let _c = util::Com::init();
        init();
        let src = temp("src");
        let dst = temp("dst");
        let file = src.join("note.txt");
        std::fs::write(&file, b"x").unwrap();
        let file_s = file.to_string_lossy().into_owned();
        let pin = format!("{PATH_PIN}{file_s}");
        let data = data_object(&pin).expect("data object of a file");
        assert!(has_files(&data));
        assert_eq!(paths_of(&data).iter().map(|p| p.to_lowercase()).collect::<Vec<_>>(), [file_s.to_lowercase()]);

        // a shortcut to a "known app" pins that app
        unsafe {
            let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let w = util::wide(&file_s);
            sl.SetPath(PCWSTR(w.as_ptr())).unwrap();
            let pf: IPersistFile = windows::core::Interface::cast(&sl).unwrap();
            let lw = util::wide(&src.join("App link.lnk").to_string_lossy());
            pf.Save(PCWSTR(lw.as_ptr()), true).unwrap();
        }
        let apps = vec![apps::App { name: "Note".into(), id: "Test.Note".into(), path: file_s.clone(), packaged: false, desktop: false }];
        assert_eq!(pin_for(&src.join("App link.lnk").to_string_lossy(), &apps), "Test.Note");
        assert_eq!(path_pin_name(&src.join("App link.lnk").to_string_lossy()), "App link");

        // out: the folder's own drop target (the one Explorer uses) takes our object with "link"
        unsafe {
            let dw = util::wide(&dst.to_string_lossy());
            let folder: IShellItem = SHCreateItemFromParsingName(PCWSTR(dw.as_ptr()), None).unwrap();
            let target: IDropTarget = folder.BindToHandler(None, &BHID_SFUIObject).expect("the folder's drop target");
            let pt = POINTL { x: 0, y: 0 };
            let mut eff = DROPEFFECT_LINK;
            target.DragEnter(&data, MK_LBUTTON, pt, &mut eff).unwrap();
            assert_eq!(eff, DROPEFFECT_LINK, "a folder takes a link");
            let mut eff = DROPEFFECT_LINK;
            target.Drop(&data, MODIFIERKEYS_FLAGS(0), pt, &mut eff).unwrap();
            // the shell may finish on its own time: wait for the shortcut, pumping messages
            let t0 = std::time::Instant::now();
            let made = loop {
                let links: Vec<String> = std::fs::read_dir(&dst).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.to_lowercase().ends_with(".lnk")).collect();
                if !links.is_empty() || t0.elapsed().as_secs() > 8 {
                    break links;
                }
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            assert_eq!(made.len(), 1, "one shortcut in the target folder: {made:?}");
            assert_eq!(apps::lnk_target(&dst.join(&made[0]).to_string_lossy()).map(|t| t.to_lowercase()), Some(file_s.to_lowercase()));
        }
        // an app of the Apps folder gives a data object too (the first installed app; nothing is started)
        if let Some(a) = apps::list().ok().and_then(|v| v.into_iter().next()) {
            assert!(data_object(&a.id).is_some(), "data object of the app {}", a.id);
        }
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
    }

    #[test]
    fn running_app_drop_hands_to_app_and_never_pins() {
        // shells, the file manager and script runners never get a dropped file
        for p in [r"C:\Windows\explorer.exe", r"C:\Windows\System32\cmd.exe", "pwsh.exe", r"C:\Py\python3.13.exe", r"C:\n\node.exe"] {
            assert!(is_host_program(p), "{p}");
        }
        assert!(!is_host_program(r"C:\Windows\notepad.exe") && !is_host_program("aumid:Microsoft.Paint_8wekyb3d8bbwe!App"));
        // External file over a running app -> HandToApp (even if a pin slot also matched)
        assert_eq!(classify_bar_drop(false, Some((0, 2)), true), BarDrop::HandToApp(0, 2));
        // Own pin drag back onto the bar -> Pin (reorder)
        assert_eq!(classify_bar_drop(true, Some((0, 2)), true), BarDrop::Pin);
        // External file between pins (not over running app) -> Pin
        assert_eq!(classify_bar_drop(false, None, true), BarDrop::Pin);
        // External file outside island -> None
        assert_eq!(classify_bar_drop(false, None, false), BarDrop::None);
    }

    #[test]
    fn unpinned_running_apps_can_be_reordered() {
        let mk = |k: &str, pinned: bool| DockItem { key: k.into(), name: k.into(), pinned, ..Default::default() };
        let mut items = vec![mk("p1", true), mk("p2", true), mk("r1", false), mk("r2", false), mk("r3", false)];
        let mut order = vec![];
        move_run_item(&items, &mut order, "r3", "r1");
        apply_run_order(&mut items, &order);
        let keys: Vec<&str> = items.iter().map(|d| d.key.as_str()).collect();
        assert_eq!(keys, vec!["p1", "p2", "r3", "r1", "r2"]);
    }
}
