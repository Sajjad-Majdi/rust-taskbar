//! The optional live meter in the status island: network down/up, CPU, RAM, GPU.
//! Lean version of Win Tools' Task Manager sampler (perf.rs): one cheap call per value; GPU through PDH only when
//! the meter shows GPU (the query opens on first use).
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::PCWSTR;

#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// percent of all cores
    pub cpu: f32,
    /// percent of physical memory in use
    pub ram: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    /// bytes per second over hardware adapters that are up
    pub down: f64,
    pub up: f64,
    /// busiest GPU engine type, percent (None when not asked or not available)
    pub gpu: Option<f32>,
}

impl Sample {
    pub fn json(&self) -> Value {
        json!({"cpu": self.cpu, "ram": self.ram, "ram_used": self.ram_used, "ram_total": self.ram_total, "down": self.down, "up": self.up,
               "down_text": rate(self.down), "up_text": rate(self.up), "gpu": self.gpu})
    }
}

/// "1.2 MB/s", "340 KB/s", "0 KB/s"
pub fn rate(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB/s", bps / (1024.0 * 1024.0 * 1024.0))
    } else if bps >= 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bps / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB/s", bps / 1024.0)
    }
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

struct Gpu {
    q: PDH_HQUERY,
    engine: PDH_HCOUNTER,
}

impl Gpu {
    fn open() -> Option<Gpu> {
        unsafe {
            let mut q = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 {
                return None;
            }
            let w = crate::util::wide(r"\GPU Engine(*)\Utilization Percentage");
            let mut c = PDH_HCOUNTER::default();
            if PdhAddEnglishCounterW(q, PCWSTR(w.as_ptr()), 0, &mut c) != 0 {
                PdhCloseQuery(q);
                return None;
            }
            PdhCollectQueryData(q);
            Some(Gpu { q, engine: c })
        }
    }
    /// Sum over processes per (adapter, engine type); the busiest one (what Task Manager shows).
    fn read(&self) -> Option<f32> {
        unsafe {
            if PdhCollectQueryData(self.q) != 0 {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            let _ = PdhGetFormattedCounterArrayW(self.engine, PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), &mut size, &mut count, None);
            if size == 0 {
                return Some(0.0);
            }
            let mut buf = vec![0u8; size as usize];
            if PdhGetFormattedCounterArrayW(self.engine, PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), &mut size, &mut count, Some(buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W)) != 0 {
                return None;
            }
            let items = std::slice::from_raw_parts(buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize);
            let mut by: HashMap<String, f64> = HashMap::new();
            for it in items {
                // PDH_CSTATUS_VALID_DATA / NEW_DATA: a counter without a value yet holds garbage
                if it.FmtValue.CStatus > 1 {
                    continue;
                }
                let name = it.szName.to_string().unwrap_or_default();
                let luid = name.find("luid_").map(|i| name[i..].split("_phys").next().unwrap_or("").to_string()).unwrap_or_default();
                let ty = name.rsplit("engtype_").next().unwrap_or("").to_string();
                *by.entry(format!("{luid}|{ty}")).or_default() += it.FmtValue.Anonymous.doubleValue;
            }
            Some(by.values().copied().fold(0.0, f64::max).min(100.0) as f32)
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.q);
        }
    }
}

pub struct Meter {
    last: Option<Instant>,
    cpu_prev: Option<(u64, u64)>,
    /// per network adapter (its LUID): one that comes back brings its whole history, which is no traffic of now
    net_prev: HashMap<u64, (u64, u64)>,
    gpu: Option<Gpu>,
    gpu_tried: bool,
    pub sample: Sample,
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

impl Meter {
    pub fn new() -> Meter {
        Meter { last: None, cpu_prev: None, net_prev: HashMap::new(), gpu: None, gpu_tried: false, sample: Sample::default() }
    }

    /// Take a new sample (rates are over the time since the last call; the first call gives 0 rates).
    pub fn refresh(&mut self, want_gpu: bool) -> &Sample {
        let now = Instant::now();
        let dt = self.last.map(|t| now.duration_since(t).as_secs_f64()).unwrap_or(0.0);
        self.last = Some(now);
        let mut s = Sample::default();
        unsafe {
            let (mut idle, mut kern, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut idle), Some(&mut kern), Some(&mut user)).is_ok() {
                let (i, t) = (ft(idle), ft(kern) + ft(user)); // kernel time includes idle
                if let Some((pi, pt)) = self.cpu_prev {
                    let (di, dt_) = (i.saturating_sub(pi), t.saturating_sub(pt));
                    s.cpu = if dt_ > 0 { (100.0 * (1.0 - di as f64 / dt_ as f64)).clamp(0.0, 100.0) as f32 } else { 0.0 };
                }
                self.cpu_prev = Some((i, t));
            }
            let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                s.ram_total = m.ullTotalPhys;
                s.ram_used = m.ullTotalPhys - m.ullAvailPhys;
                s.ram = m.dwMemoryLoad as f32;
            }
            let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table).is_ok() {
                let t = &*table;
                let (mut inb, mut outb) = (0u64, 0u64);
                let mut now_by: HashMap<u64, (u64, u64)> = HashMap::new();
                for r in std::slice::from_raw_parts(t.Table.as_ptr(), t.NumEntries as usize) {
                    let hw = r.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
                    if hw && r.OperStatus.0 == 1 && (r.Type == 6 || r.Type == 71) {
                        let id = r.InterfaceLuid.Value;
                        if let Some((pi, po)) = self.net_prev.get(&id) {
                            inb += r.InOctets.saturating_sub(*pi);
                            outb += r.OutOctets.saturating_sub(*po);
                        }
                        now_by.insert(id, (r.InOctets, r.OutOctets));
                    }
                }
                FreeMibTable(table as *const _);
                if dt > 0.0 {
                    s.down = inb as f64 / dt;
                    s.up = outb as f64 / dt;
                }
                self.net_prev = now_by;
            }
        }
        if want_gpu {
            if self.gpu.is_none() && !self.gpu_tried {
                self.gpu_tried = true;
                self.gpu = Gpu::open();
            }
            s.gpu = self.gpu.as_ref().and_then(|g| g.read());
        }
        self.sample = s;
        &self.sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates() {
        assert_eq!(rate(0.0), "0 KB/s");
        assert_eq!(rate(340.0 * 1024.0), "340 KB/s");
        assert_eq!(rate(1.25 * 1024.0 * 1024.0), "1.2 MB/s");
    }
    #[test]
    fn samples_are_sane() {
        let mut m = Meter::new();
        m.refresh(false);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let s = m.refresh(false).clone();
        assert!((0.0..=100.0).contains(&s.cpu));
        assert!(s.ram > 0.0 && s.ram_total > 0);
        assert!(s.down >= 0.0 && s.up >= 0.0);
    }
}
