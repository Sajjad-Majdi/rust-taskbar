//! Bluetooth devices for the Quick Settings Bluetooth page (round 5): paired and nearby devices, connect,
//! disconnect, pair, remove. Every change takes `Mode`; DryRun never calls the changing API.
//!
//! Listing: WinRT `DeviceInformation` over the classic and the LE selectors. Connect and disconnect of audio
//! devices: the Bluetooth audio kernel-streaming filters of the device get the one-shot RECONNECT / DISCONNECT
//! property (what ToothTray does). Windows connects every other device kind by itself.
#![allow(non_snake_case)]
use crate::settings::Mode;
use crate::util::*;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice, BluetoothMajorClass};
use windows::Devices::Enumeration::*;
use windows::Foundation::{IReference, TypedEventHandler};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::{GUID, HSTRING, Interface, PCWSTR};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BtDevice {
    /// stable id to pass back (device interface / DeviceInformation id)
    pub id: String,
    pub name: String,
    /// "audio", "input", "phone", "computer", "other"
    pub kind: String,
    pub paired: bool,
    pub connected: bool,
    /// battery percent when Windows knows it
    pub battery: Option<u32>,
}

const P_CONNECTED: &str = "System.Devices.Aep.IsConnected";
const P_ADDRESS: &str = "System.Devices.Aep.DeviceAddress";
const P_CONTAINER: &str = "System.Devices.Aep.ContainerId";
const P_COD_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
const P_LE_CATEGORY: &str = "System.Devices.Aep.Bluetooth.Le.Appearance.Category";
const P_BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

// BluetoothMajorClass values (Windows.Devices.Bluetooth) and appearance categories used below.
const MAJOR_COMPUTER: u32 = 1;
const MAJOR_PHONE: u32 = 2;
const MAJOR_AUDIO_VIDEO: u32 = 4;
const MAJOR_PERIPHERAL: u32 = 5;
const LE_PHONE: u32 = 1;
const LE_COMPUTER: u32 = 2;
const LE_HID: u32 = 15;

fn em(e: windows::core::Error) -> String {
    e.message()
}

// ---------------------------------------------------------------------------------------------------------------
// WinRT helpers

/// A WinRT string list (macro: the list type lives in a crate we do not depend on, so it cannot be named).
/// DevicePicker owns a plain modifiable `IVector<HSTRING>` and makes no UI on creation, so it serves as the factory.
macro_rules! str_list {
    ($items:expr) => {{
        (|| -> Res<_> {
            let picker = DevicePicker::new().map_err(em)?;
            let v = picker.RequestedProperties().map_err(em)?;
            let _ = v.Clear();
            for s in $items.iter() {
                v.Append(&HSTRING::from(*s)).map_err(em)?;
            }
            Ok(v)
        })()
    }};
}

fn prop<T: windows::core::RuntimeType + 'static>(info: &DeviceInformation, key: &str) -> Option<T> {
    let v = info.Properties().ok()?.Lookup(&HSTRING::from(key)).ok()?;
    v.cast::<IReference<T>>().ok()?.Value().ok()
}

fn prop_bool(info: &DeviceInformation, key: &str) -> Option<bool> {
    prop::<bool>(info, key)
}

fn prop_uint(info: &DeviceInformation, key: &str) -> Option<u32> {
    prop::<u32>(info, key)
        .or_else(|| prop::<u8>(info, key).map(u32::from))
        .or_else(|| prop::<u16>(info, key).map(u32::from))
        .or_else(|| prop::<i32>(info, key).map(|v| v.max(0) as u32))
}

fn prop_str(info: &DeviceInformation, key: &str) -> Option<String> {
    prop::<HSTRING>(info, key).map(|h| h.to_string())
}

fn prop_guid(info: &DeviceInformation, key: &str) -> Option<String> {
    prop::<GUID>(info, key).map(|g| format!("{g:?}").to_lowercase())
}

fn norm_addr(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_lowercase()
}

/// 12 hex digits of the device address from a DeviceInformation id ("...-aa:bb:cc:dd:ee:ff" or "...-aabbccddeeff").
fn addr_from_id(id: &str) -> Option<String> {
    let tail = id.rsplit('-').next()?;
    let a = norm_addr(tail);
    (a.len() == 12 && tail.chars().all(|c| c.is_ascii_hexdigit() || c == ':')).then_some(a)
}

// ---------------------------------------------------------------------------------------------------------------
// Listing

struct Raw {
    dev: BtDevice,
    addr: String,
    container: String,
    le: bool,
}

fn kind_of_classic(major: u32) -> &'static str {
    match major {
        MAJOR_AUDIO_VIDEO => "audio",
        MAJOR_PERIPHERAL => "input",
        MAJOR_PHONE => "phone",
        MAJOR_COMPUTER => "computer",
        _ => "other",
    }
}

fn kind_of_le(category: u32) -> &'static str {
    match category {
        LE_PHONE => "phone",
        LE_COMPUTER => "computer",
        LE_HID => "input",
        _ => "other",
    }
}

const EXTRA: &[&str] = &[P_CONNECTED, P_ADDRESS, P_CONTAINER, P_COD_MAJOR, P_LE_CATEGORY];

fn to_raw(info: &DeviceInformation, le: bool, paired: bool) -> Option<Raw> {
    let id = info.Id().ok()?.to_string();
    let mut name = info.Name().map(|n| n.to_string()).unwrap_or_default();
    let addr = prop_str(info, P_ADDRESS).map(|a| norm_addr(&a)).filter(|a| a.len() == 12).or_else(|| addr_from_id(&id)).unwrap_or_default();
    let mut kind = if le {
        prop_uint(info, P_LE_CATEGORY).map(kind_of_le)
    } else {
        prop_uint(info, P_COD_MAJOR).map(kind_of_classic)
    };
    let mut connected = prop_bool(info, P_CONNECTED);
    // Fallback when the property bag lacks them: ask the device object itself (read only).
    if (kind.is_none() || connected.is_none()) && paired {
        if le {
            if let Ok(d) = BluetoothLEDevice::FromIdAsync(&HSTRING::from(id.as_str())).and_then(|op| op.get()) {
                connected = connected.or(d.ConnectionStatus().ok().map(|s| s == BluetoothConnectionStatus::Connected));
                if kind.is_none() {
                    kind = d.Appearance().and_then(|a| a.Category()).ok().map(|c| kind_of_le(c as u32));
                }
            }
        } else if let Ok(d) = BluetoothDevice::FromIdAsync(&HSTRING::from(id.as_str())).and_then(|op| op.get()) {
            connected = connected.or(d.ConnectionStatus().ok().map(|s| s == BluetoothConnectionStatus::Connected));
            if kind.is_none() {
                kind = d.ClassOfDevice().and_then(|c| c.MajorClass()).ok().map(|m| kind_of_classic(major_num(m)));
            }
        }
    }
    if name.trim().is_empty() {
        if !paired {
            return None; // anonymous advertisers nearby are noise
        }
        name = if addr.is_empty() { id.clone() } else { addr.clone() };
    }
    Some(Raw {
        dev: BtDevice { id, name, kind: kind.unwrap_or("other").to_string(), paired, connected: connected.unwrap_or(false), battery: None },
        addr,
        container: prop_guid(info, P_CONTAINER).unwrap_or_default(),
        le,
    })
}

fn major_num(m: BluetoothMajorClass) -> u32 {
    m.0 as u32
}

fn selector(le: bool, paired: bool) -> Res<HSTRING> {
    if le { BluetoothLEDevice::GetDeviceSelectorFromPairingState(paired) } else { BluetoothDevice::GetDeviceSelectorFromPairingState(paired) }.map_err(em)
}

fn find_paired(le: bool) -> Res<Vec<Raw>> {
    let list = DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&selector(le, true)?, &str_list!(EXTRA)?)
        .and_then(|op| op.get())
        .map_err(em)?;
    Ok(list.into_iter().filter_map(|i| to_raw(&i, le, true)).collect())
}

/// Unpaired devices in range: a watcher per transport, stopped after `cap`.
fn find_nearby(cap: Duration) -> Res<Vec<Raw>> {
    let found: Arc<Mutex<Vec<(DeviceInformation, bool)>>> = Arc::default();
    let mut watchers = vec![];
    for le in [false, true] {
        let w = DeviceInformation::CreateWatcherAqsFilterAndAdditionalProperties(&selector(le, false)?, &str_list!(EXTRA)?).map_err(em)?;
        let f = found.clone();
        w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, info| {
            if let Some(i) = info.as_ref() {
                if let Ok(mut g) = f.lock() {
                    g.push((i.clone(), le));
                }
            }
            Ok(())
        }))
        .map_err(em)?;
        w.Start().map_err(em)?;
        watchers.push(w);
    }
    let t0 = Instant::now();
    while t0.elapsed() < cap {
        let done = watchers.iter().all(|w| w.Status().map(|s| s == DeviceWatcherStatus::EnumerationCompleted).unwrap_or(true));
        // EnumerationCompleted can fire before the radio inquiry has found anything: give it a minimum window
        if done && t0.elapsed() >= Duration::from_millis(2500) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for w in &watchers {
        if matches!(w.Status(), Ok(DeviceWatcherStatus::Started | DeviceWatcherStatus::EnumerationCompleted)) {
            let _ = w.Stop();
        }
    }
    let got: Vec<(DeviceInformation, bool)> = found.lock().map(|g| g.clone()).unwrap_or_default();
    Ok(got.iter().filter_map(|(i, le)| to_raw(i, *le, false)).collect())
}

/// Battery percent per container id (lowercase GUID), read from the Bluetooth device nodes. Optional data.
fn battery_by_container() -> HashMap<String, u32> {
    let mut out = HashMap::new();
    let Ok(props) = str_list!([P_BATTERY, "System.Devices.ContainerId"]) else { return out };
    let aqs = HSTRING::from("System.Devices.EnumeratorName:=\"BTHENUM\" OR System.Devices.EnumeratorName:=\"BTHLE\"");
    let Ok(list) = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&aqs, &props, DeviceInformationKind::Device).and_then(|op| op.get()) else {
        return out;
    };
    for i in list {
        let (Some(b), Some(c)) = (prop_uint(&i, P_BATTERY), prop_guid(&i, "System.Devices.ContainerId")) else { continue };
        if b <= 100 {
            out.insert(c, b);
        }
    }
    out
}

/// Classic entries win over LE entries of the same address (dual-mode phones, headsets); the flags are merged.
fn merge(raws: Vec<Raw>) -> Vec<Raw> {
    let mut out: Vec<Raw> = vec![];
    for r in raws {
        let hit = if r.addr.is_empty() { None } else { out.iter().position(|o| o.addr == r.addr) };
        match hit {
            None => out.push(r),
            Some(i) => {
                let o = &mut out[i];
                o.dev.connected |= r.dev.connected;
                if o.container.is_empty() {
                    o.container = r.container.clone();
                }
                if o.dev.kind == "other" {
                    o.dev.kind = r.dev.kind.clone();
                }
                if o.le && !r.le {
                    // keep the classic id (it is the one the audio filters belong to)
                    o.dev.id = r.dev.id.clone();
                    o.le = false;
                }
            }
        }
    }
    out
}

/// Paired devices (fast). `nearby`: also discover unpaired devices (takes a few seconds).
pub fn devices(nearby: bool) -> Res<Vec<BtDevice>> {
    let mut raws = find_paired(false).unwrap_or_default();
    raws.extend(find_paired(true).unwrap_or_default());
    let mut raws = merge(raws);
    if raws.is_empty() && !nearby {
        // distinguish "no devices" from "no Bluetooth at all": the selector call itself works on every PC, so just return empty
    }
    if raws.iter().any(|r| r.dev.connected) {
        let bat = battery_by_container();
        for r in raws.iter_mut() {
            if r.dev.connected && !r.container.is_empty() {
                r.dev.battery = bat.get(&r.container).copied();
            }
        }
    }
    let mut out: Vec<BtDevice> = raws.into_iter().map(|r| r.dev).collect();
    if nearby {
        let known: Vec<String> = out.iter().map(|d| d.id.clone()).collect();
        let mut seen_addr: Vec<String> = out.iter().filter_map(|d| addr_from_id(&d.id)).collect();
        for r in merge(find_nearby(Duration::from_secs(5))?) {
            if known.contains(&r.dev.id) || (!r.addr.is_empty() && seen_addr.contains(&r.addr)) {
                continue;
            }
            seen_addr.push(r.addr.clone());
            out.push(r.dev);
        }
    }
    out.sort_by(|a, b| b.paired.cmp(&a.paired).then(b.connected.cmp(&a.connected)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// Connect / disconnect (audio, through the Bluetooth audio KS filters)

use windows::Win32::Media::KernelStreaming::KSCATEGORY_AUDIO;
const KSPROPSETID_BT_AUDIO: GUID = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
const KSPROPERTY_ONESHOT_RECONNECT: u32 = 0;
const KSPROPERTY_ONESHOT_DISCONNECT: u32 = 1;
const KSPROPERTY_TYPE_GET: u32 = 1;
const IOCTL_KS_PROPERTY: u32 = 0x002F_0003;

#[repr(C)]
struct KsProperty {
    set: GUID,
    id: u32,
    flags: u32,
}

/// Device paths of the Bluetooth audio KS filters that belong to the device with this address.
fn audio_interfaces(addr: &str) -> Res<Vec<String>> {
    let mut out = vec![];
    unsafe {
        let set = SetupDiGetClassDevsW(Some(&KSCATEGORY_AUDIO), None, None, DIGCF_DEVICEINTERFACE).map_err(em)?; // no DIGCF_PRESENT: a disconnected headset's filters are not "present"
        let mut i = 0u32;
        loop {
            let mut data = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &KSCATEGORY_AUDIO, i, &mut data).is_err() {
                break;
            }
            i += 1;
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &data, None, 0, Some(&mut need), None);
            if need < 8 {
                continue;
            }
            // u32 buffer keeps the struct 4-aligned; cbSize is 8 on 64-bit, 6 on 32-bit
            let mut buf = vec![0u32; (need as usize).div_ceil(4) + 1];
            let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*det).cbSize = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
            if SetupDiGetDeviceInterfaceDetailW(set, &data, Some(det), need, None, None).is_err() {
                continue;
            }
            let p = std::ptr::addr_of!((*det).DevicePath) as *const u16;
            let mut n = 0;
            while *p.add(n) != 0 && n < 1024 {
                n += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let low = path.to_lowercase();
            if low.contains("bthenum") && low.contains(addr) {
                out.push(path);
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    Ok(out)
}

/// One-shot KS property on one filter. Heap-allocates OVERLAPPED so a timed-out driver cancel never causes stack UAF.
fn ks_oneshot(path: &str, id: u32) -> Res<()> {
    use windows::Win32::Foundation::{ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }
    unsafe {
        let w = wide(path);
        let h = HandleGuard(
            CreateFileW(
                PCWSTR(w.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                None,
            )
            .map_err(em)?,
        );
        let ev = CreateEventW(None, true, false, PCWSTR::null()).map_err(em)?;
        let mut ov = Box::new(OVERLAPPED { hEvent: ev, ..Default::default() });
        let prop = KsProperty { set: KSPROPSETID_BT_AUDIO, id, flags: KSPROPERTY_TYPE_GET };
        let mut ret = 0u32;
        let r = DeviceIoControl(
            h.0,
            IOCTL_KS_PROPERTY,
            Some(&prop as *const KsProperty as *const core::ffi::c_void),
            std::mem::size_of::<KsProperty>() as u32,
            None,
            0,
            None,
            Some(ov.as_mut()),
        );
        let out = match r {
            Ok(()) => {
                let _ = CloseHandle(ev);
                Ok(())
            }
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                if WaitForSingleObject(ev, 5000) == WAIT_OBJECT_0 {
                    let res = GetOverlappedResult(h.0, ov.as_ref(), &mut ret, false).map_err(em);
                    let _ = CloseHandle(ev);
                    res
                } else {
                    let _ = CancelIoEx(h.0, Some(ov.as_ref()));
                    if WaitForSingleObject(ev, 1000) == WAIT_OBJECT_0 {
                        let _ = CloseHandle(ev);
                    } else {
                        // Kernel still holds pointer to OVERLAPPED/ev: intentionally leak rather than UAF.
                        std::mem::forget(ov);
                    }
                    Err("the Bluetooth driver did not answer in 5 s".into())
                }
            }
            Err(e) => {
                let _ = CloseHandle(ev);
                Err(em(e))
            }
        };
        out
    }
}

/// Paired device by id (or name) from the fast list.
fn find_paired_device(id: &str) -> Res<BtDevice> {
    devices(false)?
        .into_iter()
        .find(|d| d.id == id || d.name.eq_ignore_ascii_case(id))
        .ok_or_else(|| "no such paired Bluetooth device".to_string())
}

fn non_audio_connect(d: &BtDevice, mode: Mode) -> Res<Value> {
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("connect non-audio Bluetooth device {}", d.name), "connected_now": d.connected}));
    }
    let hid = HSTRING::from(d.id.as_str());
    // Try Classic Bluetooth device wake/query first, then BLE device query.
    if let Ok(dev) = BluetoothDevice::FromIdAsync(&hid).and_then(|op| op.get()) {
        // Accessing ConnectionStatus / SdpRecords prompts Windows to activate the classic Bluetooth link.
        let st = dev.ConnectionStatus().ok();
        let _ = dev.Close();
        if st == Some(BluetoothConnectionStatus::Connected) {
            return Ok(json!({"device": d.name, "connected": true}));
        }
    }
    if let Ok(le) = BluetoothLEDevice::FromIdAsync(&hid).and_then(|op| op.get()) {
        let st = le.ConnectionStatus().ok();
        let _ = le.Close();
        if st == Some(BluetoothConnectionStatus::Connected) {
            return Ok(json!({"device": d.name, "connected": true}));
        }
    }
    // Also probe KS audio endpoints in case Windows classified a headset/speaker as "other".
    if let Some(addr) = addr_from_id(&d.id) {
        if let Ok(paths) = audio_interfaces(&addr) {
            if !paths.is_empty() {
                let mut ok = 0;
                for p in &paths {
                    if ks_oneshot(p, KSPROPERTY_ONESHOT_RECONNECT).is_ok() {
                        ok += 1;
                    }
                }
                if ok > 0 {
                    return Ok(json!({"device": d.name, "connected": true}));
                }
            }
        }
    }
    // Fallback: re-enable HID service via Win32 BluetoothSetServiceState when we have a 48-bit address.
    if let Some(addr) = addr_from_id(&d.id).and_then(|a| u64::from_str_radix(&a, 16).ok()) {
        use windows::Win32::Devices::Bluetooth::*;
        let mut info = BLUETOOTH_DEVICE_INFO { dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
        info.Address.Anonymous.ullLong = addr;
        const HID_SVC: GUID = GUID::from_u128(0x00001124_0000_1000_8000_00805f9b34fb);
        let r = unsafe { BluetoothSetServiceState(None, &info, &HID_SVC, BLUETOOTH_SERVICE_ENABLE) };
        if r == 0 {
            return Ok(json!({"device": d.name, "connected": true}));
        }
    }
    Err("Make sure the device is awake and in range".into())
}

fn audio_switch(id: &str, mode: Mode, connect: bool) -> Res<Value> {
    let d = find_paired_device(id)?;
    if d.kind != "audio" {
        if connect {
            return non_audio_connect(&d, mode);
        }
        return Err("Windows disconnects this device when idle".into());
    }
    let addr = addr_from_id(&d.id).ok_or("cannot read the device address")?;
    let paths = audio_interfaces(&addr)?;
    if paths.is_empty() {
        if connect {
            return non_audio_connect(&d, mode);
        }
        return Err("no audio endpoint found for this device".into());
    }
    // the sink filter (`\snk`) is the headset playback path; use it alone when it exists
    let sinks: Vec<String> = paths.iter().filter(|p| p.to_lowercase().ends_with("\\snk")).cloned().collect();
    let paths = if sinks.is_empty() { paths } else { sinks };
    let verb = if connect { "connect" } else { "disconnect" };
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("{verb} {} ({} audio endpoint(s))", d.name, paths.len()), "connected_now": d.connected}));
    }
    let prop_id = if connect { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
    let mut ok = 0;
    let mut last = String::new();
    for p in &paths {
        match ks_oneshot(p, prop_id) {
            Ok(()) => ok += 1,
            Err(e) => last = e,
        }
    }
    if ok == 0 {
        return Err(format!("{verb} failed: {last}"));
    }
    Ok(json!({"device": d.name, (if connect { "connected" } else { "disconnected" }): true}))
}

pub fn connect(id: &str, mode: Mode) -> Res<Value> {
    audio_switch(id, mode, true)
}

pub fn disconnect(id: &str, mode: Mode) -> Res<Value> {
    audio_switch(id, mode, false)
}

// ---------------------------------------------------------------------------------------------------------------
// Pair / unpair (including CustomPairing with PIN/passkey support)

const NEEDS_SETTINGS: &str = "Pair this device in Windows Settings";
pub const ERR_PIN_REQUIRED: &str = "PIN_REQUIRED";

pub fn pair(id: &str, mode: Mode) -> Res<Value> {
    pair_with_pin(id, None, mode)
}

/// Pair a nearby Bluetooth device, supporting ConfirmOnly, ConfirmPinMatch, and ProvidePin (when `pin` is supplied).
/// Returns `Err("PIN_REQUIRED")` when the device demands a PIN and `pin` was `None`, so the UI can prompt inline.
pub fn pair_with_pin(id: &str, pin: Option<&str>, mode: Mode) -> Res<Value> {
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("pair {id}{}", if pin.is_some() { " with PIN" } else { "" })}));
    }
    let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id)).and_then(|op| op.get()).map_err(em)?;
    let pairing = info.Pairing().map_err(em)?;
    let dev_name = info.Name().map(|n| n.to_string()).unwrap_or_default();
    if pairing.IsPaired().unwrap_or(false) {
        return Ok(json!({"device": dev_name, "paired": true}));
    }
    if !pairing.CanPair().unwrap_or(false) {
        return Err(NEEDS_SETTINGS.into());
    }
    let custom = pairing.Custom().map_err(em)?;
    let pin_owned = pin.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let need_pin = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let np2 = need_pin.clone();
    let handler = TypedEventHandler::<DeviceInformationCustomPairing, DevicePairingRequestedEventArgs>::new(move |_, args| {
        if let Some(a) = args.as_ref() {
            let kind = a.PairingKind().unwrap_or(DevicePairingKinds::None);
            if kind == DevicePairingKinds::ConfirmOnly || kind == DevicePairingKinds::ConfirmPinMatch {
                let _ = a.Accept();
            } else if kind == DevicePairingKinds::ProvidePin {
                if let Some(p) = &pin_owned {
                    let _ = a.AcceptWithPin(&HSTRING::from(p.as_str()));
                } else {
                    np2.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
        }
        Ok(())
    });
    let tok = custom.PairingRequested(&handler).map_err(em)?;
    let kinds = DevicePairingKinds::ConfirmOnly | DevicePairingKinds::ConfirmPinMatch | DevicePairingKinds::ProvidePin;
    let op = custom.PairAsync(kinds).map_err(em)?;
    let t0 = Instant::now();
    while op.Status().map_err(em)? == windows_future::AsyncStatus::Started {
        if t0.elapsed() > Duration::from_secs(30) {
            let _ = op.Cancel();
            let _ = custom.RemovePairingRequested(tok);
            return Err(if need_pin.load(std::sync::atomic::Ordering::SeqCst) { ERR_PIN_REQUIRED } else { NEEDS_SETTINGS }.into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = custom.RemovePairingRequested(tok);
    let res = op.GetResults().map_err(em)?;
    if need_pin.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(ERR_PIN_REQUIRED.into());
    }
    match res.Status().map_err(em)? {
        DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired => Ok(json!({"device": dev_name, "paired": true})),
        DevicePairingResultStatus::RequiredHandlerNotRegistered
        | DevicePairingResultStatus::AuthenticationNotAllowed
        | DevicePairingResultStatus::ProtectionLevelCouldNotBeMet
        | DevicePairingResultStatus::AuthenticationTimeout
        | DevicePairingResultStatus::AuthenticationFailure => Err(NEEDS_SETTINGS.into()),
        other => Err(format!("pairing failed ({other:?})")),
    }
}

pub fn unpair(id: &str, mode: Mode) -> Res<Value> {
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("remove (unpair) {id}")}));
    }
    let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id)).and_then(|op| op.get()).map_err(em)?;
    let name = info.Name().map(|n| n.to_string()).unwrap_or_default();
    let res = info.Pairing().map_err(em)?.UnpairAsync().and_then(|op| op.get()).map_err(em)?;
    match res.Status().map_err(em)? {
        DeviceUnpairingResultStatus::Unpaired | DeviceUnpairingResultStatus::AlreadyUnpaired => Ok(json!({"device": name, "paired": false})),
        other => Err(format!("remove failed ({other:?})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test threads are short-lived. When the last thread of the process MTA ends, the MTA is torn down while the
    /// agile WinRT factories cached from it are still in use, and the next thread crashes (0xc0000005). One parked
    /// thread keeps the MTA alive for the whole test run (the real app has its long-lived UI thread).
    fn init_com() {
        static KEEP: std::sync::Once = std::sync::Once::new();
        KEEP.call_once(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                use windows::Win32::System::Com::*;
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let _ = tx.send(());
                loop {
                    std::thread::park();
                }
            });
            let _ = rx.recv();
        });
    }

    #[test]
    fn address_from_ids() {
        assert_eq!(addr_from_id("Bluetooth#Bluetooth10:2e:cb:aa:bb:cc-AA:BB:CC:DD:EE:FF").as_deref(), Some("aabbccddeeff"));
        assert_eq!(addr_from_id("BluetoothLE#BluetoothLE10:2e:cb:aa:bb:cc-aa:bb:cc:dd:ee:ff").as_deref(), Some("aabbccddeeff"));
        assert_eq!(addr_from_id("something-else"), None);
    }

    #[test]
    fn dry_runs_never_change_anything() {
        init_com();
        assert!(pair("Bluetooth#x-aa:bb:cc:dd:ee:ff", Mode::DryRun).unwrap()["dry_run"].as_bool().unwrap());
        assert!(unpair("Bluetooth#x-aa:bb:cc:dd:ee:ff", Mode::DryRun).unwrap()["dry_run"].as_bool().unwrap());
        assert!(connect("no such device", Mode::DryRun).is_err());
        assert!(disconnect("no such device", Mode::DryRun).is_err());
    }

    /// Read only: lists paired devices, and for audio devices the KS endpoints a connect would use (dry run).
    #[test]
    fn list_paired_read_only() {
        init_com();
        let t = Instant::now();
        let list = devices(false).unwrap();
        println!("PAIRED ({} ms): {list:#?}", t.elapsed().as_millis());
        for d in &list {
            assert!(d.paired);
            assert!(!d.name.is_empty());
            if d.kind == "audio" {
                let a = addr_from_id(&d.id).unwrap_or_default();
                println!("AUDIO {} addr {a} endpoints {:?}", d.name, audio_interfaces(&a));
                println!("DRY connect {:?}", connect(&d.id, Mode::DryRun));
                println!("DRY disconnect {:?}", disconnect(&d.id, Mode::DryRun));
            } else {
                let r = connect(&d.id, Mode::DryRun).unwrap();
                assert_eq!(r["dry_run"], true);
            }
        }
    }

    #[test]
    fn list_nearby_read_only() {
        init_com();
        let t = Instant::now();
        let list = devices(true).unwrap();
        println!("WITH NEARBY ({} ms): {} devices", t.elapsed().as_millis(), list.len());
        for d in list.iter().filter(|d| !d.paired) {
            println!("NEARBY {d:?}");
        }
    }
}
