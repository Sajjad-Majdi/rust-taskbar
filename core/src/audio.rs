//! Sound: master volume, mute, output devices. Reads are free; every change takes `Mode` and does nothing in
//! `Mode::DryRun` (tests and probes use only that).
#![allow(non_snake_case)]
use crate::settings::Mode;
use crate::util::*;
use serde_json::{Value, json};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR};

fn enumerator() -> Res<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(|e| e.message())
}

fn default_render() -> Res<IMMDevice> {
    unsafe { enumerator()?.GetDefaultAudioEndpoint(eRender, eMultimedia) }.map_err(|e| format!("no output device: {}", e.message()))
}

fn endpoint_volume() -> Res<IAudioEndpointVolume> {
    unsafe { default_render()?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.map_err(|e| e.message())
}

fn friendly_name(d: &IMMDevice) -> String {
    unsafe {
        let Ok(ps) = d.OpenPropertyStore(STGM_READ) else { return String::new() };
        let Ok(mut pv) = ps.GetValue(&PKEY_Device_FriendlyName) else { return String::new() };
        let s = PropVariantToBSTR(&pv).map(|b| b.to_string()).unwrap_or_default();
        let _ = PropVariantClear(&mut pv);
        s
    }
}

#[derive(Clone, Debug, Default)]
pub struct Volume {
    /// 0..=100
    pub level: u32,
    pub muted: bool,
    pub device: String,
}

/// Current master volume of the default output. Call with COM initialised.
pub fn volume() -> Res<Volume> {
    let d = default_render()?;
    let v = endpoint_volume()?;
    unsafe {
        let level = v.GetMasterVolumeLevelScalar().map_err(|e| e.message())?;
        let muted = v.GetMute().map_err(|e| e.message())?.as_bool();
        Ok(Volume { level: (level * 100.0).round() as u32, muted, device: friendly_name(&d) })
    }
}

pub fn set_volume(level: u32, mode: Mode) -> Res<Value> {
    let level = level.min(100);
    let cur = volume()?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("set volume of {} from {} to {level}", cur.device, cur.level)}));
    }
    let v = endpoint_volume()?;
    unsafe { v.SetMasterVolumeLevelScalar(level as f32 / 100.0, std::ptr::null()) }.map_err(|e| e.message())?;
    // raising the level is asking to hear it
    if cur.muted && level > cur.level {
        unsafe { v.SetMute(false, std::ptr::null()) }.map_err(|e| e.message())?;
    }
    Ok(json!({"volume": level}))
}

pub fn set_mute(mute: bool, mode: Mode) -> Res<Value> {
    let cur = volume()?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("{} {}", if mute { "mute" } else { "unmute" }, cur.device), "now_muted": cur.muted}));
    }
    unsafe { endpoint_volume()?.SetMute(mute, std::ptr::null()) }.map_err(|e| e.message())?;
    Ok(json!({"muted": mute}))
}

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// Active output devices.
pub fn outputs() -> Res<Vec<Device>> {
    unsafe {
        let en = enumerator()?;
        let def_id = en.GetDefaultAudioEndpoint(eRender, eMultimedia).ok().and_then(|d| d.GetId().ok()).map(take_pwstr).unwrap_or_default();
        let col = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).map_err(|e| e.message())?;
        let n = col.GetCount().map_err(|e| e.message())?;
        let mut out = vec![];
        for i in 0..n {
            let Ok(d) = col.Item(i) else { continue };
            let id = d.GetId().map(take_pwstr).unwrap_or_default();
            out.push(Device { default: id == def_id, name: friendly_name(&d), id });
        }
        Ok(out)
    }
}

// IPolicyConfig (undocumented, stable since Windows 7; what every "switch output" tool uses). Only
// SetDefaultEndpoint is called; the earlier slots only keep the vtable order.
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, id: PCWSTR, fmt: *mut *mut core::ffi::c_void) -> HRESULT;
    fn GetDeviceFormat(&self, id: PCWSTR, default: i32, fmt: *mut *mut core::ffi::c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, id: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, id: PCWSTR, a: *mut core::ffi::c_void, b: *mut core::ffi::c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, id: PCWSTR, default: i32, a: *mut i64, b: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, id: PCWSTR, a: *mut i64) -> HRESULT;
    fn GetShareMode(&self, id: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
    fn SetShareMode(&self, id: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
    fn GetPropertyValue(&self, id: PCWSTR, store: i32, key: *const core::ffi::c_void, pv: *mut core::ffi::c_void) -> HRESULT;
    fn SetPropertyValue(&self, id: PCWSTR, store: i32, key: *const core::ffi::c_void, pv: *mut core::ffi::c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: i32) -> HRESULT;
    fn SetEndpointVisibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
}

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// Make `id` the default output for every role. Apply path not exercised by tests.
pub fn set_default_output(id: &str, mode: Mode) -> Res<Value> {
    let devs = outputs()?;
    let d = devs.iter().find(|d| d.id == id || d.name.eq_ignore_ascii_case(id)).ok_or("no such output device")?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("make {} the default output", d.name)}));
    }
    unsafe {
        let pc: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let w = wide(&d.id);
        for role in [eConsole.0, eMultimedia.0, eCommunications.0] {
            pc.SetDefaultEndpoint(PCWSTR(w.as_ptr()), role).ok().map_err(|e| e.message())?;
        }
    }
    Ok(json!({"default_output": d.name}))
}

pub fn probe() -> Value {
    let v = volume();
    json!({
        "volume": v.as_ref().map(|v| json!({"level": v.level, "muted": v.muted, "device": v.device})).unwrap_or_else(|e| json!({"error": e})),
        "outputs": outputs().map(|d| d.iter().map(|d| json!({"id": d.id, "name": d.name, "default": d.default})).collect::<Vec<_>>()).unwrap_or_default(),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Input devices (microphones), same shape as the output functions above.

fn list_devices(flow: EDataFlow) -> Res<Vec<Device>> {
    unsafe {
        let en = enumerator()?;
        let def_id = en.GetDefaultAudioEndpoint(flow, eMultimedia).ok().and_then(|d| d.GetId().ok()).map(take_pwstr).unwrap_or_default();
        let col = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE).map_err(|e| e.message())?;
        let n = col.GetCount().map_err(|e| e.message())?;
        let mut out = vec![];
        for i in 0..n {
            let Ok(d) = col.Item(i) else { continue };
            let id = d.GetId().map(take_pwstr).unwrap_or_default();
            out.push(Device { default: id == def_id, name: friendly_name(&d), id });
        }
        Ok(out)
    }
}

/// Active input devices (microphones).
pub fn inputs() -> Res<Vec<Device>> {
    list_devices(eCapture)
}

fn default_capture() -> Res<IMMDevice> {
    let en = enumerator()?;
    unsafe { en.GetDefaultAudioEndpoint(eCapture, eCommunications).or_else(|_| en.GetDefaultAudioEndpoint(eCapture, eMultimedia)) }
        .map_err(|e| format!("no input device: {}", e.message()))
}

fn capture_volume() -> Res<IAudioEndpointVolume> {
    unsafe { default_capture()?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.map_err(|e| e.message())
}

/// Current volume and mute state of the default microphone. Call with COM initialised.
pub fn mic_volume() -> Res<Volume> {
    let d = default_capture()?;
    let v = capture_volume()?;
    unsafe {
        let level = v.GetMasterVolumeLevelScalar().map_err(|e| e.message())?;
        let muted = v.GetMute().map_err(|e| e.message())?.as_bool();
        Ok(Volume { level: (level * 100.0).round() as u32, muted, device: friendly_name(&d) })
    }
}

/// Mute or unmute the default microphone.
pub fn set_mic_mute(mute: bool, mode: Mode) -> Res<Value> {
    let cur = mic_volume()?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("{} mic {}", if mute { "mute" } else { "unmute" }, cur.device), "now_muted": cur.muted}));
    }
    unsafe { capture_volume()?.SetMute(mute, std::ptr::null()) }.map_err(|e| e.message())?;
    Ok(json!({"mic_muted": mute}))
}

/// Make `id` the default input for every role. Apply path not exercised by tests.
pub fn set_default_input(id: &str, mode: Mode) -> Res<Value> {
    let devs = inputs()?;
    let d = devs.iter().find(|d| d.id == id || d.name.eq_ignore_ascii_case(id)).ok_or("no such input device")?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("make {} the default input", d.name)}));
    }
    unsafe {
        let pc: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL).map_err(|e| e.message())?;
        let w = wide(&d.id);
        for role in [eConsole.0, eMultimedia.0, eCommunications.0] {
            pc.SetDefaultEndpoint(PCWSTR(w.as_ptr()), role).ok().map_err(|e| e.message())?;
        }
    }
    Ok(json!({"default_input": d.name}))
}

// ---------------------------------------------------------------------------------------------------------------
// Volume mixer: one entry per process that has an audio session on the default output.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    /// 0 for the "System sounds" session
    pub pid: u32,
    pub name: String,
    /// full path of the process image (empty when Windows hides it); use it for the icon
    pub exe: String,
    /// 0..=100
    pub volume: u32,
    pub muted: bool,
}

struct RawSession {
    pid: u32,
    system: bool,
    display: String,
    vol: ISimpleAudioVolume,
}

/// Live, non-expired sessions of the default output. System sounds comes with pid 0.
fn raw_sessions() -> Res<Vec<RawSession>> {
    unsafe {
        let mgr: IAudioSessionManager2 = default_render()?.Activate(CLSCTX_ALL, None).map_err(|e| e.message())?;
        let en = mgr.GetSessionEnumerator().map_err(|e| e.message())?;
        let n = en.GetCount().map_err(|e| e.message())?;
        let mut out = vec![];
        for i in 0..n {
            let Ok(ctl) = en.GetSession(i) else { continue };
            if ctl.GetState().map(|s| s == AudioSessionStateExpired).unwrap_or(false) {
                continue;
            }
            let Ok(c2) = ctl.cast::<IAudioSessionControl2>() else { continue };
            let Ok(vol) = ctl.cast::<ISimpleAudioVolume>() else { continue };
            // IsSystemSoundsSession returns S_OK (true) or S_FALSE (false); the crate calls both "ok"
            let system = c2.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK;
            let pid = if system { 0 } else { c2.GetProcessId().unwrap_or(0) };
            if pid == 0 && !system {
                continue;
            }
            let display = ctl.GetDisplayName().map(take_pwstr).unwrap_or_default();
            out.push(RawSession { pid, system, display, vol });
        }
        Ok(out)
    }
}

/// "@%SystemRoot%\...,-123" style resource strings to text.
fn resolve_indirect(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let w = wide(s);
    let mut buf = [0u16; 260];
    let ok = unsafe { windows::Win32::UI::Shell::SHLoadIndirectString(PCWSTR(w.as_ptr()), &mut buf, None) }.is_ok();
    if ok { from_wide(&buf) } else { String::new() }
}

/// FileDescription of an exe ("Google Chrome"), when the file has one.
fn file_description(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    unsafe {
        let w = wide(path);
        let size = GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(w.as_ptr()), None, size, buf.as_mut_ptr() as *mut _).ok()?;
        let mut langs: Vec<(u16, u16)> = vec![];
        let tr = wide("\\VarFileInfo\\Translation");
        let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(buf.as_ptr() as *const _, PCWSTR(tr.as_ptr()), &mut p, &mut len).as_bool() && len >= 4 && !p.is_null() {
            let q = p as *const u16;
            for i in 0..(len / 4) as usize {
                langs.push((*q.add(i * 2), *q.add(i * 2 + 1)));
            }
        }
        langs.push((0x0409, 0x04b0));
        langs.push((0x0409, 0x04e4));
        for (lang, cp) in langs {
            let key = wide(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"));
            let mut vp: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut vl = 0u32;
            if VerQueryValueW(buf.as_ptr() as *const _, PCWSTR(key.as_ptr()), &mut vp, &mut vl).as_bool() && vl > 1 && !vp.is_null() {
                let sl = std::slice::from_raw_parts(vp as *const u16, vl as usize);
                let s = from_wide(sl).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        None
    }
}

fn exe_stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Mixer rows, one per process (sessions of the same pid are merged: loudest volume, muted only when all are).
pub fn sessions() -> Res<Vec<Session>> {
    let mut out: Vec<Session> = vec![];
    let mut muted_n: Vec<u32> = vec![];
    let mut total_n: Vec<u32> = vec![];
    for r in raw_sessions()? {
        let level = unsafe { r.vol.GetMasterVolume() }.map(|v| (v * 100.0).round() as u32).unwrap_or(100);
        let muted = unsafe { r.vol.GetMute() }.map(|m| m.as_bool()).unwrap_or(false);
        if let Some(i) = out.iter().position(|s| s.pid == r.pid) {
            out[i].volume = out[i].volume.max(level);
            total_n[i] += 1;
            muted_n[i] += muted as u32;
            continue;
        }
        let exe = if r.system { String::new() } else { process_path(r.pid) };
        let name = if r.system {
            "System sounds".to_string()
        } else {
            let d = resolve_indirect(&r.display);
            if !d.trim().is_empty() {
                d
            } else if let Some(fd) = file_description(&exe) {
                fd
            } else if !exe.is_empty() {
                exe_stem(&exe)
            } else {
                format!("Process {}", r.pid)
            }
        };
        out.push(Session { pid: r.pid, name, exe, volume: level, muted: false });
        muted_n.push(muted as u32);
        total_n.push(1);
    }
    for (i, s) in out.iter_mut().enumerate() {
        s.muted = muted_n[i] == total_n[i];
    }
    Ok(out)
}

fn session_of(s: &[Session], pid: u32) -> Res<&Session> {
    s.iter().find(|x| x.pid == pid).ok_or_else(|| "no audio session for this process".to_string())
}

/// Set the volume (0..=100) of every session of a process.
pub fn set_session_volume(pid: u32, level: u32, mode: Mode) -> Res<Value> {
    let level = level.min(100);
    if mode == Mode::DryRun {
        let all = sessions()?;
        let s = session_of(&all, pid)?;
        return Ok(json!({"dry_run": true, "would": format!("set volume of {} from {} to {level}", s.name, s.volume)}));
    }
    // Apply path queries raw_sessions() directly (avoids disk GetFileVersionInfoW I/O on every slider drag tick).
    let mut found = false;
    for r in raw_sessions()?.into_iter().filter(|r| r.pid == pid) {
        found = true;
        unsafe { r.vol.SetMasterVolume(level as f32 / 100.0, std::ptr::null()) }.map_err(|e| e.message())?;
    }
    if !found {
        return Err("no audio session for this process".into());
    }
    Ok(json!({"pid": pid, "volume": level}))
}

/// Mute or unmute every session of a process.
pub fn set_session_mute(pid: u32, mute: bool, mode: Mode) -> Res<Value> {
    if mode == Mode::DryRun {
        let all = sessions()?;
        let s = session_of(&all, pid)?;
        return Ok(json!({"dry_run": true, "would": format!("{} {}", if mute { "mute" } else { "unmute" }, s.name), "now_muted": s.muted}));
    }
    let mut found = false;
    for r in raw_sessions()?.into_iter().filter(|r| r.pid == pid) {
        found = true;
        unsafe { r.vol.SetMute(mute, std::ptr::null()) }.map_err(|e| e.message())?;
    }
    if !found {
        return Err("no audio session for this process".into());
    }
    Ok(json!({"pid": pid, "muted": mute}))
}

#[cfg(test)]
mod tests_mixer {
    use super::*;

    #[test]
    fn inputs_and_sessions_read_only() {
        let _c = Com::init();
        let ins = inputs().unwrap();
        println!("INPUTS {ins:#?}");
        let ss = sessions().unwrap();
        println!("SESSIONS {ss:#?}");
        if let Some(d) = ins.first() {
            let r = set_default_input(&d.id, Mode::DryRun).unwrap();
            assert!(r["dry_run"].as_bool().unwrap());
        }
        assert!(set_default_input("no-such-mic", Mode::DryRun).is_err());
        for s in &ss {
            assert!(s.volume <= 100);
            assert!(!s.name.is_empty());
            let r = set_session_volume(s.pid, 50, Mode::DryRun).unwrap();
            assert!(r["dry_run"].as_bool().unwrap());
            let r = set_session_mute(s.pid, !s.muted, Mode::DryRun).unwrap();
            assert!(r["dry_run"].as_bool().unwrap());
            println!("DRY {r}");
        }
        assert!(set_session_volume(u32::MAX, 10, Mode::DryRun).is_err());
        assert!(set_session_mute(u32::MAX, true, Mode::DryRun).is_err());
    }
}
