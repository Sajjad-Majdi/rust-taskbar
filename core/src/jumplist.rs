//! Windows Jump Lists (G8): Pinned, Frequent, Recent, app custom categories, and Tasks ("New private window",
//! "New tab", ...), including `{GUID}\...` desktop apps.
//!
//! Combines:
//! 1. `IApplicationDocumentLists` (`ADLT_RECENT` + `ADLT_FREQUENT`) for both AUMID and `{GUID}` apps.
//! 2. `%APPDATA%\Microsoft\Windows\Recent\AutomaticDestinations\<AppIDHash>.automaticDestinations-ms` (OLE Compound
//!    File `DestList` stream + numbered `IShellLinkW` streams) for Pinned and Frequent entries.
//! 3. `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations\<AppIDHash>.customDestinations-ms` for app-defined
//!    custom categories and Tasks.
//!
//! Designed to run exclusively on a worker thread (COM STA/MTA initialized), never on the UI thread.
use crate::settings::Mode;
use crate::util::*;
use std::collections::HashSet;
use std::path::Path;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, Interface, PCWSTR};

const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xF29F85E0_4FF9_1068_AB91_08002B27B3D9), pid: 2 };
const PKEY_IS_SEPARATOR: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 6 };
const CLSID_SHELL_LINK_VAL: GUID = GUID::from_u128(0x00021401_0000_0000_C000_000000000046);
const CUSTOM_FOOTER: u32 = 0xABFB_30BA;
const MAX_JUMP_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpItem {
    pub title: String,
    pub target: String,
    pub args: String,
    pub work_dir: String,
    pub is_task: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpSection {
    pub title: String,
    pub items: Vec<JumpItem>,
}

/// Windows Shell AppID CRC-64 hash (16 lowercase hex digits) matching `.automaticDestinations-ms` and
/// `.customDestinations-ms` filenames.
/// Uses reflected polynomial `0x92C64265D32139A4` over UTF-16LE bytes of the uppercased AppID.
pub fn appid_hash(app_id: &str) -> String {
    const POLY: u64 = 0x92C6_4265_D321_39A4;
    let mut table = [0u64; 256];
    for i in 0..256u64 {
        let mut c = i;
        for _ in 0..8 {
            if c & 1 != 0 {
                c = (c >> 1) ^ POLY;
            } else {
                c >>= 1;
            }
        }
        table[i as usize] = c;
    }
    let mut crc = 0xFFFF_FFFF_FFFF_FFFFu64;
    for unit in app_id.to_uppercase().encode_utf16() {
        let lo = (unit & 0xFF) as u8;
        let hi = (unit >> 8) as u8;
        crc = table[((crc as u8) ^ lo) as usize] ^ (crc >> 8);
        crc = table[((crc as u8) ^ hi) as usize] ^ (crc >> 8);
    }
    format!("{crc:016x}")
}

/// Convert an executable path into Windows KnownFolder `{GUID}\relative` form when it lives under a standard folder.
pub fn normalize_known_folder_path(exe_path: &str) -> Option<String> {
    if exe_path.is_empty() {
        return None;
    }
    let clean = exe_path.replace('/', "\\");
    let low = clean.to_lowercase();
    let pairs: [(&str, Option<String>); 7] = [
        ("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}", std::env::var("SystemRoot").ok().map(|s| format!(r"{s}\System32"))),
        ("{F38BF404-1D43-42F2-9305-67DE0B28FC23}", std::env::var("SystemRoot").ok()),
        ("{6D809377-6AF0-444B-8957-A3773F02200E}", std::env::var("ProgramFiles").ok()),
        ("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}", std::env::var("ProgramFiles(x86)").ok()),
        ("{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}", std::env::var("LOCALAPPDATA").ok()),
        ("{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}", std::env::var("APPDATA").ok()),
        ("{5E6C858F-0E22-4760-9AFE-EA3317B67173}", std::env::var("USERPROFILE").ok()),
    ];
    for (guid, prefix) in pairs {
        let Some(p) = prefix.filter(|s| !s.is_empty()) else { continue };
        let pl = p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
        if low.starts_with(&pl) && clean.as_bytes().get(pl.len()) == Some(&b'\\') {
            return Some(format!("{guid}{}", &clean[pl.len()..]));
        }
    }
    None
}

/// Candidate AppIDs to probe for an app (AUMID, `{GUID}\...` id, KnownFolder-normalized exe path, raw exe path).
pub fn candidate_app_ids(app_id: &str, exe_path: &str) -> Vec<String> {
    let mut out = vec![];
    let mut push_unique = |s: String| {
        let s = s.trim().to_string();
        if !s.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&s)) {
            out.push(s);
        }
    };
    push_unique(app_id.to_string());
    if let Some(norm) = normalize_known_folder_path(exe_path) {
        push_unique(norm);
    }
    if !exe_path.is_empty() {
        push_unique(exe_path.to_string());
    }
    out
}

fn resolve_indirect(s: &str) -> String {
    let t = s.trim();
    if !t.starts_with('@') {
        return t.to_string();
    }
    let w = wide(t);
    let mut buf = [0u16; 260];
    let ok = unsafe { SHLoadIndirectString(PCWSTR(w.as_ptr()), &mut buf, None) }.is_ok();
    if ok {
        let r = from_wide(&buf);
        if !r.trim().is_empty() {
            return r.trim().to_string();
        }
    }
    String::new()
}

/// Extract a JumpItem from an `IShellLinkW` (returns `None` for separator entries or empty links).
fn item_from_shell_link(link: &IShellLinkW, is_task: bool) -> Option<JumpItem> {
    unsafe {
        let mut title = String::new();
        if let Ok(ps) = link.cast::<IPropertyStore>() {
            if let Ok(mut pv) = ps.GetValue(&PKEY_IS_SEPARATOR) {
                let is_sep = PropVariantToBoolean(&pv).map(|b| b.as_bool()).unwrap_or(false);
                let _ = PropVariantClear(&mut pv);
                if is_sep {
                    return None;
                }
            }
            if let Ok(mut pv) = ps.GetValue(&PKEY_TITLE) {
                if let Ok(b) = PropVariantToBSTR(&pv) {
                    let s = resolve_indirect(&b.to_string());
                    if !s.is_empty() {
                        title = s;
                    }
                }
                let _ = PropVariantClear(&mut pv);
            }
        }
        let mut path_buf = [0u16; 520];
        let _ = link.GetPath(&mut path_buf, std::ptr::null_mut(), 0);
        let mut target = from_wide(&path_buf);
        if target.is_empty() {
            if let Ok(pidl) = link.GetIDList() {
                if !pidl.is_null() {
                    if let Ok(p) = SHGetNameFromIDList(pidl, SIGDN_FILESYSPATH) {
                        target = take_pwstr(p);
                    }
                    if title.is_empty() {
                        if let Ok(p) = SHGetNameFromIDList(pidl, SIGDN_NORMALDISPLAY) {
                            title = take_pwstr(p);
                        }
                    }
                    CoTaskMemFree(Some(pidl as *const _));
                }
            }
        }
        let mut args_buf = [0u16; 520];
        let _ = link.GetArguments(&mut args_buf);
        let args = from_wide(&args_buf);
        let mut dir_buf = [0u16; 520];
        let _ = link.GetWorkingDirectory(&mut dir_buf);
        let work_dir = from_wide(&dir_buf);
        if title.is_empty() {
            let mut desc_buf = [0u16; 260];
            let _ = link.GetDescription(&mut desc_buf);
            let d = resolve_indirect(&from_wide(&desc_buf));
            if !d.is_empty() {
                title = d;
            }
        }
        if title.is_empty() && !target.is_empty() {
            title = Path::new(&target).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| target.clone());
        }
        if title.is_empty() || (target.is_empty() && args.is_empty()) {
            return None;
        }
        Some(JumpItem { title, target, args, work_dir, is_task })
    }
}

/// Parsed entry from an `.automaticDestinations-ms` `DestList` stream.
#[derive(Clone, Debug, PartialEq)]
pub struct DestEntry {
    pub entry_id: u32,
    pub access_count: f32,
    pub pin_status: i32,
    pub path: String,
    /// last opened, Unix seconds
    pub last: u64,
}

/// Strictly bounds-checked parser for Windows `DestList` binary stream (versions 1, 3, and 4).
pub fn parse_dest_list(data: &[u8]) -> Vec<DestEntry> {
    if data.len() < 32 {
        return vec![];
    }
    let u32_at = |o: usize| -> Option<u32> { data.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())) };
    let i32_at = |o: usize| -> Option<i32> { data.get(o..o + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap())) };
    let u16_at = |o: usize| -> Option<u16> { data.get(o..o + 2).map(|b| u16::from_le_bytes(b.try_into().unwrap())) };

    let version = u32_at(0).unwrap_or(0);
    let total = u32_at(4).unwrap_or(0).min(256) as usize;
    let (fixed_len, trailing_len, count_is_u32) = match version {
        1 => (112usize, 0usize, false),
        // 6: current Windows 11, the same entry
        3 | 4 | 6 => (128usize, 4usize, true),
        _ => return vec![],
    };
    let mut off = 32usize;
    let mut out = Vec::with_capacity(total.min(64));
    for _ in 0..total {
        if off.checked_add(fixed_len + 2).is_none_or(|end| end > data.len()) {
            break;
        }
        let Some(entry_id) = u32_at(off + 88) else { break };
        let access_count = if count_is_u32 {
            u32_at(off + 116).unwrap_or(0) as f32
        } else {
            f32::from_bits(u32_at(off + 92).unwrap_or(0))
        };
        let pin_status = i32_at(off + 108).unwrap_or(-1);
        let Some(chars) = u16_at(off + fixed_len) else { break };
        let str_start = off + fixed_len + 2;
        let byte_len = (chars as usize).saturating_mul(2);
        let Some(str_end) = str_start.checked_add(byte_len) else { break };
        if str_end > data.len() {
            break;
        }
        let u16s: Vec<u16> = data[str_start..str_end].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let path = String::from_utf16_lossy(&u16s).trim_end_matches('\0').to_string();
        // after the path: the size of a property blob, and the blob
        let blob = if version == 6 { u32_at(str_end).unwrap_or(0) as usize } else { 0 };
        let next = match str_end.checked_add(trailing_len).and_then(|n| n.checked_add(blob)) {
            Some(n) if n <= data.len() => n,
            _ => break,
        };
        let last = (((u32_at(off + 104).unwrap_or(0) as u64) << 32 | u32_at(off + 100).unwrap_or(0) as u64) / 10_000_000).saturating_sub(11_644_473_600);
        off = next;
        out.push(DestEntry { entry_id, access_count, pin_status, path, last });
    }
    out
}

/// The bytes of the `DestList` stream.
unsafe fn dest_list(stg: &IStorage) -> Option<Vec<u8>> {
    unsafe {
        let dl_name = wide("DestList");
        let stream = stg.OpenStream(PCWSTR(dl_name.as_ptr()), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0).ok()?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let mut read = 0u32;
            let hr = stream.Read(chunk.as_mut_ptr() as *mut _, chunk.len() as u32, Some(&mut read));
            if hr.is_err() || read == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..read as usize]);
            if buf.len() >= MAX_JUMP_BYTES {
                break;
            }
        }
        Some(buf)
    }
}

/// What one `.automaticDestinations-ms` file knows of opened files: (path, last opened, Unix seconds). COM needed.
pub fn opened_files(file: &Path) -> Vec<(String, u64)> {
    unsafe {
        let w = wide(&file.to_string_lossy());
        let mut stg: Option<IStorage> = None;
        if StgOpenStorageEx(PCWSTR(w.as_ptr()), STGM_READ | STGM_SHARE_DENY_WRITE, STGFMT_STORAGE, 0, None, None, &IStorage::IID, &mut stg as *mut _ as *mut *mut core::ffi::c_void).is_err() {
            return vec![];
        }
        let list = stg.as_ref().and_then(|s| dest_list(s)).unwrap_or_default();
        parse_dest_list(&list).into_iter().filter(|e| e.last > 0 && !e.path.is_empty()).map(|e| (e.path, e.last)).collect()
    }
}

/// Read Pinned and Frequent items from `<hash>.automaticDestinations-ms` (if present).
fn load_automatic_destinations(file: &Path) -> (Vec<JumpItem>, Vec<JumpItem>) {
    if !file.is_file() {
        return (vec![], vec![]);
    }
    let mut pinned_raw: Vec<(i32, JumpItem)> = vec![];
    let mut freq_raw: Vec<(f32, JumpItem)> = vec![];
    unsafe {
        let w = wide(&file.to_string_lossy());
        let mut stg: Option<IStorage> = None;
        let hr = StgOpenStorageEx(PCWSTR(w.as_ptr()), STGM_READ | STGM_SHARE_DENY_WRITE, STGFMT_STORAGE, 0, None, None, &IStorage::IID, &mut stg as *mut _ as *mut *mut core::ffi::c_void);
        if hr.is_err() {
            return (vec![], vec![]);
        }
        let Some(stg) = stg else { return (vec![], vec![]) };
        let Some(buf) = dest_list(&stg) else { return (vec![], vec![]) };
        for e in parse_dest_list(&buf) {
            let sname = wide(&format!("{:x}", e.entry_id));
            let item = stg.OpenStream(PCWSTR(sname.as_ptr()), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0).ok().and_then(|st| {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let ps: IPersistStream = link.cast().ok()?;
                ps.Load(&st).ok()?;
                item_from_shell_link(&link, false)
            }).or_else(|| {
                let p = e.path.trim();
                if p.is_empty() {
                    return None;
                }
                let title = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string());
                Some(JumpItem { title, target: p.to_string(), args: String::new(), work_dir: String::new(), is_task: false })
            });
            if let Some(it) = item {
                if e.pin_status >= 0 {
                    pinned_raw.push((e.pin_status, it));
                } else {
                    freq_raw.push((e.access_count, it));
                }
            }
        }
    }
    pinned_raw.sort_by_key(|(p, _)| *p);
    freq_raw.sort_by(|(a, _), (b, _)| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    (pinned_raw.into_iter().map(|(_, i)| i).collect(), freq_raw.into_iter().map(|(_, i)| i).collect())
}

fn stream_read_exact(st: &IStream, buf: &mut [u8]) -> bool {
    let mut got = 0usize;
    while got < buf.len() {
        let mut r = 0u32;
        let hr = unsafe { st.Read(buf[got..].as_mut_ptr() as *mut _, (buf.len() - got) as u32, Some(&mut r)) };
        if hr.is_err() || r == 0 {
            return false;
        }
        got += r as usize;
    }
    true
}

fn stream_read_u32(st: &IStream) -> Option<u32> {
    let mut b = [0u8; 4];
    stream_read_exact(st, &mut b).then(|| u32::from_le_bytes(b))
}

fn stream_read_u16(st: &IStream) -> Option<u16> {
    let mut b = [0u8; 2];
    stream_read_exact(st, &mut b).then(|| u16::from_le_bytes(b))
}

fn stream_read_guid(st: &IStream) -> Option<GUID> {
    let mut b = [0u8; 16];
    if !stream_read_exact(st, &mut b) {
        return None;
    }
    let mut g: GUID = unsafe { std::mem::zeroed() };
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), &mut g as *mut GUID as *mut u8, 16) };
    Some(g)
}

/// Read custom categories and Tasks from `<hash>.customDestinations-ms` (if present).
pub fn parse_custom_destinations_bytes(bytes: &[u8]) -> Vec<JumpSection> {
    if bytes.len() < 12 || bytes.len() > MAX_JUMP_BYTES {
        return vec![];
    }
    let mut sections = vec![];
    unsafe {
        let Some(st) = SHCreateMemStream(Some(bytes)) else { return vec![] };
        let Some(_ver) = stream_read_u32(&st) else { return vec![] };
        let Some(cat_count) = stream_read_u32(&st) else { return vec![] };
        let Some(_reserved) = stream_read_u32(&st) else { return vec![] };
        for _ in 0..cat_count.min(16) {
            let Some(cat_type) = stream_read_u32(&st) else { break };
            match cat_type {
                0 => {
                    // Custom category: UTF-16 length-prefixed title + count + serialized items
                    let Some(title_len) = stream_read_u16(&st) else { break };
                    if title_len > 256 {
                        break;
                    }
                    let mut tb = vec![0u8; title_len as usize * 2];
                    if !stream_read_exact(&st, &mut tb) {
                        break;
                    }
                    let u16s: Vec<u16> = tb.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    let raw_title = String::from_utf16_lossy(&u16s).trim_end_matches('\0').to_string();
                    let title = resolve_indirect(&raw_title);
                    let title = if title.is_empty() { raw_title } else { title };
                    let Some(count) = stream_read_u32(&st) else { break };
                    let mut items = vec![];
                    for _ in 0..count.min(32) {
                        let Some(clsid) = stream_read_guid(&st) else { return sections };
                        if clsid != CLSID_SHELL_LINK_VAL {
                            return sections;
                        }
                        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return sections };
                        let Ok(ps) = link.cast::<IPersistStream>() else { return sections };
                        if ps.Load(&st).is_err() {
                            return sections;
                        }
                        if let Some(it) = item_from_shell_link(&link, false) {
                            items.push(it);
                        }
                    }
                    if !items.is_empty() && !title.is_empty() {
                        sections.push(JumpSection { title, items });
                    }
                }
                1 => {
                    // Known category marker (1 = Frequent, 2 = Recent); items come from AutomaticDestinations / IApplicationDocumentLists
                    if stream_read_u32(&st).is_none() {
                        break;
                    }
                }
                2 => {
                    // Tasks section ("New window", "New incognito window", "New tab", ...)
                    let Some(count) = stream_read_u32(&st) else { break };
                    let mut items = vec![];
                    for _ in 0..count.min(32) {
                        let Some(clsid) = stream_read_guid(&st) else { return sections };
                        if clsid != CLSID_SHELL_LINK_VAL {
                            return sections;
                        }
                        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return sections };
                        let Ok(ps) = link.cast::<IPersistStream>() else { return sections };
                        if ps.Load(&st).is_err() {
                            return sections;
                        }
                        if let Some(it) = item_from_shell_link(&link, true) {
                            items.push(it);
                        }
                    }
                    if !items.is_empty() {
                        sections.push(JumpSection { title: "Tasks".to_string(), items });
                    }
                }
                _ => break,
            }
            // Optional 0xABFB30BA footer marker between categories
            let Some(foot) = stream_read_u32(&st) else { break };
            if foot != CUSTOM_FOOTER {
                break;
            }
        }
    }
    sections
}

fn load_custom_destinations(file: &Path) -> Vec<JumpSection> {
    if !file.is_file() {
        return vec![];
    }
    let Ok(meta) = std::fs::metadata(file) else { return vec![] };
    if meta.len() as usize > MAX_JUMP_BYTES {
        return vec![];
    }
    let Ok(bytes) = std::fs::read(file) else { return vec![] };
    parse_custom_destinations_bytes(&bytes)
}

/// Query `IApplicationDocumentLists` for `kind` (`ADLT_RECENT` or `ADLT_FREQUENT`), supporting both AUMID and `{GUID}` desktop apps.
fn load_doc_list(app_id: &str, kind: APPDOCLISTTYPE, limit: u32) -> Vec<JumpItem> {
    if app_id.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    unsafe {
        let Ok(adl) = CoCreateInstance::<_, IApplicationDocumentLists>(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER) else { return out };
        let w = wide(app_id);
        if adl.SetAppID(PCWSTR(w.as_ptr())).is_err() {
            return out;
        }
        let Ok(arr) = adl.GetList::<IObjectArray>(kind, limit) else { return out };
        let count = arr.GetCount().unwrap_or(0);
        for i in 0..count {
            if let Ok(item) = arr.GetAt::<IShellItem>(i) {
                let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_pwstr).unwrap_or_default();
                let path = item.GetDisplayName(SIGDN_FILESYSPATH).map(take_pwstr).unwrap_or_default();
                if !path.is_empty() {
                    out.push(JumpItem { title: if name.is_empty() { path.clone() } else { name }, target: path, args: String::new(), work_dir: String::new(), is_task: false });
                    continue;
                }
            }
            if let Ok(link) = arr.GetAt::<IShellLinkW>(i) {
                if let Some(it) = item_from_shell_link(&link, false) {
                    out.push(it);
                }
            }
        }
    }
    out
}

/// Merge and deduplicate sections in Windows 11 order: Pinned, Custom categories, Frequent/Recent, Tasks.
pub fn merge_sections(pinned: Vec<JumpItem>, custom_and_tasks: Vec<JumpSection>, frequent: Vec<JumpItem>, recent: Vec<JumpItem>) -> Vec<JumpSection> {
    let mut seen: HashSet<String> = HashSet::new();
    let dedup = |items: Vec<JumpItem>, seen: &mut HashSet<String>, max_n: usize| -> Vec<JumpItem> {
        let mut v = vec![];
        for it in items {
            let k = format!("{}|{}|{}", it.target.to_lowercase(), it.args.to_lowercase(), it.title.to_lowercase());
            if seen.insert(k) {
                v.push(it);
                if v.len() >= max_n {
                    break;
                }
            }
        }
        v
    };
    let mut out = vec![];
    let p = dedup(pinned, &mut seen, 6);
    if !p.is_empty() {
        out.push(JumpSection { title: "Pinned".into(), items: p });
    }
    let mut tasks = vec![];
    for sec in custom_and_tasks {
        if sec.title.eq_ignore_ascii_case("Tasks") {
            tasks.extend(sec.items);
        } else {
            let items = dedup(sec.items, &mut seen, 5);
            if !items.is_empty() {
                out.push(JumpSection { title: sec.title, items });
            }
        }
    }
    let f = dedup(frequent, &mut seen, 5);
    if !f.is_empty() {
        out.push(JumpSection { title: "Frequent".into(), items: f });
    }
    let r = dedup(recent, &mut seen, 5);
    if !r.is_empty() {
        out.push(JumpSection { title: "Recent".into(), items: r });
    }
    let t = dedup(tasks, &mut seen, 6);
    if !t.is_empty() {
        out.push(JumpSection { title: "Tasks".into(), items: t });
    }
    out
}

/// Load the complete Jump List for an app (`id` = AppsFolder ID or AUMID, `exe_path` = target `.exe` if known).
/// Must be called on a COM-initialized worker thread, never on the UI thread.
pub fn load(app_id: &str, exe_path: &str) -> Vec<JumpSection> {
    let cands = candidate_app_ids(app_id, exe_path);
    if cands.is_empty() {
        return vec![];
    }
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    let auto_dir = Path::new(&appdata).join(r"Microsoft\Windows\Recent\AutomaticDestinations");
    let custom_dir = Path::new(&appdata).join(r"Microsoft\Windows\Recent\CustomDestinations");

    let mut pinned = vec![];
    let mut frequent = vec![];
    let mut recent = vec![];
    let mut custom_and_tasks = vec![];

    for cand in &cands {
        let hash = appid_hash(cand);
        if pinned.is_empty() && frequent.is_empty() {
            let (p, f) = load_automatic_destinations(&auto_dir.join(format!("{hash}.automaticDestinations-ms")));
            if !p.is_empty() || !f.is_empty() {
                pinned = p;
                frequent = f;
            }
        }
        if custom_and_tasks.is_empty() {
            let cs = load_custom_destinations(&custom_dir.join(format!("{hash}.customDestinations-ms")));
            if !cs.is_empty() {
                custom_and_tasks = cs;
            }
        }
        if frequent.is_empty() {
            frequent = load_doc_list(cand, ADLT_FREQUENT, 6);
        }
        if recent.is_empty() {
            recent = load_doc_list(cand, ADLT_RECENT, 6);
        }
    }
    merge_sections(pinned, custom_and_tasks, frequent, recent)
}

/// Launch a Jump List item (file, folder, URI, or app task with arguments).
pub fn open(item: &JumpItem, mode: Mode) -> Res<()> {
    if item.target.is_empty() {
        return Err("empty jump list target".into());
    }
    if mode == Mode::DryRun {
        return Ok(());
    }
    let w_file = wide(&item.target);
    let w_args = (!item.args.is_empty()).then(|| wide(&item.args));
    let w_dir = (!item.work_dir.is_empty()).then(|| wide(&item.work_dir));
    let r = unsafe {
        ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(w_file.as_ptr()),
            w_args.as_ref().map(|w| PCWSTR(w.as_ptr())).unwrap_or(PCWSTR::null()),
            w_dir.as_ref().map(|w| PCWSTR(w.as_ptr())).unwrap_or(PCWSTR::null()),
            SW_SHOWNORMAL,
        )
    };
    if r.0 as isize > 32 {
        Ok(())
    } else {
        Err(format!("could not open jump list item ({})", r.0 as isize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appid_hash_matches_known_windows_hashes() {
        // Real Windows 10/11 AppID CRC-64 hashes verified against Microsoft.Windows.Explorer & System32\notepad.exe
        assert_eq!(appid_hash("Microsoft.Windows.Explorer"), "f01b4d95cf55d32a");
        assert_eq!(appid_hash(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe"), "9b9cdc69c1c24e2b");
        // Case-insensitive (Windows uppercases before hashing)
        assert_eq!(appid_hash("microsoft.windows.explorer"), appid_hash("MICROSOFT.WINDOWS.EXPLORER"));
    }

    #[test]
    fn dest_list_parser_handles_v3_and_truncated_input() {
        // Build a synthetic valid v3 DestList with 2 entries: 1 pinned, 1 frequent
        let mut buf = vec![0u8; 32];
        buf[0..4].copy_from_slice(&3u32.to_le_bytes()); // version 3 (Win10/11)
        buf[4..8].copy_from_slice(&2u32.to_le_bytes()); // 2 entries
        let push_entry = |buf: &mut Vec<u8>, id: u32, count: u32, pin: i32, path: &str| {
            let mut fixed = vec![0u8; 128];
            fixed[88..92].copy_from_slice(&id.to_le_bytes());
            fixed[108..112].copy_from_slice(&pin.to_le_bytes());
            fixed[116..120].copy_from_slice(&count.to_le_bytes());
            buf.extend_from_slice(&fixed);
            let u16s: Vec<u16> = path.encode_utf16().collect();
            buf.extend_from_slice(&(u16s.len() as u16).to_le_bytes());
            for u in u16s {
                buf.extend_from_slice(&u.to_le_bytes());
            }
            buf.extend_from_slice(&0u32.to_le_bytes()); // trailing 4 bytes
        };
        push_entry(&mut buf, 1, 15, 0, r"C:\Work\Pinned.txt");
        push_entry(&mut buf, 2, 42, -1, r"C:\Work\Frequent.txt");
        let parsed = parse_dest_list(&buf);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], DestEntry { entry_id: 1, access_count: 15.0, pin_status: 0, path: r"C:\Work\Pinned.txt".into(), last: 0 });
        assert_eq!(parsed[1], DestEntry { entry_id: 2, access_count: 42.0, pin_status: -1, path: r"C:\Work\Frequent.txt".into(), last: 0 });
        // Malformed / truncated input must never panic
        assert!(parse_dest_list(&[]).is_empty());
        assert!(parse_dest_list(&buf[..50]).is_empty());
        assert!(parse_custom_destinations_bytes(&[0u8; 20]).is_empty());
    }

    #[test]
    fn merge_dedups_and_orders_sections() {
        let mk = |t: &str, p: &str, task: bool| JumpItem { title: t.into(), target: p.into(), args: String::new(), work_dir: String::new(), is_task: task };
        let merged = merge_sections(
            vec![mk("PinnedDoc", r"C:\a.txt", false)],
            vec![
                JumpSection { title: "Workspaces".into(), items: vec![mk("Sys", r"D:\rtb-work\sys", false)] },
                JumpSection { title: "Tasks".into(), items: vec![mk("New private window", r"C:\chrome.exe", true)] },
            ],
            vec![mk("PinnedDoc", r"C:\a.txt", false), mk("FreqDoc", r"C:\b.txt", false)],
            vec![mk("FreqDoc", r"C:\b.txt", false), mk("RecDoc", r"C:\c.txt", false)],
        );
        let names: Vec<&str> = merged.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(names, vec!["Pinned", "Workspaces", "Frequent", "Recent", "Tasks"]);
        // Duplicates across Pinned/Frequent/Recent were removed
        assert_eq!(merged[2].items.len(), 1);
        assert_eq!(merged[2].items[0].title, "FreqDoc");
        assert_eq!(merged[3].items.len(), 1);
        assert_eq!(merged[3].items[0].title, "RecDoc");
        assert!(open(&merged[4].items[0], Mode::DryRun).is_ok());
    }

    #[test]
    fn candidate_ids_include_guid_desktop_apps() {
        let sys32 = format!(r"{}\System32\notepad.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
        let c = candidate_app_ids(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe", &sys32);
        assert!(c.iter().any(|x| x.starts_with("{1AC14E77-")));
        assert!(c.iter().any(|x| x.eq_ignore_ascii_case(&sys32)));
    }
}
