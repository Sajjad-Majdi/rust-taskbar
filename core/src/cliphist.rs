//! The clipboard list of Win+V (Smooth's clipboard, 2026-12-26): what was copied, newest first, with pictures; a
//! search; pinned items stay (also after a restart). What a password manager or a private window marks as not for
//! the clipboard's history is never kept.
//!
//! The list itself is pure (`History`); reading and writing the clipboard is at the end.
use crate::icons::Image;
use crate::util::*;
use serde_json::{Value, json};
use std::sync::Arc;

/// How many unpinned items the list keeps.
pub const KEEP: usize = 40;
/// A picture larger than this (pixels) is kept as a smaller copy for the list, and the full one for pasting.
pub const THUMB: u32 = 360;
/// Text longer than this is not kept (a whole file pasted by mistake).
pub const MAX_TEXT: usize = 200_000;
/// How many unpinned pictures the list keeps: a 4K screenshot is 33 MB of pixels, and the bar stays light.
pub const PICS: usize = 6;

#[derive(Clone, Debug)]
pub enum Body {
    Text(String),
    /// the picture itself, and a small copy for the list
    Pic(Arc<Image>, Arc<Image>),
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub id: u64,
    pub body: Body,
    pub pinned: bool,
    /// Unix seconds
    pub at: u64,
}

impl Clip {
    pub fn text(&self) -> Option<&str> {
        match &self.body {
            Body::Text(t) => Some(t),
            Body::Pic(..) => None,
        }
    }
    /// What the list shows for it: its first lines.
    pub fn line(&self) -> String {
        match &self.body {
            Body::Text(t) => {
                let one: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
                if one.chars().count() > 160 { one.chars().take(160).collect::<String>() + "…" } else { one }
            }
            Body::Pic(p, _) => format!("Picture {} × {}", p.w, p.h),
        }
    }
    fn same(&self, b: &Body) -> bool {
        match (&self.body, b) {
            (Body::Text(a), Body::Text(b)) => a == b,
            (Body::Pic(a, _), Body::Pic(b, _)) => a.w == b.w && a.h == b.h && a.px.len() == b.px.len() && sample(&a.px) == sample(&b.px),
            _ => false,
        }
    }
}

/// A cheap fingerprint of a picture (a few hundred of its bytes).
fn sample(px: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let step = (px.len() / 512).max(1);
    for i in (0..px.len()).step_by(step) {
        px[i].hash(&mut h);
    }
    px.len().hash(&mut h);
    h.finish()
}

#[derive(Default)]
pub struct History {
    pub items: Vec<Clip>,
    next: u64,
}

impl History {
    /// Something new was copied. The same thing again moves to the top (a pinned one stays pinned).
    pub fn add(&mut self, body: Body, at: u64) -> u64 {
        if let Body::Text(t) = &body
            && (t.trim().is_empty() || t.len() > MAX_TEXT)
        {
            return 0;
        }
        let pinned = match self.items.iter().position(|c| c.same(&body)) {
            Some(i) => self.items.remove(i).pinned,
            None => false,
        };
        self.next += 1;
        let id = self.next;
        self.items.insert(0, Clip { id, body, pinned, at });
        // the oldest unpinned ones go, and the oldest unpinned pictures beyond a few
        let (mut loose, mut pics) = (0, 0);
        self.items.retain(|c| {
            if c.pinned {
                return true;
            }
            loose += 1;
            if matches!(c.body, Body::Pic(..)) {
                pics += 1;
                if pics > PICS {
                    return false;
                }
            }
            loose <= KEEP
        });
        id
    }

    pub fn get(&self, id: u64) -> Option<&Clip> {
        self.items.iter().find(|c| c.id == id)
    }

    pub fn pin(&mut self, id: u64) {
        if let Some(c) = self.items.iter_mut().find(|c| c.id == id) {
            c.pinned = !c.pinned;
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.items.retain(|c| c.id != id);
    }

    /// Everything that is not pinned goes.
    pub fn clear(&mut self) {
        self.items.retain(|c| c.pinned);
    }

    /// The list as shown for a search: pinned first, then the newest; a search keeps the texts that hold every word
    /// of it (any case, Persian digits as Latin ones), and the pictures for "picture" or «عکس».
    pub fn shown(&self, query: &str) -> Vec<&Clip> {
        let q = crate::otp::latin_digits(&query.to_lowercase());
        let words: Vec<&str> = q.split_whitespace().collect();
        let fits = |c: &Clip| match &c.body {
            Body::Text(t) => {
                let t = crate::otp::latin_digits(&t.to_lowercase());
                words.iter().all(|w| t.contains(w))
            }
            Body::Pic(..) => words.is_empty() || words.iter().all(|w| ["picture", "image", "pic", "screenshot", "عکس", "تصویر"].iter().any(|k| k.starts_with(w))),
        };
        let mut v: Vec<&Clip> = self.items.iter().filter(|c| fits(c)).collect();
        v.sort_by_key(|c| (!c.pinned, std::cmp::Reverse(c.at), std::cmp::Reverse(c.id)));
        v
    }

    /// The pinned texts and pictures for the file (pictures go to their own PNG files beside it).
    pub fn pinned_json(&self) -> Value {
        json!(self.items.iter().filter(|c| c.pinned).filter_map(|c| match &c.body {
            Body::Text(t) => Some(json!({"text": t, "at": c.at})),
            Body::Pic(..) => Some(json!({"picture": format!("clip-{}.png", c.id), "at": c.at})),
        }).collect::<Vec<_>>())
    }
}

fn file() -> std::path::PathBuf {
    data_dir().join("clipboard-pinned.json")
}

/// Keep the pinned items (texts in the file, pictures as PNG beside it).
pub fn save_pinned(h: &History) {
    let dir = data_dir();
    for c in h.items.iter().filter(|c| c.pinned) {
        if let Body::Pic(p, _) = &c.body {
            let f = dir.join(format!("clip-{}.png", c.id));
            if !f.exists() {
                let _ = crate::icons::save_png(p, &f.display().to_string());
            }
        }
    }
    // pictures no longer pinned go
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let keep: Vec<String> = h.items.iter().filter(|c| c.pinned && matches!(c.body, Body::Pic(..))).map(|c| format!("clip-{}.png", c.id)).collect();
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with("clip-") && n.ends_with(".png") && !keep.contains(&n) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = write_atomic(&file(), serde_json::to_string_pretty(&h.pinned_json()).unwrap_or_default().as_bytes());
}

/// The pinned items of the last run.
pub fn load_pinned() -> History {
    let mut h = History::default();
    let Ok(s) = std::fs::read_to_string(file()) else { return h };
    let Ok(Value::Array(v)) = serde_json::from_str::<Value>(&s) else { return h };
    for x in v.iter().rev() {
        let at = x["at"].as_u64().unwrap_or(0);
        let body = if let Some(t) = x["text"].as_str() {
            Body::Text(t.to_string())
        } else if let Some(p) = x["picture"].as_str() {
            let Ok(bytes) = std::fs::read(data_dir().join(p)) else { continue };
            let Some(full) = crate::icons::decode_bytes(&bytes, 8192) else { continue };
            let thumb = shrink(&full, THUMB);
            Body::Pic(Arc::new(full), Arc::new(thumb))
        } else {
            continue;
        };
        let id = h.add(body, at);
        h.pin(id);
    }
    h
}

/// A smaller copy of a picture, at most `side` on its longer side (nearest pixel: only for the list).
pub fn shrink(img: &Image, side: u32) -> Image {
    let k = (side as f32 / img.w.max(img.h).max(1) as f32).min(1.0);
    if k >= 1.0 {
        return img.clone();
    }
    let (w, h) = (((img.w as f32 * k).round() as u32).max(1), ((img.h as f32 * k).round() as u32).max(1));
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let sy = ((y as f32 + 0.5) / k) as u32;
        for x in 0..w {
            let sx = ((x as f32 + 0.5) / k) as u32;
            let s = ((sy.min(img.h - 1) * img.w + sx.min(img.w - 1)) * 4) as usize;
            let d = ((y * w + x) * 4) as usize;
            px[d..d + 4].copy_from_slice(&img.px[s..s + 4]);
        }
    }
    Image { w, h, px }
}

// ---------------------------------------------------------------------------------------------------------------
// the clipboard itself

use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};

fn format(name: &str) -> u32 {
    let w = wide(name);
    unsafe { RegisterClipboardFormatW(windows::core::PCWSTR(w.as_ptr())) }
}

/// Open the clipboard; it may be held by another program for a moment.
fn open(owner: HWND) -> bool {
    for _ in 0..10 {
        if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    false
}

/// What is on the clipboard now, when it may be kept: password managers and private windows mark theirs
/// (ExcludeClipboardContentFromMonitorProcessing, CanIncludeInClipboardHistory = 0) and those are never read.
pub fn read(owner: HWND) -> Option<Body> {
    unsafe {
        let excl = [format("ExcludeClipboardContentFromMonitorProcessing"), format("Clipboard Viewer Ignore")];
        if excl.iter().any(|&f| f != 0 && IsClipboardFormatAvailable(f).is_ok()) {
            return None;
        }
        if !open(owner) {
            return None;
        }
        let out = (|| {
            let hist = format("CanIncludeInClipboardHistory");
            if hist != 0 && IsClipboardFormatAvailable(hist).is_ok() {
                let h = GetClipboardData(hist).ok()?;
                let p = GlobalLock(HGLOBAL(h.0)) as *const u32;
                let no = !p.is_null() && *p == 0;
                let _ = GlobalUnlock(HGLOBAL(h.0));
                if no {
                    return None;
                }
            }
            if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok() {
                let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
                let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
                if p.is_null() {
                    return None;
                }
                let n = GlobalSize(HGLOBAL(h.0)) / 2;
                let sl = std::slice::from_raw_parts(p, n);
                let s = String::from_utf16_lossy(&sl[..sl.iter().position(|&c| c == 0).unwrap_or(sl.len())]);
                let _ = GlobalUnlock(HGLOBAL(h.0));
                return Some(Body::Text(s));
            }
            if IsClipboardFormatAvailable(CF_DIB.0 as u32).is_ok() {
                let h = GetClipboardData(CF_DIB.0 as u32).ok()?;
                let p = GlobalLock(HGLOBAL(h.0)) as *const u8;
                if p.is_null() {
                    return None;
                }
                let n = GlobalSize(HGLOBAL(h.0));
                let img = dib_to_image(std::slice::from_raw_parts(p, n));
                let _ = GlobalUnlock(HGLOBAL(h.0));
                let img = img?;
                let thumb = shrink(&img, THUMB);
                return Some(Body::Pic(Arc::new(img), Arc::new(thumb)));
            }
            None
        })();
        let _ = CloseClipboard();
        out
    }
}

/// A packed DIB (BITMAPINFOHEADER, maybe masks, pixels) to straight BGRA, top row first. 24 and 32 bits.
pub fn dib_to_image(b: &[u8]) -> Option<Image> {
    let u32_at = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let i32_at = |o: usize| u32_at(o).map(|v| v as i32);
    let hs = u32_at(0)? as usize;
    let w = i32_at(4)?;
    let h = i32_at(8)?;
    let bits = *b.get(14)? as u32 | (*b.get(15)? as u32) << 8;
    let comp = u32_at(16)?;
    if w <= 0 || h == 0 || w > 16384 || h.abs() > 16384 || !(bits == 32 || bits == 24) {
        return None;
    }
    // BI_BITFIELDS with a plain header: three masks follow it
    let off = hs + if comp == 3 && hs == 40 { 12 } else { 0 };
    let (w, top_down, hh) = (w as usize, h < 0, h.unsigned_abs() as usize);
    let stride = (w * bits as usize / 8).div_ceil(4) * 4;
    if b.len() < off + stride * hh {
        return None;
    }
    let mut px = vec![0u8; w * hh * 4];
    let mut any_alpha = false;
    for y in 0..hh {
        let sy = if top_down { y } else { hh - 1 - y };
        let row = &b[off + sy * stride..];
        for x in 0..w {
            let d = (y * w + x) * 4;
            if bits == 32 {
                px[d..d + 4].copy_from_slice(&row[x * 4..x * 4 + 4]);
                any_alpha |= row[x * 4 + 3] != 0;
            } else {
                px[d..d + 3].copy_from_slice(&row[x * 3..x * 3 + 3]);
                px[d + 3] = 255;
            }
        }
    }
    if bits == 32 && !any_alpha {
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    Some(Image { w: w as u32, h: hh as u32, px })
}

/// A picture as a packed DIB (32 bits, top row first) for the clipboard.
pub fn image_to_dib(img: &Image) -> Vec<u8> {
    let mut v = Vec::with_capacity(40 + img.px.len());
    for x in [40u32, img.w, (-(img.h as i32)) as u32] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    for x in [0u32, img.px.len() as u32, 2835, 2835, 0, 0] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.extend_from_slice(&img.px);
    v
}

fn put(fmt: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(g);
        if SetClipboardData(fmt, Some(HANDLE(g.0))).is_err() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        true
    }
}

/// Put a text or a picture on the clipboard (the bar's own copy is marked so its own list does not count it again).
pub fn write(owner: HWND, body: &Body) -> bool {
    if !open(owner) {
        return false;
    }
    let ok = unsafe {
        let _ = EmptyClipboard();
        match body {
            Body::Text(t) => {
                let w: Vec<u16> = t.encode_utf16().chain([0]).collect();
                put(CF_UNICODETEXT.0 as u32, std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2))
            }
            Body::Pic(p, _) => put(CF_DIB.0 as u32, &image_to_dib(p)),
        }
    };
    unsafe {
        let _ = CloseClipboard();
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list() {
        let mut h = History::default();
        let a = h.add(Body::Text("hello world".into()), 1);
        h.add(Body::Text("سلام دنیا ۱۲".into()), 2);
        assert_eq!(h.add(Body::Text("   ".into()), 3), 0, "empty text is not kept");
        assert_eq!(h.shown("").len(), 2);
        assert_eq!(h.shown("WORLD").len(), 1);
        assert_eq!(h.shown("12").len(), 1, "Persian digits are found by Latin ones");
        h.pin(a);
        assert_eq!(h.shown("")[0].id, a, "pinned first");
        // the same text again goes to the top and stays pinned
        let b = h.add(Body::Text("hello world".into()), 9);
        assert!(h.get(b).unwrap().pinned && h.items.len() == 2);
        for i in 0..KEEP + 10 {
            h.add(Body::Text(format!("t{i}")), 10 + i as u64);
        }
        assert_eq!(h.items.len(), KEEP + 1, "the oldest unpinned ones go, the pinned one stays");
        h.clear();
        assert_eq!(h.items.len(), 1);
        let pic = |v: u8| Body::Pic(Arc::new(Image { w: 1, h: 1, px: vec![v; 4] }), Arc::new(Image { w: 1, h: 1, px: vec![v; 4] }));
        for i in 0..PICS as u8 + 3 {
            h.add(pic(i), 100);
        }
        assert_eq!(h.items.iter().filter(|c| matches!(c.body, Body::Pic(..))).count(), PICS, "only a few pictures are kept");
    }

    #[test]
    fn dib_both_ways() {
        let img = Image { w: 2, h: 2, px: vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 128] };
        let back = dib_to_image(&image_to_dib(&img)).unwrap();
        assert_eq!((back.w, back.h), (2, 2));
        assert_eq!(back.px, img.px);
        let small = shrink(&Image { w: 720, h: 360, px: vec![9; 720 * 360 * 4] }, THUMB);
        assert_eq!((small.w, small.h), (360, 180));
    }
}
