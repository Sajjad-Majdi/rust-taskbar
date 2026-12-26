//! Icons as straight (not premultiplied) BGRA pixels: window icons, shell item icons (apps, files), and PNG out
//! through WIC for probes.
use crate::util::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR};

#[derive(Clone, Debug)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    /// BGRA, top row first, straight alpha
    pub px: Vec<u8>,
}

impl Image {
    pub fn opaque_pixels(&self) -> usize {
        self.px.chunks_exact(4).filter(|p| p[3] > 0).count()
    }

    /// A plain light glyph (white or almost white, no colour): the picture Windows and apps hand out for a dark
    /// taskbar (packaged apps' unplated logos, tray icons). On a light bar it would be white on white.
    pub fn is_light_glyph(&self) -> bool {
        let (mut n, mut light) = (0usize, 0usize);
        for p in self.px.chunks_exact(4) {
            if p[3] < 48 {
                continue;
            }
            n += 1;
            let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
            if r.max(g).max(b) - r.min(g).min(b) < 36 && r.min(g).min(b) > 175 {
                light += 1;
            }
        }
        // a glyph: almost all of it light, and lines rather than a filled plate (a white plate with a small mark
        // is an app's own look, not a glyph for a dark bar)
        let area = (self.w * self.h).max(1) as usize;
        n >= 8 && light * 100 >= n * 97 && n * 100 <= area * 60
    }

    /// The same shape in one colour (0xRRGGBB); alpha stays.
    pub fn tint(&mut self, rgb: u32) {
        for p in self.px.chunks_exact_mut(4) {
            p[0] = rgb as u8;
            p[1] = (rgb >> 8) as u8;
            p[2] = (rgb >> 16) as u8;
        }
    }

    /// For a light bar: a plain light glyph turns dark; anything with colour stays as it is.
    pub fn for_light_bar(mut self) -> Image {
        if self.is_light_glyph() {
            self.tint(0x1F2730);
        }
        self
    }
}

/// The icon a window shows: WM_GETICON (answered within 100 ms or skipped), then the class icon, then the exe's.
pub fn window_icon(h: HWND) -> Option<HICON> {
    unsafe {
        // apps that know several sizes give the one for this screen
        let dpi = LPARAM(windows::Win32::UI::HiDpi::GetDpiForWindow(h) as isize);
        for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut r = 0usize;
            if SendMessageTimeoutW(h, WM_GETICON, WPARAM(kind as usize), dpi, SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, Some(&mut r)).0 != 0 && r != 0 {
                return Some(HICON(r as *mut _));
            }
        }
        for idx in [GCLP_HICON, GCLP_HICONSM] {
            let r = GetClassLongPtrW(h, idx);
            if r != 0 {
                return Some(HICON(r as *mut _));
            }
        }
    }
    None
}

/// Live dynamic window icon set via WM_SETICON (e.g. Windscribe connected checkmark, Telegram unread count,
/// v2rayN state color). Returns Some(hicon) ONLY when the window explicitly overrides its static class icon
/// (skipping ApplicationFrameWindow UWP hosts so UWP apps keep their crisp shell icons).
pub fn dynamic_window_icon(h: HWND) -> Option<isize> {
    unsafe {
        if !IsWindow(Some(h)).as_bool() {
            return None;
        }
        if class_name(h) == "ApplicationFrameWindow" {
            return None;
        }
        let dpi = LPARAM(windows::Win32::UI::HiDpi::GetDpiForWindow(h) as isize);
        let mut big = 0usize;
        if SendMessageTimeoutW(h, WM_GETICON, WPARAM(ICON_BIG as usize), dpi, SMTO_ABORTIFHUNG | SMTO_BLOCK, 50, Some(&mut big)).0 != 0 && big != 0 {
            let cls_big = GetClassLongPtrW(h, GCLP_HICON);
            if big != cls_big {
                return Some(big as isize);
            }
        }
        let mut sm = 0usize;
        if SendMessageTimeoutW(h, WM_GETICON, WPARAM(ICON_SMALL as usize), dpi, SMTO_ABORTIFHUNG | SMTO_BLOCK, 50, Some(&mut sm)).0 != 0 && sm != 0 {
            let cls_sm = GetClassLongPtrW(h, GCLP_HICONSM);
            if sm != cls_sm {
                return Some(sm as isize);
            }
        }
    }
    None
}

/// The pictures of the windows' own icons, by a number made from the picture itself. The bar never keeps a program's
/// icon handle: the program frees it when it sets the next one, and the new one can get the same number.
static LIVE: std::sync::Mutex<Vec<(isize, std::sync::Arc<Image>)>> = std::sync::Mutex::new(vec![]);

/// The icon the program gave this window itself (see `dynamic_window_icon`), read now. The same picture always has the
/// same number, another picture another one; `live_picture` gives it back.
pub fn live_icon(h: HWND) -> Option<isize> {
    use std::hash::{Hash, Hasher};
    let img = icon_from_hicon(dynamic_window_icon(h)?, 32)?;
    let mut k = std::collections::hash_map::DefaultHasher::new();
    (img.w, img.h, &img.px).hash(&mut k);
    let id = (k.finish() | 1) as isize;
    let mut all = LIVE.lock().ok()?;
    match all.iter().position(|x| x.0 == id) {
        // the ones in use stay at the end
        Some(i) => {
            let x = all.remove(i);
            all.push(x);
        }
        None => all.push((id, std::sync::Arc::new(img))),
    }
    if all.len() > 160 {
        all.drain(..40);
    }
    Some(id)
}

pub fn live_picture(id: isize) -> Option<Image> {
    LIVE.lock().ok()?.iter().find(|x| x.0 == id).map(|x| (*x.1).clone())
}

/// Keep the original pixels. DrawIconEx stretches small bitmaps with GDI before
/// Direct2D ever sees them. A second resize then blurs fine edges and digits.
pub fn native_icon(icon: HICON, fallback: u32) -> Option<Image> {
    let mut info = ICONINFO::default();
    let mut side = fallback;
    unsafe {
        if GetIconInfo(icon, &mut info).is_ok() {
            let mut bm = BITMAP::default();
            let bmp = if info.hbmColor.0.is_null() { info.hbmMask } else { info.hbmColor };
            if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) != 0 {
                side = bm.bmWidth.clamp(1, 512) as u32;
            }
            // GetIconInfo creates both of these. The caller still owns the HICON.
            for b in [info.hbmColor, info.hbmMask] {
                if !b.0.is_null() {
                    let _ = DeleteObject(b.into());
                }
            }
        }
    }
    hicon_to_image(icon, side)
}

/// Convert a raw HICON handle without a lossy intermediate resize.
pub fn icon_from_hicon(hicon: isize, size: u32) -> Option<Image> {
    if hicon == 0 {
        return None;
    }
    let img = native_icon(HICON(hicon as *mut _), size)?.trim_excess_padding();
    img.px.chunks_exact(4).any(|p| p[3] > 8).then_some(img)
}

fn dib(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u8)> {
    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
    if bits.is_null() {
        unsafe {
            let _ = DeleteObject(bmp.into());
        }
        return None;
    }
    Some((bmp, bits as *mut u8))
}

/// Draw an icon at `size` on black and on white; the difference gives exact alpha for every kind of icon
/// (32-bit with alpha, or old ones with a mask).
pub fn hicon_to_image(icon: HICON, size: u32) -> Option<Image> {
    let s = size as i32;
    let n = (size * size * 4) as usize;
    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut out = vec![];
        for bg in [0u8, 255u8] {
            let Some((bmp, bits)) = dib(dc, s, s) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp.into());
            std::ptr::write_bytes(bits, bg, n);
            let _ = DrawIconEx(dc, 0, 0, icon, s, s, 0, None, DI_NORMAL);
            out.push(std::slice::from_raw_parts(bits, n).to_vec());
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(dc);
        let (b, w) = (&out[0], &out[1]);
        let mut px = vec![0u8; n];
        for i in (0..n).step_by(4) {
            // alpha = 255 - (white - black); colour = black / alpha
            let a = 255 - (w[i + 1] as i32 - b[i + 1] as i32).clamp(0, 255);
            px[i + 3] = a as u8;
            if a > 0 {
                for c in 0..3 {
                    px[i + c] = ((b[i + c] as i32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Some(Image { w: size, h: size, px })
    }
}

/// Icon of a shell item (a file path, or "shell:AppsFolder\<id>" for an app) at `size`. A program's own file (an
/// exe, a dll, an .ico, a shortcut to one) is read straight from the file: the shell's image factory keeps every
/// picture it made in a cache of its own inside the bar (Smooth measured 48 MB for 230 apps).
pub fn shell_icon(parsing_name: &str, size: u32) -> Option<Image> {
    if let Some(img) = direct_target(parsing_name).and_then(|(p, i)| file_icon_direct(&p, i, size)) {
        return Some(img);
    }
    shell_icon_factory(parsing_name, size)
}

/// The kinds of file that hold their own icons.
fn holds_icons(path: &str) -> bool {
    let l = path.to_ascii_lowercase();
    [".exe", ".dll", ".ico", ".cpl", ".scr", ".ocx"].iter().any(|e| l.ends_with(e))
}

/// Where the icon of a shell item lies, when it lies in a file the bar can read itself: the file and the icon's
/// number in it. An app of Windows' list that is a desktop program ("shell:AppsFolder\{GUID}\...\app.exe") is its
/// exe; a shortcut is the icon it names, else its target. Packaged apps and everything else: None (the shell).
pub fn direct_target(parsing_name: &str) -> Option<(String, i32)> {
    let name = parsing_name.strip_prefix("shell:AppsFolder\\").map(|id| crate::apps::resolve_known_folder(id).unwrap_or_else(|| id.to_string())).unwrap_or_else(|| parsing_name.to_string());
    if name.len() < 4 || !(name.as_bytes().get(1) == Some(&b':') || name.starts_with("\\\\")) {
        return None;
    }
    if name.starts_with("\\\\") {
        // (nothing on another computer is read for a small picture)
        return None;
    }
    if holds_icons(&name) {
        return std::path::Path::new(&name).exists().then_some((name, 0));
    }
    if name.to_ascii_lowercase().ends_with(".lnk") {
        return shortcut_icon(&name);
    }
    None
}

/// A shortcut's own icon (its icon location, else its target's first icon), when that is a file of icons.
fn shortcut_icon(lnk: &str) -> Option<(String, i32)> {
    use windows::Win32::System::Com::*;
    let _com = Com::init();
    unsafe {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = sl.cast().ok()?;
        let w = wide(lnk);
        pf.Load(PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 260];
        let mut idx = 0i32;
        if sl.GetIconLocation(&mut buf, &mut idx).is_ok() {
            let p = expand_env(&String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]));
            if !p.is_empty() && holds_icons(&p) && std::path::Path::new(&p).exists() {
                return Some((p, idx));
            }
            if !p.is_empty() {
                // an icon of another kind (a picture, a document's): the shell knows it
                return None;
            }
        }
        let mut tb = [0u16; 260];
        sl.GetPath(&mut tb, std::ptr::null_mut(), 0).ok()?;
        let t = String::from_utf16_lossy(&tb[..tb.iter().position(|&c| c == 0).unwrap_or(tb.len())]);
        (!t.is_empty() && holds_icons(&t) && std::path::Path::new(&t).exists()).then_some((t, 0))
    }
}

fn expand_env(s: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    if !s.contains('%') {
        return s.to_string();
    }
    let w = wide(s);
    let mut out = vec![0u16; 1024];
    let n = unsafe { ExpandEnvironmentStringsW(PCWSTR(w.as_ptr()), Some(&mut out)) } as usize;
    if n == 0 || n > out.len() {
        return s.to_string();
    }
    String::from_utf16_lossy(&out[..n.saturating_sub(1)])
}

/// The icon number `index` of a file (an exe, a dll, an .ico) at exactly `size` pixels, read from the file itself.
/// Windows picks the nearest size the file holds and scales only when it holds none; nothing is cached.
pub fn file_icon_direct(path: &str, index: i32, size: u32) -> Option<Image> {
    let w: Vec<u16> = path.encode_utf16().collect();
    if w.is_empty() || w.len() >= 260 {
        return None;
    }
    let mut buf = [0u16; 260];
    buf[..w.len()].copy_from_slice(&w);
    let mut h = [HICON::default(); 1];
    let mut id = 0u32;
    let n = unsafe { PrivateExtractIconsW(&buf, index, size as i32, size as i32, Some(&mut h), Some(&mut id), 0) };
    if n == 0 || n == u32::MAX || h[0].is_invalid() {
        return None;
    }
    let img = hicon_to_image(h[0], size).map(Image::trim_excess_padding);
    unsafe {
        let _ = DestroyIcon(h[0]);
    }
    img.filter(|i| i.px.chunks_exact(4).any(|p| p[3] > 8))
}

/// The shell's way: IShellItemImageFactory (packaged apps, documents, folders).
pub fn shell_icon_factory(parsing_name: &str, size: u32) -> Option<Image> {
    unsafe {
        let wn = wide(parsing_name);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wn.as_ptr()), None).ok()?;
        let f: IShellItemImageFactory = item.cast().ok()?;
        let bmp = f.GetImage(SIZE { cx: size as i32, cy: size as i32 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let img = hbitmap_to_image(bmp).map(Image::trim_excess_padding);
        let _ = DeleteObject(bmp.into());
        img
    }
}

/// The small picture of a file (an image, a film) as the shell keeps it, else its icon.
pub fn shell_thumb(path: &str, size: u32) -> Option<Image> {
    unsafe {
        let wn = wide(path);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wn.as_ptr()), None).ok()?;
        let f: IShellItemImageFactory = item.cast().ok()?;
        let bmp = f.GetImage(SIZE { cx: size as i32, cy: size as i32 }, SIIGBF_BIGGERSIZEOK).ok()?;
        let img = hbitmap_to_image(bmp);
        let _ = DeleteObject(bmp.into());
        img
    }
}

/// Icon of an exe or any file by path, through the shell.
pub fn file_icon(path: &str, size: u32) -> Option<Image> {
    shell_icon(path, size)
}

/// A picture file scaled to cover `w` x `h` (cropped to the middle), as straight BGRA: wallpaper thumbnails.
/// Decoding a 4K picture takes ~50 ms: call it on a worker, with COM initialised.
pub fn picture_thumb(path: &str, w: u32, h: u32) -> Option<Image> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let wp = wide(path);
        let dec = f.CreateDecoderFromFilename(PCWSTR(wp.as_ptr()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut sw, mut sh) = (0u32, 0u32);
        frame.GetSize(&mut sw, &mut sh).ok()?;
        if sw == 0 || sh == 0 {
            return None;
        }
        // cover: scale so both sides reach the box, then crop the middle
        let k = (w as f64 / sw as f64).max(h as f64 / sh as f64);
        let (tw, th) = (((sw as f64 * k).round() as u32).max(w), ((sh as f64 * k).round() as u32).max(h));
        let sc = f.CreateBitmapScaler().ok()?;
        sc.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
        let clip = f.CreateBitmapClipper().ok()?;
        let rect = WICRect { X: ((tw - w) / 2) as i32, Y: ((th - h) / 2) as i32, Width: w as i32, Height: h as i32 };
        clip.Initialize(&sc, &rect).ok()?;
        let conv = f.CreateFormatConverter().ok()?;
        conv.Initialize(&clip, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
        Some(Image { w, h, px })
    }
}

/// A 32-bit HBITMAP from the shell (premultiplied alpha) to straight BGRA.
pub fn hbitmap_to_image(bmp: HBITMAP) -> Option<Image> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let got = GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if got == 0 {
            return None;
        }
        let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
        for p in px.chunks_exact_mut(4) {
            if !has_alpha {
                p[3] = 255;
            } else if p[3] > 0 && p[3] < 255 {
                let a = p[3] as u32;
                for c in 0..3 {
                    p[c] = ((p[c] as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Some(Image { w: w as u32, h: h as u32, px })
    }
}

impl Image {
    /// Some shell/Office icons come back inside a large empty transparent border (< 68% filled), making them
    /// look tiny beside normal icons. Crop only excessive transparent borders into a centred square with a small
    /// margin; normal icons (>= 68% filled) are returned untouched.
    pub fn trim_excess_padding(self) -> Image {
        if self.w < 16 || self.h < 16 || self.px.len() != (self.w * self.h * 4) as usize {
            return self;
        }
        let (w, h) = (self.w as usize, self.h as usize);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
        for y in 0..h {
            for x in 0..w {
                if self.px[(y * w + x) * 4 + 3] >= 16 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        if x0 > x1 || y0 > y1 {
            return self;
        }
        let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
        let content = bw.max(bh);
        let canvas = w.max(h);
        if content < 4 || content * 100 >= canvas * 68 {
            return self;
        }
        let pad = (content / 16).max(1);
        let side = (content + 2 * pad).min(w).min(h);
        let cx = (x0 + x1) / 2;
        let cy = (y0 + y1) / 2;
        let sx = cx.saturating_sub(side / 2).min(w - side);
        let sy = cy.saturating_sub(side / 2).min(h - side);
        let mut out = vec![0u8; side * side * 4];
        for row in 0..side {
            let src = ((sy + row) * w + sx) * 4;
            let dst = row * side * 4;
            out[dst..dst + side * 4].copy_from_slice(&self.px[src..src + side * 4]);
        }
        Image { w: side as u32, h: side as u32, px: out }
    }
}

/// Decode PNG/JPEG/BMP bytes in memory via WIC into an RGBA/BGRA `Image`, scaled to fit `max_side`.
pub fn decode_bytes(bytes: &[u8], max_side: u32) -> Option<Image> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    if bytes.is_empty() || max_side == 0 {
        return None;
    }
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = f.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let dec = f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let scale = (max_side as f64 / w.max(h) as f64).min(1.0);
        let (tw, th) = ((w as f64 * scale).round().max(1.0) as u32, (h as f64 * scale).round().max(1.0) as u32);
        let scaler = f.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
        let conv = f.CreateFormatConverter().ok()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; (tw * th * 4) as usize];
        conv.CopyPixels(std::ptr::null(), tw * 4, &mut px).ok()?;
        Some(Image { w: tw, h: th, px })
    }
}

/// Save as PNG with WIC (for probes and screenshots).
pub fn save_png(img: &Image, path: &str) -> Res<()> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    let _com = Com::init();
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        let stream = f.CreateStream().map_err(|e| e.message())?;
        let wp = wide(path);
        stream.InitializeFromFilename(PCWSTR(wp.as_ptr()), GENERIC_WRITE.0).map_err(|e| e.message())?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).map_err(|e| e.message())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache).map_err(|e| e.message())?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut()).map_err(|e| e.message())?;
        let frame = frame.ok_or("no frame")?;
        frame.Initialize(None).map_err(|e| e.message())?;
        frame.SetSize(img.w, img.h).map_err(|e| e.message())?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).map_err(|e| e.message())?;
        frame.WritePixels(img.h, img.w * 4, &img.px).map_err(|e| e.message())?;
        frame.Commit().map_err(|e| e.message())?;
        enc.Commit().map_err(|e| e.message())?;
    }
    Ok(())
}

#[cfg(test)]
mod glyph_tests {
    use super::Image;
    fn img(px: &[[u8; 4]]) -> Image {
        let mut v = vec![];
        for _ in 0..4 {
            for p in px {
                v.extend_from_slice(p);
            }
        }
        Image { w: 4, h: px.len() as u32, px: v }
    }
    #[test]
    fn keep_original_icon_pixels_even_for_magnifier() {
        use super::*;
        unsafe {
            let h = LoadIconW(None, IDI_APPLICATION).unwrap();
            let small = native_icon(h, 14).unwrap();
            let zoom = native_icon(h, 72).unwrap();
            assert_eq!(small.w, zoom.w);
            assert_eq!(small.px, zoom.px);
            assert!(zoom.opaque_pixels() > 0);
        }
    }

    #[test]
    fn light_glyphs_turn_dark_and_colour_stays() {
        let white = img(&[[255, 255, 255, 255], [240, 240, 240, 200], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0], [250, 250, 250, 255]]);
        assert!(white.is_light_glyph());
        let d = white.for_light_bar();
        assert_eq!(&d.px[0..4], &[0x30, 0x27, 0x1F, 255]);
        assert_eq!(d.px[7], 200);
        // a coloured logo (blue) and a dark glyph stay
        let blue = img(&[[255, 120, 20, 255], [255, 255, 255, 255], [250, 110, 30, 255]]);
        assert!(!blue.is_light_glyph());
        let dark = img(&[[30, 30, 30, 255], [40, 40, 40, 255]]);
        assert!(!dark.is_light_glyph());
        // a filled white plate: an app's own look, left alone
        assert!(!img(&[[255, 255, 255, 255], [250, 250, 250, 255], [255, 255, 255, 255]]).is_light_glyph());
        // almost nothing drawn: left alone
        assert!(!img(&[[255, 255, 255, 255]]).is_light_glyph());
    }
    #[test]
    fn excess_padding_trimmed_but_normal_icons_untouched() {
        let mk = |size: u32, margin: u32| {
            let mut px = vec![0u8; (size * size * 4) as usize];
            for y in margin..(size - margin) {
                for x in margin..(size - margin) {
                    let i = ((y * size + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&[200, 100, 50, 255]);
                }
            }
            Image { w: size, h: size, px }
        };
        // 64x64 with 20px border (24x24 glyph = 37.5%): cropped down cleanly
        let padded = mk(64, 20).trim_excess_padding();
        assert!(padded.w < 36 && padded.w == padded.h && padded.w >= 24);
        // 64x64 with 4px border (56x56 glyph = 87.5%): left untouched
        let normal = mk(64, 4).trim_excess_padding();
        assert_eq!((normal.w, normal.h), (64, 64));
        // empty transparent canvas: untouched, no panic
        let empty = Image { w: 32, h: 32, px: vec![0u8; 32 * 32 * 4] }.trim_excess_padding();
        assert_eq!((empty.w, empty.h), (32, 32));
    }
}
