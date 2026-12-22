//! Wi-Fi networks for the Quick Settings Wi-Fi page (round 5): list, connect with a password, connect
//! automatically, disconnect, forget, hidden networks. Native WLAN API (wlanapi). Every change takes `Mode`;
//! DryRun never calls the changing API.
//! NOTE: since Windows 11 24H2 the visible-network list needs Location services on (HKLM ConsentStore\location).
//! When it is off, Windows itself shows only the connected network; `location_blocked` says so.
//! The password is only ever written into the profile XML that goes to WlanSetProfile. It is never logged,
//! returned or read back (WlanGetProfile is called without the plain-text-key flag).
use crate::settings::Mode;
use crate::util::*;
use serde_json::{Value, json};
use std::ffi::c_void;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::core::{GUID, PCWSTR, PWSTR};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub ssid: String,
    /// 0..100
    pub signal: u32,
    pub secured: bool,
    /// "Open", "WPA2-Personal", "WPA3-Personal", "WPA2-Enterprise", ...
    pub security: String,
    pub connected: bool,
    /// a saved profile exists (no password needed to connect)
    pub saved: bool,
    /// the saved profile connects automatically
    pub auto: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WlanState {
    pub has_adapter: bool,
    pub radio_on: bool,
    /// Location services are off: only the connected network can be listed
    pub location_blocked: bool,
    /// connected first, then strongest first; one row per SSID
    pub networks: Vec<Network>,
}

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_BAD_PROFILE: u32 = 1206;
const CONNECT_WAIT: Duration = Duration::from_secs(25);

// ---------------------------------------------------------------------------------------------------------------
// handle, interfaces

/// A WLAN client handle, closed on drop.
struct Wlan(HANDLE);

impl Wlan {
    fn open() -> Option<Wlan> {
        unsafe {
            let mut h = HANDLE::default();
            let mut ver = 0u32;
            if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
                return None;
            }
            Some(Wlan(h))
        }
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

#[derive(Clone, Copy)]
struct Iface {
    guid: GUID,
    /// the adapter's own state (known also while Location is off)
    up: bool,
}

fn ifaces(h: &Wlan) -> Vec<Iface> {
    let mut out = vec![];
    unsafe {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h.0, None, &mut list) == 0 && !list.is_null() {
            let l = &*list;
            let items = std::slice::from_raw_parts(l.InterfaceInfo.as_ptr(), l.dwNumberOfItems as usize);
            for it in items {
                out.push(Iface { guid: it.InterfaceGuid, up: it.isState == wlan_interface_state_connected });
            }
            WlanFreeMemory(list as *const _);
        }
    }
    out
}

/// Software and hardware radio of the interface are both on. None: the query failed.
fn radio_on(h: &Wlan, guid: &GUID) -> Option<bool> {
    unsafe {
        let mut sz = 0u32;
        let mut data: *mut c_void = std::ptr::null_mut();
        if WlanQueryInterface(h.0, guid, wlan_intf_opcode_radio_state, None, &mut sz, &mut data, None) != 0 || data.is_null() {
            return None;
        }
        let r = &*(data as *const WLAN_RADIO_STATE);
        let n = (r.dwNumberOfPhys as usize).min(r.PhyRadioState.len());
        let on = r.PhyRadioState[..n].iter().any(|p| p.dot11SoftwareRadioState == dot11_radio_state_on && p.dot11HardwareRadioState == dot11_radio_state_on);
        WlanFreeMemory(data);
        Some(on)
    }
}

fn ssid_str(s: &DOT11_SSID) -> String {
    String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(32)]).into_owned()
}

// ---------------------------------------------------------------------------------------------------------------
// visible networks and the current connection

#[derive(Clone, Debug)]
struct Vis {
    ssid: String,
    signal: u32,
    secured: bool,
    auth: i32,
    cipher: i32,
    connected: bool,
    has_profile: bool,
    profile: String,
}

/// The visible networks of one interface. Err = the Windows error code (5 = access denied).
fn visible(h: &Wlan, guid: &GUID) -> Result<Vec<Vis>, u32> {
    let mut out = vec![];
    unsafe {
        let mut nl: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        let r = WlanGetAvailableNetworkList(h.0, guid, 0, None, &mut nl);
        if r != 0 {
            return Err(r);
        }
        if nl.is_null() {
            return Ok(out);
        }
        let n = &*nl;
        for net in std::slice::from_raw_parts(n.Network.as_ptr(), n.dwNumberOfItems as usize) {
            let ssid = ssid_str(&net.dot11Ssid);
            if ssid.is_empty() {
                continue;
            }
            out.push(Vis {
                ssid,
                signal: net.wlanSignalQuality,
                secured: net.bSecurityEnabled.as_bool(),
                auth: net.dot11DefaultAuthAlgorithm.0,
                cipher: net.dot11DefaultCipherAlgorithm.0,
                connected: net.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                has_profile: net.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0,
                profile: from_wide(&net.strProfileName),
            });
        }
        WlanFreeMemory(nl as *const _);
    }
    Ok(out)
}

/// The network this interface is connected to right now (works even when the list is blocked).
fn current(h: &Wlan, guid: &GUID) -> Option<Vis> {
    unsafe {
        let mut sz = 0u32;
        let mut data: *mut c_void = std::ptr::null_mut();
        if WlanQueryInterface(h.0, guid, wlan_intf_opcode_current_connection, None, &mut sz, &mut data, None) != 0 || data.is_null() {
            return None;
        }
        let c = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
        let res = if c.isState == wlan_interface_state_connected {
            let profile = from_wide(&c.strProfileName);
            Some(Vis {
                ssid: ssid_str(&c.wlanAssociationAttributes.dot11Ssid),
                signal: c.wlanAssociationAttributes.wlanSignalQuality,
                secured: c.wlanSecurityAttributes.bSecurityEnabled.as_bool(),
                auth: c.wlanSecurityAttributes.dot11AuthAlgorithm.0,
                cipher: c.wlanSecurityAttributes.dot11CipherAlgorithm.0,
                connected: true,
                has_profile: !profile.is_empty(),
                profile,
            })
        } else {
            None
        };
        WlanFreeMemory(data);
        res.filter(|v| !v.ssid.is_empty())
    }
}

thread_local! {
    static COM: Com = Com::init();
}

/// COM for this thread until the thread ends. A guard per call would uninitialize COM while WinRT still
/// caches factories from it, and the next call would crash.
fn com_once() {
    COM.with(|_| {});
}

/// The connected Wi-Fi network from the connection manager (WinRT). It keeps working when Location services
/// are off and the WLAN API answers "access denied" for the current connection.
fn connected_fallback() -> Option<Vis> {
    use windows::Networking::Connectivity::*;
    com_once();
    let profiles = NetworkInformation::GetConnectionProfiles().ok()?;
    for p in profiles {
        if !p.IsWlanConnectionProfile().unwrap_or(false) {
            continue;
        }
        if p.GetNetworkConnectivityLevel().map(|l| l == NetworkConnectivityLevel::None).unwrap_or(true) {
            continue;
        }
        let ssid = p.WlanConnectionProfileDetails().ok().and_then(|d| d.GetConnectedSsid().ok()).map(|s| s.to_string()).filter(|s| !s.is_empty()).or_else(|| p.ProfileName().ok().map(|s| s.to_string()))?;
        let bars = p.GetSignalBars().ok().and_then(|b| b.Value().ok()).unwrap_or(4) as u32;
        return Some(Vis { ssid, signal: (bars * 20).min(100), secured: true, auth: 0, cipher: 0, connected: true, has_profile: false, profile: String::new() });
    }
    None
}

/// Security name from the `<authentication>` of a saved profile.
fn security_from_profile(xml: &str) -> Option<(String, bool)> {
    let a = xml_tag(xml, "authentication", 0)?;
    let (name, secured) = match a.to_ascii_lowercase().as_str() {
        "open" => ("Open", false),
        "shared" => ("WEP", true),
        "wpapsk" => ("WPA-Personal", true),
        "wpa" => ("WPA-Enterprise", true),
        "wpa2psk" => ("WPA2-Personal", true),
        "wpa2" => ("WPA2-Enterprise", true),
        "wpa3sae" => ("WPA3-Personal", true),
        "wpa3" | "wpa3ent" | "wpa3ent192" => ("WPA3-Enterprise", true),
        "owe" => ("Enhanced Open", true),
        _ => return None,
    };
    Some((name.to_string(), secured))
}

/// Security name from the auth and cipher algorithm numbers (DOT11_AUTH_ALGORITHM / DOT11_CIPHER_ALGORITHM).
fn security_name(auth: i32, cipher: i32, secured: bool) -> String {
    match auth {
        1 => {
            if cipher == 0 || !secured && cipher == 0 {
                "Open".into()
            } else if matches!(cipher, 1 | 5 | 0x101) {
                "WEP".into()
            } else {
                "Open".into()
            }
        }
        2 => "WEP".into(),
        3 => "WPA-Enterprise".into(),
        4 | 5 => "WPA-Personal".into(),
        6 => "WPA2-Enterprise".into(),
        7 => "WPA2-Personal".into(),
        8 | 11 => "WPA3-Enterprise".into(),
        9 => "WPA3-Personal".into(),
        10 => "Enhanced Open".into(),
        _ => {
            if secured {
                "Secured".into()
            } else {
                "Open".into()
            }
        }
    }
}

/// 802.1X networks: a password alone is not enough.
fn is_enterprise(auth: i32) -> bool {
    matches!(auth, 3 | 6 | 8 | 11)
}

// ---------------------------------------------------------------------------------------------------------------
// profiles

fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => o.push(c),
        }
    }
    o
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Text of the first `<tag>..</tag>` at or after byte `from`.
fn xml_tag(xml: &str, tag: &str, from: usize) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = xml.get(from..)?;
    let a = s.find(&open)? + open.len();
    let b = s[a..].find(&close)? + a;
    Some(xml_unescape(&s[a..b]))
}

fn hex_upper(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

/// Does this profile XML belong to `ssid`?
fn profile_has_ssid(xml: &str, ssid: &str) -> bool {
    let Some(i) = xml.find("<SSIDConfig>") else { return false };
    if xml_tag(xml, "name", i).map(|n| n == ssid).unwrap_or(false) {
        return true;
    }
    xml_tag(xml, "hex", i).map(|x| x.eq_ignore_ascii_case(&hex_upper(ssid.as_bytes()))).unwrap_or(false)
}

/// A profile name Windows accepts (it does not allow these characters).
fn profile_name(ssid: &str) -> String {
    ssid.chars().map(|c| if "\\/:*?\"<>|".contains(c) || (c as u32) < 0x20 { '_' } else { c }).collect()
}

/// (xml, flags) of a profile, without the key.
fn get_profile(h: &Wlan, guid: &GUID, name: &str) -> Option<(String, u32)> {
    if name.is_empty() {
        return None;
    }
    unsafe {
        let n = wide(name);
        let mut xml = PWSTR::null();
        let mut flags = 0u32;
        let r = WlanGetProfile(h.0, guid, PCWSTR(n.as_ptr()), None, &mut xml, Some(&mut flags), None);
        if r != 0 || xml.is_null() {
            return None;
        }
        let s = xml.to_string().unwrap_or_default();
        WlanFreeMemory(xml.0 as *const _);
        Some((s, flags))
    }
}

fn profile_names(h: &Wlan, guid: &GUID) -> Vec<String> {
    let mut out = vec![];
    unsafe {
        let mut pl: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
        if WlanGetProfileList(h.0, guid, None, &mut pl) == 0 && !pl.is_null() {
            let l = &*pl;
            for p in std::slice::from_raw_parts(l.ProfileInfo.as_ptr(), l.dwNumberOfItems as usize) {
                out.push(from_wide(&p.strProfileName));
            }
            WlanFreeMemory(pl as *const _);
        }
    }
    out
}

struct Saved {
    name: String,
    xml: String,
    flags: u32,
}

/// The saved profile of `ssid` on this interface. `hint` is the profile name the network list gave.
fn find_profile(h: &Wlan, guid: &GUID, ssid: &str, hint: &str) -> Option<Saved> {
    let mut tried: Vec<String> = vec![];
    let mut try_name = |name: &str| -> Option<Saved> {
        if name.is_empty() || tried.iter().any(|t| t == name) {
            return None;
        }
        tried.push(name.to_string());
        let (xml, flags) = get_profile(h, guid, name)?;
        if profile_has_ssid(&xml, ssid) { Some(Saved { name: name.to_string(), xml, flags }) } else { None }
    };
    if let Some(s) = try_name(hint) {
        return Some(s);
    }
    if let Some(s) = try_name(ssid) {
        return Some(s);
    }
    if let Some(s) = try_name(&profile_name(ssid)) {
        return Some(s);
    }
    for n in profile_names(h, guid) {
        if let Some(s) = try_name(&n) {
            return Some(s);
        }
    }
    None
}

fn is_auto(xml: &str) -> bool {
    xml_tag(xml, "connectionMode", 0).map(|m| m.eq_ignore_ascii_case("auto")).unwrap_or(false)
}

/// How a new profile secures the network.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sec {
    Open,
    /// "Enhanced Open" (OWE): no password, encrypted
    Owe,
    /// authentication, encryption
    Psk(&'static str, &'static str),
    Sae,
}

/// The WLANProfile v1 XML. The SSID goes in as hex and as name, both escaped.
fn profile_xml(name: &str, ssid: &str, hidden: bool, auto: bool, sec: Sec, password: Option<&str>) -> String {
    let (authn, enc) = match sec {
        Sec::Open => ("open", "none"),
        Sec::Owe => ("OWE", "AES"),
        Sec::Psk(a, e) => (a, e),
        Sec::Sae => ("WPA3SAE", "AES"),
    };
    let key = match (sec, password) {
        (Sec::Psk(..) | Sec::Sae, Some(p)) => {
            let hex64 = p.len() == 64 && p.bytes().all(|b| b.is_ascii_hexdigit());
            let kind = if hex64 && matches!(sec, Sec::Psk(..)) { "networkKey" } else { "passphrase" };
            format!("<sharedKey><keyType>{kind}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", xml_escape(p))
        }
        _ => String::new(),
    };
    format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{}</name><SSIDConfig><SSID><hex>{}</hex><name>{}</name></SSID>{}</SSIDConfig><connectionType>ESS</connectionType><connectionMode>{}</connectionMode><MSM><security><authEncryption><authentication>{authn}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>",
        xml_escape(name),
        hex_upper(ssid.as_bytes()),
        xml_escape(ssid),
        if hidden { "<nonBroadcast>true</nonBroadcast>" } else { "" },
        if auto { "auto" } else { "manual" },
    )
}

/// Save a profile. Err = (Windows error, reason code).
fn set_profile(h: &Wlan, guid: &GUID, flags: u32, xml: &str, overwrite: bool) -> Result<(), (u32, u32)> {
    unsafe {
        let x = wide(xml);
        let mut reason = 0u32;
        let r = WlanSetProfile(h.0, guid, flags, PCWSTR(x.as_ptr()), PCWSTR::null(), overwrite, None, &mut reason);
        if r == 0 { Ok(()) } else { Err((r, reason)) }
    }
}

fn delete_profile(h: &Wlan, guid: &GUID, name: &str) -> u32 {
    unsafe {
        let n = wide(name);
        WlanDeleteProfile(h.0, guid, PCWSTR(n.as_ptr()), None)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// messages

/// One short line for a WLAN reason code (from a connect notification or a bad profile).
fn reason_message(code: u32, enterprise: bool) -> String {
    const MSMSEC: std::ops::RangeInclusive<u32> = WLAN_REASON_CODE_MSMSEC_MIN..=WLAN_REASON_CODE_MSMSEC_MAX;
    if enterprise && (MSMSEC.contains(&code) || code == WLAN_REASON_CODE_IHV_SECURITY_ONEX_MISSING) {
        return "This network needs a sign-in the app cannot do (enterprise)".into();
    }
    match code {
        WLAN_REASON_CODE_MSMSEC_PSK_MISMATCH_SUSPECTED
        | WLAN_REASON_CODE_KEY_MISMATCH
        | WLAN_REASON_CODE_MSMSEC_KEY_START_TIMEOUT
        | WLAN_REASON_CODE_MSMSEC_KEY_SUCCESS_TIMEOUT
        | WLAN_REASON_CODE_PRE_SECURITY_FAILURE
        | WLAN_REASON_CODE_START_SECURITY_FAILURE
        | WLAN_REASON_CODE_SECURITY_FAILURE
        | WLAN_REASON_CODE_TOO_MANY_SECURITY_ATTEMPTS
        | WLAN_REASON_CODE_ROAMING_SECURITY_FAILURE => "Wrong password".into(),
        WLAN_REASON_CODE_MSMSEC_PROFILE_KEY_LENGTH
        | WLAN_REASON_CODE_MSMSEC_PROFILE_PSK_LENGTH
        | WLAN_REASON_CODE_MSMSEC_PROFILE_PASSPHRASE_CHAR
        | WLAN_REASON_CODE_MSMSEC_PROFILE_KEYMATERIAL_CHAR
        | WLAN_REASON_CODE_MSMSEC_PROFILE_KEY_UNMAPPED_CHAR => "The password is not valid (8 to 63 characters)".into(),
        WLAN_REASON_CODE_NO_VISIBLE_AP | WLAN_REASON_CODE_NETWORK_NOT_AVAILABLE => "The network is not in range".into(),
        WLAN_REASON_CODE_ASSOCIATION_FAILURE
        | WLAN_REASON_CODE_ASSOCIATION_TIMEOUT
        | WLAN_REASON_CODE_DISCONNECT_TIMEOUT
        | WLAN_REASON_CODE_ROAMING_FAILURE
        | WLAN_REASON_CODE_DRIVER_DISCONNECTED
        | WLAN_REASON_CODE_MSMSEC_AUTH_START_TIMEOUT
        | WLAN_REASON_CODE_MSMSEC_AUTH_SUCCESS_TIMEOUT => "The network did not answer".into(),
        WLAN_REASON_CODE_USER_CANCELLED | WLAN_REASON_CODE_MSMSEC_CANCELLED => "Connection cancelled".into(),
        WLAN_REASON_CODE_NETWORK_NOT_COMPATIBLE | WLAN_REASON_CODE_PROFILE_NOT_COMPATIBLE => "This PC cannot use this network's security".into(),
        0 => "Could not connect".into(),
        c => format!("Could not connect (code {c})"),
    }
}

/// One short line for a failed API call.
fn api_message(err: u32, reason: u32) -> String {
    match err {
        ERROR_ACCESS_DENIED => "Windows needs admin rights to change this saved network".into(),
        ERROR_BAD_PROFILE if reason != 0 => reason_message(reason, false),
        ERROR_BAD_PROFILE => "Windows rejected the network settings".into(),
        // ERROR_NOT_FOUND, ERROR_INVALID_STATE: the adapter is gone or not ready
        1168 | 5023 => "The Wi-Fi adapter is not ready".into(),
        e => format!("Windows error {e}"),
    }
}

fn location_denied() -> bool {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().any(|r| crate::settings::reg_string(r, KEY, "Value").map(|v| v.eq_ignore_ascii_case("deny")).unwrap_or(false))
}

// ---------------------------------------------------------------------------------------------------------------
// public API

fn merge(nets: &mut Vec<Network>, n: Network) {
    if let Some(e) = nets.iter_mut().find(|e| e.ssid == n.ssid) {
        let better = n.connected && !e.connected || (n.connected == e.connected && n.signal > e.signal);
        e.saved |= n.saved;
        e.auto |= n.auto;
        if better {
            e.signal = n.signal;
            e.secured = n.secured;
            e.security = n.security;
        } else {
            e.signal = e.signal.max(n.signal);
        }
        e.connected |= n.connected;
    } else {
        nets.push(n);
    }
}

/// The current list (fast, no scan).
pub fn state() -> WlanState {
    let mut st = WlanState::default();
    let Some(h) = Wlan::open() else { return st };
    let ifs = ifaces(&h);
    if ifs.is_empty() {
        return st;
    }
    st.has_adapter = true;
    let mut radio_known = false;
    let mut api_denied = false;
    for it in &ifs {
        match radio_on(&h, &it.guid) {
            Some(on) => {
                radio_known = true;
                st.radio_on |= on;
            }
            None => {}
        }
        let mut rows: Vec<Vis> = match visible(&h, &it.guid) {
            Ok(v) => v,
            Err(ERROR_ACCESS_DENIED) => {
                api_denied = true;
                vec![]
            }
            Err(_) => vec![],
        };
        if let Some(c) = current(&h, &it.guid) {
            match rows.iter_mut().find(|v| v.ssid == c.ssid) {
                Some(v) => {
                    v.connected = true;
                    if v.profile.is_empty() {
                        v.profile = c.profile.clone();
                        v.has_profile |= c.has_profile;
                    }
                }
                None => rows.push(c),
            }
        }
        for v in rows {
            let (saved, auto) = if v.has_profile {
                let auto = get_profile(&h, &it.guid, &v.profile).map(|(x, _)| is_auto(&x)).unwrap_or(false);
                (true, auto)
            } else {
                (false, false)
            };
            merge(
                &mut st.networks,
                Network { security: security_name(v.auth, v.cipher, v.secured), ssid: v.ssid, signal: v.signal, secured: v.secured, connected: v.connected, saved, auto },
            );
        }
    }
    if !st.networks.iter().any(|n| n.connected) {
        // Location services off: the WLAN API hides the current connection; the connection manager does not
        if let Some(c) = connected_fallback() {
            let found = ifs.iter().find_map(|it| find_profile(&h, &it.guid, &c.ssid, ""));
            let (security, secured) = found.as_ref().and_then(|s| security_from_profile(&s.xml)).unwrap_or_else(|| ("Secured".into(), true));
            merge(
                &mut st.networks,
                Network { ssid: c.ssid, signal: c.signal, secured, security, connected: true, saved: found.is_some(), auto: found.as_ref().map(|s| is_auto(&s.xml)).unwrap_or(false) },
            );
        }
    }
    if !radio_known {
        // the interface would not say: ask the radio manager
        com_once();
        st.radio_on = crate::settings::radios().ok().and_then(|r| r.into_iter().find(|(k, _)| k == "WiFi").map(|(_, on)| on)).unwrap_or(true);
    }
    st.networks.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)).then(a.ssid.cmp(&b.ssid)));
    st.location_blocked = api_denied || (location_denied() && st.networks.len() <= 1);
    st
}

/// Ask the adapter for a fresh scan (returns at once; call `state()` again after ~3 s).
pub fn scan() -> Res<()> {
    let h = Wlan::open().ok_or("No Wi-Fi adapter")?;
    let ifs = ifaces(&h);
    if ifs.is_empty() {
        return Err("No Wi-Fi adapter".into());
    }
    let mut last = 0u32;
    let mut ok = false;
    for it in &ifs {
        let r = unsafe { WlanScan(h.0, &it.guid, None, None, None) };
        if r == 0 {
            ok = true;
        } else {
            last = r;
        }
    }
    if ok {
        Ok(())
    } else if ifs.iter().all(|i| radio_on(&h, &i.guid) == Some(false)) {
        Err("Wi-Fi is off".into())
    } else if last == ERROR_ACCESS_DENIED {
        Err("Windows blocked the scan (turn on Location services)".into())
    } else {
        Err(api_message(last, 0))
    }
}

/// Where to act for `ssid`: the interface that sees it (else the first one) and what it sees.
fn locate(h: &Wlan, ifs: &[Iface], ssid: &str) -> (Iface, Option<Vis>) {
    for it in ifs {
        let mut rows = visible(h, &it.guid).unwrap_or_default();
        if let Some(c) = current(h, &it.guid) {
            if !rows.iter().any(|v| v.ssid == c.ssid) {
                rows.push(c);
            }
        }
        if let Some(v) = rows.into_iter().filter(|v| v.ssid == ssid).max_by_key(|v| (v.connected, v.signal)) {
            return (*it, Some(v));
        }
    }
    (ifs.first().copied().unwrap_or(Iface { guid: GUID::zeroed(), up: false }), None)
}

/// The profile of `ssid` on any interface.
fn find_saved(h: &Wlan, ifs: &[Iface], first: &Iface, ssid: &str, hint: &str) -> Option<(Iface, Saved)> {
    if let Some(s) = find_profile(h, &first.guid, ssid, hint) {
        return Some((*first, s));
    }
    for it in ifs.iter().filter(|i| i.guid != first.guid) {
        if let Some(s) = find_profile(h, &it.guid, ssid, "") {
            return Some((*it, s));
        }
    }
    None
}

/// What a connect will do, worked out from read-only calls.
enum Plan {
    /// connect with the saved profile as it is
    Saved(String),
    /// write this profile, then connect; `existing` = (name, flags) of a profile that gets replaced
    New { sec: Sec, existing: Option<(String, u32)> },
}

fn plan(ssid: &str, pw: Option<&str>, hidden: bool, vis: Option<&Vis>, saved: Option<&Saved>) -> Res<Plan> {
    if let (Some(s), None) = (saved, pw) {
        return Ok(Plan::Saved(s.name.clone()));
    }
    let sec = match vis {
        Some(v) => {
            if is_enterprise(v.auth) {
                return Err("This network needs a sign-in the app cannot do (enterprise)".into());
            }
            match v.auth {
                1 if security_name(v.auth, v.cipher, v.secured) == "Open" => Sec::Open,
                1 | 2 => return Err("This network uses WEP, which is not supported".into()),
                3 | 4 | 5 => Sec::Psk("WPAPSK", if v.cipher == 4 { "AES" } else { "TKIP" }),
                7 => Sec::Psk("WPA2PSK", if v.cipher == 2 { "TKIP" } else { "AES" }),
                9 => Sec::Sae,
                10 => Sec::Owe,
                _ if v.secured => Sec::Psk("WPA2PSK", "AES"),
                _ => Sec::Open,
            }
        }
        None if hidden => {
            if pw.is_some() { Sec::Psk("WPA2PSK", "AES") } else { Sec::Open }
        }
        None => return Err("The network is not in range".into()),
    };
    if matches!(sec, Sec::Psk(..) | Sec::Sae) {
        let p = pw.ok_or("Enter the password")?;
        let hex64 = p.len() == 64 && p.bytes().all(|b| b.is_ascii_hexdigit()) && matches!(sec, Sec::Psk(..));
        if !hex64 && !(8..=63).contains(&p.len()) {
            return Err("The password must be 8 to 63 characters".into());
        }
    }
    let _ = ssid;
    Ok(Plan::New { sec, existing: saved.map(|s| (s.name.clone(), s.flags)) })
}

/// Shared state between the connect call and the Windows notification thread.
struct Waiter {
    ssid: Vec<u8>,
    guid: GUID,
    res: Mutex<Option<Result<(), u32>>>,
    /// why the last single attempt failed (used when no end comes in time)
    fail: Mutex<Option<u32>>,
    cv: Condvar,
}

unsafe extern "system" fn on_acm(data: *mut L2_NOTIFICATION_DATA, ctx: *mut c_void) {
    unsafe {
        if data.is_null() || ctx.is_null() {
            return;
        }
        let d = &*data;
        if d.NotificationSource != WLAN_NOTIFICATION_SOURCE_ACM {
            return;
        }
        let w = &*(ctx as *const Waiter);
        if d.InterfaceGuid != w.guid {
            return;
        }
        let code = d.NotificationCode;
        let is_done = code == wlan_notification_acm_connection_complete.0 as u32;
        let is_fail = code == wlan_notification_acm_connection_attempt_fail.0 as u32;
        if !(is_done || is_fail) || d.pData.is_null() || (d.dwDataSize as usize) < std::mem::size_of::<WLAN_CONNECTION_NOTIFICATION_DATA>() {
            return;
        }
        let c = &*(d.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA);
        let s = &c.dot11Ssid;
        if s.ucSSID[..(s.uSSIDLength as usize).min(32)] != w.ssid[..] {
            return;
        }
        let r = if is_done && c.wlanReasonCode == WLAN_REASON_CODE_SUCCESS {
            Ok(())
        } else {
            Err(if c.wlanReasonCode == 0 { WLAN_REASON_CODE_UNKNOWN } else { c.wlanReasonCode })
        };
        // one attempt failed: Windows may try the next access point of the same network and still get in. The end
        // is "connection complete", with its own reason
        if is_fail {
            if let (Err(code), Ok(mut f)) = (r, w.fail.lock()) {
                *f = Some(code);
            }
            return;
        }
        if let Ok(mut g) = w.res.lock() {
            if g.is_none() {
                *g = Some(r);
            }
            w.cv.notify_all();
        }
    }
}

/// Connect to `ssid`. `password`: None for open or saved networks. `auto`: connect automatically later.
/// `hidden`: the network does not broadcast its name. Blocks until connected or failed (up to ~25 s).
/// Err = one short line for the page ("Wrong password", "The network did not answer", ...).
pub fn connect(ssid: &str, password: Option<&str>, auto: bool, hidden: bool, mode: Mode) -> Res<Value> {
    if ssid.is_empty() || ssid.len() > 32 {
        return Err("Enter the network name (up to 32 characters)".into());
    }
    let pw = password.filter(|p| !p.is_empty());
    let h = Wlan::open().ok_or("No Wi-Fi adapter")?;
    let ifs = ifaces(&h);
    if ifs.is_empty() {
        return Err("No Wi-Fi adapter".into());
    }
    let (first, vis) = locate(&h, &ifs, ssid);
    let hint = vis.as_ref().map(|v| v.profile.clone()).unwrap_or_default();
    let found = find_saved(&h, &ifs, &first, ssid, &hint);
    // the interface that holds the profile wins; otherwise the one that sees the network
    let it = found.as_ref().map(|(i, _)| *i).unwrap_or(first);
    let saved = found.map(|(_, s)| s);
    let enterprise = vis.as_ref().map(|v| is_enterprise(v.auth)).unwrap_or(false);
    let plan = plan(ssid, pw, hidden, vis.as_ref(), saved.as_ref())?;
    let already = vis.as_ref().map(|v| v.connected).unwrap_or(false) && matches!(plan, Plan::Saved(_));

    if mode == Mode::DryRun {
        let would = match &plan {
            _ if already => format!("stay connected to {ssid} (already connected)"),
            Plan::Saved(n) => format!("connect to {ssid} with the saved profile \"{n}\""),
            Plan::New { sec, existing } => format!(
                "{} a {}{} profile for {ssid} ({}) and connect",
                if existing.is_some() { "replace" } else { "create" },
                if auto { "automatic " } else { "manual " },
                if hidden { "hidden-network" } else { "network" },
                match sec {
                    Sec::Open => "open".to_string(),
                    Sec::Owe => "Enhanced Open".to_string(),
                    Sec::Psk(a, _) => a.to_string(),
                    Sec::Sae => "WPA3SAE".to_string(),
                }
            ),
        };
        return Ok(json!({"dry_run": true, "would": would}));
    }

    // ---- changing calls start here ----
    if radio_on(&h, &it.guid) == Some(false) {
        return Err("Wi-Fi is off".into());
    }
    if already {
        return Ok(json!({"connected": ssid, "already": true}));
    }
    let mut created: Option<String> = None;
    let mut replaced = false;
    let profile = match plan {
        Plan::Saved(n) => n,
        Plan::New { sec, existing } => {
            let (name, flags) = match &existing {
                Some((n, f)) => (n.clone(), *f & WLAN_PROFILE_USER),
                None => (profile_name(ssid), WLAN_PROFILE_USER),
            };
            let xml = profile_xml(&name, ssid, hidden, auto, sec, pw);
            set_profile(&h, &it.guid, flags, &xml, true).map_err(|(e, r)| api_message(e, r))?;
            if existing.is_none() {
                created = Some(name.clone());
            } else {
                replaced = true;
            }
            name
        }
    };

    let waiter = Arc::new(Waiter { ssid: ssid.as_bytes().to_vec(), guid: it.guid, res: Mutex::new(None), fail: Mutex::new(None), cv: Condvar::new() });
    let ctx = Arc::into_raw(waiter.clone());
    let reg = unsafe { WlanRegisterNotification(h.0, WLAN_NOTIFICATION_SOURCE_ACM, true, Some(on_acm), Some(ctx as *const c_void), None, None) };
    let outcome: Res<()> = (|| {
        if reg != 0 {
            return Err(api_message(reg, 0));
        }
        let pn = wide(&profile);
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(pn.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };
        let r = unsafe { WlanConnect(h.0, &it.guid, &params, None) };
        if r != 0 {
            return Err(api_message(r, 0));
        }
        let g = waiter.res.lock().map_err(|_| "Could not connect".to_string())?;
        let (g, _) = waiter.cv.wait_timeout_while(g, CONNECT_WAIT, |r| r.is_none()).map_err(|_| "Could not connect".to_string())?;
        match &*g {
            Some(Ok(())) => Ok(()),
            Some(Err(code)) => Err(reason_message(*code, enterprise)),
            None => match waiter.fail.lock().ok().and_then(|f| *f) {
                Some(code) => Err(reason_message(code, enterprise)),
                None => Err("The network did not answer".into()),
            },
        }
    })();
    if outcome.is_err() {
        if let Some(n) = &created {
            // a wrong password must not stay saved
            delete_profile(&h, &it.guid, n);
        } else if let (true, Some(s)) = (replaced, &saved) {
            // the profile that worked before comes back (its key is still Windows' own encrypted one)
            let _ = set_profile(&h, &it.guid, s.flags & WLAN_PROFILE_USER, &s.xml, true);
        }
    }
    unsafe {
        WlanRegisterNotification(h.0, WLAN_NOTIFICATION_SOURCE_NONE, true, None, None, None, None);
    }
    drop(h); // closing the handle waits for running callbacks
    drop(unsafe { Arc::from_raw(ctx) });
    outcome?;
    Ok(json!({"connected": ssid, "saved": true}))
}

pub fn disconnect(mode: Mode) -> Res<Value> {
    let h = Wlan::open().ok_or("No Wi-Fi adapter")?;
    let ifs = ifaces(&h);
    let (it, cur) = match ifs.iter().find_map(|i| current(&h, &i.guid).map(|c| (*i, c))) {
        Some(x) => x,
        // Location services off: the WLAN API hides the connection, the connection manager still knows it
        None => match (ifs.iter().find(|i| i.up).or(ifs.first()), connected_fallback()) {
            (Some(i), Some(c)) => (*i, c),
            _ => return Err("Not connected to Wi-Fi".into()),
        },
    };
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("disconnect from {}", cur.ssid)}));
    }
    let r = unsafe { WlanDisconnect(h.0, &it.guid, None) };
    if r != 0 {
        return Err(api_message(r, 0));
    }
    Ok(json!({"disconnected": cur.ssid}))
}

/// Delete the saved profile of `ssid`.
pub fn forget(ssid: &str, mode: Mode) -> Res<Value> {
    let h = Wlan::open().ok_or("No Wi-Fi adapter")?;
    let ifs = ifaces(&h);
    if ifs.is_empty() {
        return Err("No Wi-Fi adapter".into());
    }
    // a profile can sit on more than one interface
    let mut hits: Vec<(Iface, Saved)> = vec![];
    for it in &ifs {
        let hint = visible(&h, &it.guid).ok().and_then(|v| v.into_iter().find(|v| v.ssid == ssid).map(|v| v.profile)).unwrap_or_default();
        if let Some(s) = find_profile(&h, &it.guid, ssid, &hint) {
            hits.push((*it, s));
        }
    }
    if hits.is_empty() {
        return Err("This network is not saved".into());
    }
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("delete the saved profile \"{}\" of {ssid}", hits[0].1.name)}));
    }
    for (it, s) in &hits {
        let r = delete_profile(&h, &it.guid, &s.name);
        if r != 0 {
            return Err(api_message(r, 0));
        }
    }
    Ok(json!({"forgot": ssid}))
}

/// Turn "connect automatically" on/off for a saved network.
pub fn set_auto(ssid: &str, auto: bool, mode: Mode) -> Res<Value> {
    let h = Wlan::open().ok_or("No Wi-Fi adapter")?;
    let ifs = ifaces(&h);
    if ifs.is_empty() {
        return Err("No Wi-Fi adapter".into());
    }
    let (first, vis) = locate(&h, &ifs, ssid);
    let hint = vis.map(|v| v.profile).unwrap_or_default();
    let (it, s) = find_saved(&h, &ifs, &first, ssid, &hint).ok_or("This network is not saved")?;
    let word = if auto { "auto" } else { "manual" };
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("set {ssid} to connect {}", if auto { "automatically" } else { "manually" })}));
    }
    if is_auto(&s.xml) == auto {
        return Ok(json!({"ssid": ssid, "auto": auto}));
    }
    if s.flags & WLAN_PROFILE_GROUP_POLICY != 0 {
        return Err("Your organization manages this network".into());
    }
    let xml = set_connection_mode(&s.xml, word).ok_or("Windows rejected the network settings")?;
    set_profile(&h, &it.guid, s.flags & WLAN_PROFILE_USER, &xml, true).map_err(|(e, r)| api_message(e, r))?;
    Ok(json!({"ssid": ssid, "auto": auto}))
}

/// The profile XML with `<connectionMode>` set to `mode` (added after `<connectionType>` when missing).
fn set_connection_mode(xml: &str, mode: &str) -> Option<String> {
    if let (Some(a), Some(b)) = (xml.find("<connectionMode>"), xml.find("</connectionMode>")) {
        if a < b {
            return Some(format!("{}<connectionMode>{mode}</connectionMode>{}", &xml[..a], &xml[b + "</connectionMode>".len()..]));
        }
    }
    let t = "</connectionType>";
    let i = xml.find(t)? + t.len();
    Some(format!("{}<connectionMode>{mode}</connectionMode>{}", &xml[..i], &xml[i..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_and_profile_xml() {
        assert_eq!(xml_escape("a&b<c>\"d'\u{1}"), "a&amp;b&lt;c&gt;&quot;d&apos;");
        assert_eq!(xml_unescape("a&amp;b&lt;c"), "a&b<c");
        let x = profile_xml("My <net>", "My <net>", true, true, Sec::Psk("WPA2PSK", "AES"), Some("p&ss\"<w>rd1"));
        assert!(x.contains("<name>My &lt;net&gt;</name>"));
        assert!(x.contains("<nonBroadcast>true</nonBroadcast>"));
        assert!(x.contains("<connectionMode>auto</connectionMode>"));
        assert!(x.contains("<authentication>WPA2PSK</authentication><encryption>AES</encryption>"));
        assert!(x.contains("<keyMaterial>p&amp;ss&quot;&lt;w&gt;rd1</keyMaterial>"));
        assert!(x.contains("<protected>false</protected>"));
        assert!(profile_has_ssid(&x, "My <net>"));
        assert!(!profile_has_ssid(&x, "Other"));
        let o = profile_xml("Cafe", "Cafe", false, false, Sec::Open, Some("ignored"));
        assert!(o.contains("<authentication>open</authentication><encryption>none</encryption>"));
        assert!(!o.contains("keyMaterial") && !o.contains("nonBroadcast") && !o.contains("ignored"));
        assert!(o.contains("<connectionMode>manual</connectionMode>"));
        let s = profile_xml("H", "H", false, true, Sec::Sae, Some("12345678"));
        assert!(s.contains("<authentication>WPA3SAE</authentication>"));
        let hx = profile_xml("H", "H", false, true, Sec::Psk("WPA2PSK", "AES"), Some(&"a".repeat(64)));
        assert!(hx.contains("<keyType>networkKey</keyType>"));
    }

    #[test]
    fn connection_mode_edit() {
        let x = profile_xml("N", "N", false, true, Sec::Open, None);
        let m = set_connection_mode(&x, "manual").unwrap();
        assert!(m.contains("<connectionMode>manual</connectionMode>") && !m.contains(">auto<"));
        assert!(is_auto(&x) && !is_auto(&m));
        let none = "<WLANProfile><connectionType>ESS</connectionType></WLANProfile>";
        assert!(set_connection_mode(none, "auto").unwrap().contains("<connectionMode>auto</connectionMode>"));
    }

    #[test]
    fn security_names() {
        assert_eq!(security_name(1, 0, false), "Open");
        assert_eq!(security_name(1, 257, true), "WEP");
        assert_eq!(security_name(7, 4, true), "WPA2-Personal");
        assert_eq!(security_name(9, 4, true), "WPA3-Personal");
        assert_eq!(security_name(6, 4, true), "WPA2-Enterprise");
        assert!(is_enterprise(6) && !is_enterprise(7));
    }

    #[test]
    fn reason_messages() {
        assert_eq!(reason_message(WLAN_REASON_CODE_MSMSEC_PSK_MISMATCH_SUSPECTED, false), "Wrong password");
        assert_eq!(reason_message(WLAN_REASON_CODE_ASSOCIATION_TIMEOUT, false), "The network did not answer");
        assert_eq!(reason_message(WLAN_REASON_CODE_MSMSEC_AUTH_START_TIMEOUT, true), "This network needs a sign-in the app cannot do (enterprise)");
        assert_eq!(reason_message(WLAN_REASON_CODE_MSMSEC_PROFILE_PSK_LENGTH, false), "The password is not valid (8 to 63 characters)");
        assert!(reason_message(123456789, false).starts_with("Could not connect"));
        assert!(api_message(ERROR_ACCESS_DENIED, 0).contains("admin"));
    }

    #[test]
    fn plan_rules() {
        let v = |auth, cipher| Vis { ssid: "N".into(), signal: 50, secured: auth != 1, auth, cipher, connected: false, has_profile: false, profile: String::new() };
        assert!(matches!(plan("N", None, false, Some(&v(1, 0)), None), Ok(Plan::New { sec: Sec::Open, .. })));
        assert!(matches!(plan("N", Some("12345678"), false, Some(&v(7, 4)), None), Ok(Plan::New { sec: Sec::Psk("WPA2PSK", "AES"), .. })));
        assert!(matches!(plan("N", Some("12345678"), false, Some(&v(9, 4)), None), Ok(Plan::New { sec: Sec::Sae, .. })));
        assert_eq!(plan("N", None, false, Some(&v(7, 4)), None).err().unwrap(), "Enter the password");
        assert_eq!(plan("N", Some("short"), false, Some(&v(7, 4)), None).err().unwrap(), "The password must be 8 to 63 characters");
        assert!(plan("N", Some("12345678"), false, Some(&v(6, 4)), None).err().unwrap().contains("enterprise"));
        assert!(plan("N", None, false, None, None).is_err());
        assert!(matches!(plan("N", Some("12345678"), true, None, None), Ok(Plan::New { sec: Sec::Psk("WPA2PSK", "AES"), .. })));
        let s = Saved { name: "N".into(), xml: String::new(), flags: 0 };
        assert!(matches!(plan("N", None, false, Some(&v(7, 4)), Some(&s)), Ok(Plan::Saved(_))));
        assert_eq!(profile_name("a/b:c"), "a_b_c");
    }

    /// Read-only against the real adapter: list, scan, and DryRun of every change. By hand only
    /// (`cargo test -p rtbcore real_state_and_dry_runs -- --ignored`): it hung for over 20 minutes on 2026-11-29 while
    /// another test process used Wi-Fi at the same time (two worktrees testing at once).
    #[test]
    #[ignore = "hangs while another process scans Wi-Fi; run by hand"]
    fn real_state_and_dry_runs() {
        let st = state();
        println!("has_adapter={} radio_on={} location_blocked={}", st.has_adapter, st.radio_on, st.location_blocked);
        for n in &st.networks {
            println!("  {n:?}");
        }
        println!("location_denied (registry) = {}", location_denied());
        println!("scan: {:?}", scan());
        if let Some(c) = st.networks.iter().find(|n| n.connected) {
            let r = connect(&c.ssid, None, true, false, Mode::DryRun);
            println!("dry connect: {r:?}");
            assert!(r.unwrap()["dry_run"].as_bool().unwrap());
            if c.saved {
                println!("dry forget: {:?}", forget(&c.ssid, Mode::DryRun));
                println!("dry set_auto: {:?}", set_auto(&c.ssid, !c.auto, Mode::DryRun));
            }
            println!("dry disconnect: {:?}", disconnect(Mode::DryRun));
            let r = connect("rtb-test-open-net", Some("password123"), false, true, Mode::DryRun).unwrap();
            println!("dry hidden connect: {r}");
            assert!(r["dry_run"].as_bool().unwrap());
            assert!(!r.to_string().contains("password123"));
        }
    }
}
