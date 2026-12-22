//! External monitor brightness over DDC/CI (`dxva2.dll`, loaded dynamically at run time).
//!
//! DDC/CI calls talk I2C over DisplayPort/HDMI and can take 50-200 ms, so they must run ONLY on a worker thread,
//! never on the UI thread. Monitors that do not support DDC/CI are cached for 60 s so idle cost stays zero.
//! SAFETY: `set_brightness` takes `Mode`; `Mode::DryRun` never changes any monitor brightness.
use crate::settings::Mode;
use crate::util::Res;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{BOOL, PCSTR};

#[repr(C)]
#[derive(Clone, Copy)]
struct PhysicalMonitor {
    h_monitor: HANDLE,
    desc: [u16; 128],
}

type GetNumFn = unsafe extern "system" fn(HMONITOR, *mut u32) -> BOOL;
type GetPhysFn = unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitor) -> BOOL;
type DestroyPhysFn = unsafe extern "system" fn(u32, *const PhysicalMonitor) -> BOOL;
type GetBrightFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u32, *mut u32) -> BOOL;
type SetBrightFn = unsafe extern "system" fn(HANDLE, u32) -> BOOL;

struct Dxva2 {
    get_num: GetNumFn,
    get_phys: GetPhysFn,
    destroy_phys: DestroyPhysFn,
    get_bright: GetBrightFn,
    set_bright: SetBrightFn,
}

fn dxva2() -> Option<&'static Dxva2> {
    static API: std::sync::OnceLock<Option<Dxva2>> = std::sync::OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = LoadLibraryW(windows::core::w!("dxva2.dll")).ok()?;
        let load = |name: &[u8]| GetProcAddress(lib, PCSTR(name.as_ptr()));
        Some(Dxva2 {
            get_num: std::mem::transmute(load(b"GetNumberOfPhysicalMonitorsFromHMONITOR\0")?),
            get_phys: std::mem::transmute(load(b"GetPhysicalMonitorsFromHMONITOR\0")?),
            destroy_phys: std::mem::transmute(load(b"DestroyPhysicalMonitors\0")?),
            get_bright: std::mem::transmute(load(b"GetMonitorBrightness\0")?),
            set_bright: std::mem::transmute(load(b"SetMonitorBrightness\0")?),
        })
    })
    .as_ref()
}

/// Convert raw DDC/CI `(cur, min, max)` brightness to normalized `0..=100` percentage.
pub fn raw_to_pct(cur: u32, min: u32, max: u32) -> u32 {
    if max <= min {
        return cur.min(100);
    }
    let clamped = cur.clamp(min, max) - min;
    let span = max - min;
    ((clamped as f64 * 100.0) / span as f64).round().clamp(0.0, 100.0) as u32
}

/// Convert normalized `0..=100` percentage to raw DDC/CI range `[min..=max]`.
pub fn pct_to_raw(pct: u32, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let p = pct.min(100) as f64 / 100.0;
    min + (p * (max - min) as f64).round() as u32
}

fn hmonitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        unsafe {
            let v = &mut *(lp.0 as *mut Vec<HMONITOR>);
            v.push(hm);
        }
        BOOL(1)
    }
    let mut v = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

struct Cache {
    checked_at: Instant,
    supported: bool,
    value: Option<u32>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// Clear the DDC/CI capability cache (e.g. on display hotplug).
pub fn invalidate_cache() {
    if let Ok(mut g) = CACHE.lock() {
        *g = None;
    }
}

/// Read external monitor DDC/CI brightness (0..=100). Returns `None` if no connected monitor supports DDC/CI.
pub fn brightness() -> Option<u32> {
    if let Ok(g) = CACHE.lock() {
        if let Some(c) = g.as_ref() {
            let ttl = if c.supported { Duration::from_secs(12) } else { Duration::from_secs(60) };
            if c.checked_at.elapsed() < ttl {
                return c.value;
            }
        }
    }
    let api = dxva2()?;
    let mut found: Option<u32> = None;
    for hm in hmonitors() {
        unsafe {
            let mut n = 0u32;
            if !(api.get_num)(hm, &mut n).as_bool() || n == 0 || n > 8 {
                continue;
            }
            let mut phys = vec![PhysicalMonitor { h_monitor: HANDLE::default(), desc: [0u16; 128] }; n as usize];
            if !(api.get_phys)(hm, n, phys.as_mut_ptr()).as_bool() {
                continue;
            }
            for p in &phys {
                let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
                if (api.get_bright)(p.h_monitor, &mut min, &mut cur, &mut max).as_bool() {
                    found = Some(raw_to_pct(cur, min, max));
                    break;
                }
            }
            let _ = (api.destroy_phys)(n, phys.as_ptr());
            if found.is_some() {
                break;
            }
        }
    }
    if let Ok(mut g) = CACHE.lock() {
        *g = Some(Cache { checked_at: Instant::now(), supported: found.is_some(), value: found });
    }
    found
}

/// Set brightness (0..=100) on all DDC/CI-capable external monitors.
pub fn set_brightness(level: u32, mode: Mode) -> Res<Value> {
    let level = level.min(100);
    let cur = brightness().ok_or("no DDC/CI monitor available")?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("set external monitor brightness from {cur} to {level}")}));
    }
    let api = dxva2().ok_or("dxva2.dll not available")?;
    let mut updated = 0u32;
    for hm in hmonitors() {
        unsafe {
            let mut n = 0u32;
            if !(api.get_num)(hm, &mut n).as_bool() || n == 0 || n > 8 {
                continue;
            }
            let mut phys = vec![PhysicalMonitor { h_monitor: HANDLE::default(), desc: [0u16; 128] }; n as usize];
            if !(api.get_phys)(hm, n, phys.as_mut_ptr()).as_bool() {
                continue;
            }
            for p in &phys {
                let (mut min, mut cur_v, mut max) = (0u32, 0u32, 0u32);
                if (api.get_bright)(p.h_monitor, &mut min, &mut cur_v, &mut max).as_bool() {
                    let target = pct_to_raw(level, min, max);
                    if (api.set_bright)(p.h_monitor, target).as_bool() {
                        updated += 1;
                    }
                }
            }
            let _ = (api.destroy_phys)(n, phys.as_ptr());
        }
    }
    if updated == 0 {
        return Err("external monitor refused DDC/CI brightness change".into());
    }
    if let Ok(mut g) = CACHE.lock() {
        *g = Some(Cache { checked_at: Instant::now(), supported: true, value: Some(level) });
    }
    Ok(json!({"brightness": level, "ddc_monitors": updated}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ddc_range_conversion_is_exact() {
        assert_eq!(raw_to_pct(50, 0, 100), 50);
        assert_eq!(raw_to_pct(150, 100, 200), 50);
        assert_eq!(raw_to_pct(100, 100, 200), 0);
        assert_eq!(raw_to_pct(200, 100, 200), 100);
        assert_eq!(pct_to_raw(50, 100, 200), 150);
        assert_eq!(pct_to_raw(0, 10, 90), 10);
        assert_eq!(pct_to_raw(100, 10, 90), 90);
        assert_eq!(pct_to_raw(250, 0, 100), 100);
    }

    #[test]
    fn dry_run_never_changes_monitor() {
        match set_brightness(60, Mode::DryRun) {
            Ok(v) => assert_eq!(v["dry_run"], true),
            Err(e) => assert!(e.contains("DDC/CI"), "{e}"),
        }
    }
}
