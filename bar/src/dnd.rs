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
    /// our own drag ended on our bar
    static CAME_BACK: Cell<bool> = const { Cell::new(false) };
    /// a pin whose data object could not be made: it keeps the plain in-bar drag
    static NO_OLE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// OLE on the UI thread (COM is already apartment-threaded there; drag and drop needs OleInitialize).
pub fn init() {
    unsafe {
        let _ = OleInitialize(None);
    }
}

/// A bar window takes drops.
pub fn register(h: HWND) {
    let t: IDropTarget = Target { hwnd: h.0 as isize, files: Cell::new(false) }.into();
    if unsafe { RegisterDragDrop(h, &t) }.is_ok() {
        TARGETS.with(|v| v.borrow_mut().push((h.0 as isize, t)));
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

    /// Show (or take away) the drop mark. Returns whether the point takes a drop.
    fn dnd_over(&mut self, h: HWND, sx: i32, sy: i32, carried: Option<&str>) -> bool {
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
        // External file dragged over a running app: highlight that app and bring it forward after 550 ms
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
                return true;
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
        place.is_some()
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

    /// Dropped: pin `ids` at the place under the point.
    fn dnd_drop(&mut self, h: HWND, sx: i32, sy: i32, ids: &[String], carried: Option<&str>) -> bool {
        if self.m.dnd_hover_dock.take().is_some() {
            let main = HWND(MAIN_HWND.load(Ordering::SeqCst) as *mut _);
            unsafe {
                let _ = KillTimer(Some(main), T_DND_HOVER);
            }
        }
        let place = self.dnd_place(h, sx, sy, carried);
        self.m.dock_drop = None;
        let done = match place {
            Some((_, before, _)) if !ids.is_empty() => {
                insert_pins(&mut self.m.cfg.pins, ids, before.as_deref());
                self.m.cfg.pins_set = true;
                self.m.cfg.save();
                true
            }
            _ => false,
        };
        start_anim();
        self.paint_all();
        done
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
        let ok = self.files.get() && with_app(|a| a.dnd_over(h, pt.x, pt.y, own.as_deref())).unwrap_or(false);
        if !effect.is_null() {
            unsafe { *effect = if ok { DROPEFFECT_LINK } else { DROPEFFECT_NONE } };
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
        with_app(|a| a.dnd_leave());
        Ok(())
    }
    fn Drop(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let h = HWND(self.hwnd as *mut _);
        let own = OWN.with(|o| o.borrow().clone());
        let done = match &own {
            // our own pin came back: it takes the new place
            Some(id) => with_app(|a| a.dnd_drop(h, pt.x, pt.y, std::slice::from_ref(id), Some(id.as_str()))).unwrap_or(false),
            None => {
                let paths = data.as_ref().map(paths_of).unwrap_or_default();
                with_app(|a| {
                    let ids: Vec<String> = paths.iter().map(|p| pin_for(p, &a.m.apps)).collect();
                    a.dnd_drop(h, pt.x, pt.y, &ids, None)
                })
                .unwrap_or(false)
            }
        };
        if own.is_some() && done {
            CAME_BACK.set(true);
        }
        if !effect.is_null() {
            unsafe { *effect = if done { DROPEFFECT_LINK } else { DROPEFFECT_NONE } };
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
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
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
        (ICON * a.bars[bar].mon.scale()).round() as u32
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
    let out = out_result(hr, CAME_BACK.get());
    with_app(|a| a.dnd_out_done(&id, out));
    let _ = h;
}

impl App {
    fn dnd_out_done(&mut self, id: &str, out: Out) {
        self.drag_pin = None;
        self.m.ddrag = None;
        self.m.dock_drop = None;
        if out == Out::Gone {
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
}
