//! Reading the registry (never writing): keys, names, values and the time a key was last written.
use crate::util::{from_wide, wide};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, PWSTR};

pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

pub const HKCU: HKEY = HKEY_CURRENT_USER;
pub const HKLM: HKEY = HKEY_LOCAL_MACHINE;
pub const HKCR: HKEY = HKEY_CLASSES_ROOT;

impl Key {
    pub fn open(root: HKEY, path: &str) -> Option<Key> {
        Self::open_as(root, path, KEY_READ)
    }
    pub fn open_as(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Option<Key> {
        let p = wide(path);
        let mut k = HKEY::default();
        unsafe { RegOpenKeyExW(root, PCWSTR(p.as_ptr()), Some(0), access, &mut k) }.is_ok().then_some(Key(k))
    }
    pub fn raw(&self) -> HKEY {
        self.0
    }
    pub fn sub(&self, path: &str) -> Option<Key> {
        Key::open(self.0, path)
    }

    pub fn keys(&self) -> Vec<String> {
        let mut out = vec![];
        let mut b = [0u16; 256];
        for i in 0.. {
            let mut n = b.len() as u32;
            let r = unsafe { RegEnumKeyExW(self.0, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) };
            match r {
                ERROR_SUCCESS => out.push(String::from_utf16_lossy(&b[..n as usize])),
                ERROR_MORE_DATA => continue,
                _ => break,
            }
        }
        out
    }

    pub fn names(&self) -> Vec<String> {
        let mut out = vec![];
        let mut b = vec![0u16; 16384];
        for i in 0.. {
            let mut n = b.len() as u32;
            if unsafe { RegEnumValueW(self.0, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) } != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        out
    }

    /// `sub`: a key under this one, "" for itself.
    pub fn text(&self, sub: &str, name: &str) -> String {
        let (s, n) = (wide(sub), wide(name));
        let mut b = vec![0u16; 2048];
        let mut size = (b.len() * 2) as u32;
        let r = unsafe { RegGetValueW(self.0, PCWSTR(s.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut size)) };
        if r == ERROR_SUCCESS { from_wide(&b) } else { String::new() }
    }

    pub fn bytes(&self, name: &str) -> Vec<u8> {
        let n = wide(name);
        let mut b = vec![0u8; 4096];
        let mut size = b.len() as u32;
        let r = unsafe { RegGetValueW(self.0, PCWSTR::null(), PCWSTR(n.as_ptr()), RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr() as *mut _), Some(&mut size)) };
        b.truncate(if r == ERROR_SUCCESS { size as usize } else { 0 });
        b
    }

    /// When the key was last written, Unix seconds.
    pub fn written(&self) -> u64 {
        let mut t = FILETIME::default();
        let r = unsafe { RegQueryInfoKeyW(self.0, None, None, None, None, None, None, None, None, None, None, Some(&mut t)) };
        if r == ERROR_SUCCESS { unix(((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) } else { 0 }
    }
}

/// Windows' file time as Unix seconds (0: none).
pub fn unix(filetime: u64) -> u64 {
    (filetime / 10_000_000).saturating_sub(11_644_473_600)
}
