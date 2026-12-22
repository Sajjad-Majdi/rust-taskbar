//! Small shared helpers: wide strings, the data folder, COM start, rectangles.
use std::path::PathBuf;
use windows::Win32::Foundation::RECT;

pub type Res<T> = Result<T, String>;

/// UTF-16 with a closing 0, for Win32 calls.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 buffer (may end in 0s) to String.
pub fn from_wide(w: &[u16]) -> String {
    let n = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}

/// A PWSTR from a shell call to String, then CoTaskMemFree.
pub fn take_pwstr(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// The app's data folder: `RTB_DATA_DIR` when set (every test uses its own), else %LOCALAPPDATA%\RustTaskbar.
pub fn data_dir() -> PathBuf {
    let d = match std::env::var("RTB_DATA_DIR") {
        Ok(s) if !s.trim().is_empty() => PathBuf::from(s),
        _ => {
            let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
            base.join("RustTaskbar")
        }
    };
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Write a file through a temp file + rename, so a crash never leaves half a file.
pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> Res<()> {
    // its own temp name for every write: the bar, the guard and rtb.exe may write the same file at the same moment
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let tmp = path.with_extension(format!("{}-{}.tmp", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&tmp, data).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {}: {e}", path.display())
    })
}

/// COM on this thread for the life of the guard (apartment-threaded; WinRT calls work too).
pub struct Com(bool);
impl Com {
    pub fn init() -> Com {
        use windows::Win32::System::Com::*;
        let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
        Com(ok)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

pub fn rect_json(r: &RECT) -> serde_json::Value {
    serde_json::json!([r.left, r.top, r.right, r.bottom])
}

pub fn rect_from_json(v: &serde_json::Value) -> Option<RECT> {
    let a = v.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let g = |i: usize| a[i].as_i64().map(|x| x as i32);
    Some(RECT { left: g(0)?, top: g(1)?, right: g(2)?, bottom: g(3)? })
}

pub fn rect_eq(a: &RECT, b: &RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

/// Per-monitor DPI awareness v2 for this process (call before any window is made). Safe to call twice.
pub fn dpi_aware() {
    use windows::Win32::UI::HiDpi::*;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Class name of a window.
pub fn class_name(h: windows::Win32::Foundation::HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// Window title.
pub fn window_text(h: windows::Win32::Foundation::HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let n = GetWindowTextLengthW(h);
        if n <= 0 {
            return String::new();
        }
        let mut b = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(h, &mut b);
        String::from_utf16_lossy(&b[..got.max(0) as usize])
    }
}

/// Full image path of a process (empty when access is denied).
pub fn process_path(pid: u32) -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::*;
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        if ok { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() }
    }
}

/// Persian digits for ASCII digits (other chars unchanged).
pub fn to_persian_digits(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_digit() { char::from_u32(0x06F0 + (c as u32 - '0' as u32)).unwrap() } else { c })
        .collect()
}

/// ASCII digits for Persian (U+06F0..) and Arabic-Indic (U+0660..) digits.
pub fn to_ascii_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c as u32 {
            0x06F0..=0x06F9 => char::from_u32('0' as u32 + (c as u32 - 0x06F0)).unwrap(),
            0x0660..=0x0669 => char::from_u32('0' as u32 + (c as u32 - 0x0660)).unwrap(),
            _ => c,
        })
        .collect()
}

pub fn has_persian_digits(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x06F0..=0x06F9 | 0x0660..=0x0669))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn digits_round_trip() {
        assert_eq!(to_persian_digits("12:05"), "۱۲:۰۵");
        assert_eq!(to_ascii_digits("۱۲٣"), "123");
        assert!(has_persian_digits("a۲"));
        assert!(!has_persian_digits("a2"));
    }
    #[test]
    fn wide_round_trip() {
        assert_eq!(from_wide(&wide("سلام abc")), "سلام abc");
    }
}
