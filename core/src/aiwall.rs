//! Wallpapers made with AI (Sajjad, 2026-11-28): a short prompt (Persian or English) becomes a picture at the
//! screen's own resolution. Two picture makers:
//! - Free (default): our Cloudflare Worker `rtb-wallpaper` (Source Code/worker) on Sajjad's account runs Workers AI
//!   FLUX.2 [klein] 4B (up to 2048 a side; 1920x1080 takes ~12 s). Daily limits there: per install and for everyone
//!   (Cloudflare's free allowance). Screens wider than 2048 get the 2048 picture scaled up (an AI upscaler was put
//!   off by Sajjad, 2026-11-28).
//! - Gemini: the USER's own paid key (Gemini image models give 429 "limit 0" to free keys, measured 2026-11-28).
//! - OFF by default: the Settings switch turns it on; Gemini also needs a saved key.
//! - The key is stored encrypted for the current Windows user (DPAPI) in the data folder (`gemini.key`), never in
//!   a settings file or a log. Google is called directly: no relay of any kind (Sajjad 2026-11-30; old relay
//!   settings are simply ignored).
//! - Model and sizes from Google's live docs (2026-11-28, ai.google.dev/gemini-api/docs/image-generation):
//!   the Interactions API (POST /v1beta/interactions), model "gemini-nano-banana-2.1" (4K capable),
//!   response_format {type: image, aspect_ratio "16:9", image_size "1K" | "2K" | "4K"}; 16:9 sizes 1376x768,
//!   2752x1536, 5504x3072. The smallest size that covers the screen is asked for, then scaled to it exactly.
//! - Only the prompt is sent. Honours HTTPS_PROXY, else the system proxy (WinHTTP automatic proxy).
use crate::util::*;
use serde_json::{Value, json};
use std::path::PathBuf;
use windows::core::PCWSTR;

const GOOGLE: &str = "https://generativelanguage.googleapis.com";
/// Tried in order (the first is the documented 4K model; the others when it is not offered to this key).
pub const MODELS: [&str; 2] = ["gemini-nano-banana-2.1", "gemini-3-pro-image"];
pub const GET_KEY_URL: &str = "https://aistudio.google.com/apikey";
/// The free picture maker and the token that tells it the call comes from this app.
const FREE_URL: &str = "https://rtb-wallpaper.ource--ode.workers.dev/v1/wallpaper";
const APP_TOKEN: &str = include_str!("../../worker/app-token.txt");
/// The largest side the free model makes.
pub const FREE_MAX: u32 = 2048;

fn key_path() -> PathBuf {
    data_dir().join("gemini.key")
}
fn settings_path() -> PathBuf {
    data_dir().join("ai.json")
}
fn settings() -> Value {
    std::fs::read_to_string(settings_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}))
}
fn save_settings(v: &Value) -> Res<()> {
    write_atomic(&settings_path(), serde_json::to_string_pretty(v).unwrap_or_default().as_bytes())
}

/// The newest picture made so far (in Pictures\AI wallpapers), if any.
pub fn last_saved() -> Option<String> {
    let dir = PathBuf::from(std::env::var("USERPROFILE").ok()?).join("Pictures").join("AI wallpapers");
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".jpg"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p.to_string_lossy().into_owned())
}

/// The Settings switch (off by default).
pub fn enabled() -> bool {
    settings()["enabled"].as_bool().unwrap_or(false)
}
pub fn set_enabled(on: bool) -> Res<()> {
    let mut s = settings();
    s["enabled"] = json!(on);
    save_settings(&s)
}

/// The picture maker: false = free (default), true = the user's own Gemini key.
pub fn use_gemini() -> bool {
    settings()["engine"].as_str() == Some("gemini")
}
pub fn set_gemini(on: bool) -> Res<()> {
    let mut s = settings();
    s["engine"] = json!(if on { "gemini" } else { "free" });
    save_settings(&s)
}

/// A random id for this install (the free picture maker counts pictures per install and day). Nothing else in it.
pub fn install_id() -> String {
    let p = data_dir().join("install-id");
    if let Some(id) = std::fs::read_to_string(&p).ok().map(|s| s.trim().to_string()).filter(|s| s.len() >= 16) {
        return id;
    }
    let mut b = [0u8; 16];
    unsafe {
        let _ = windows::Win32::Security::Cryptography::BCryptGenRandom(None, &mut b, windows::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG);
    }
    let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let _ = std::fs::write(&p, &id);
    id
}

/// The size the free model is asked for: the screen itself when it fits (sides rounded up to 16), else the
/// largest size of the same shape (sides up to 2048).
pub fn free_size(w: u32, h: u32) -> (u32, u32) {
    let k = (FREE_MAX as f64 / w.max(h).max(1) as f64).min(1.0);
    let r16 = |v: f64| (((v.ceil() as u32).max(256) + 15) / 16 * 16).min(FREE_MAX);
    (r16(w as f64 * k), r16(h as f64 * k))
}

pub fn has_key() -> bool {
    load_key().is_some()
}

pub fn set_key(key: &str) -> Res<()> {
    let key = key.trim();
    if key.len() < 20 || key.contains(char::is_whitespace) {
        return Err("that does not look like a Gemini API key".into());
    }
    let blob = dpapi(key.as_bytes(), true)?;
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    std::fs::write(key_path(), blob).map_err(|e| e.to_string())
}

pub fn clear_key() {
    let _ = std::fs::remove_file(key_path());
}

fn load_key() -> Option<String> {
    let blob = std::fs::read(key_path()).ok()?;
    String::from_utf8(dpapi(&blob, false).ok()?).ok().filter(|k| !k.is_empty())
}

/// The saved Gemini key with its address, for AI search's last fallback: (key, base url).
pub fn gemini_route() -> Option<(String, String)> {
    Some((load_key()?, GOOGLE.to_string()))
}

/// CryptProtectData / CryptUnprotectData for the current user.
fn dpapi(data: &[u8], protect: bool) -> Res<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::*;
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let r = if protect {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        r.map_err(|e| e.message())?;
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Ok(v)
    }
}

// ------------------------------------------------------------------------------------------------ HTTP

/// POST JSON; (status code, body). Generation can take a minute: long receive timeout.
fn http_post(url: &str, headers: &str, body: &str) -> Res<(u32, Vec<u8>)> {
    http_req("POST", url, headers, body, "Cannot reach the picture maker (check the internet or VPN)")
}

/// GET a page; (status code, body). Also used for time.ir's occasions.
pub fn http_get(url: &str) -> Res<(u32, Vec<u8>)> {
    http_req("GET", url, "", "", "Cannot reach the site (check the internet)")
}

/// The one HTTPS helper of the app (aiweb::http), with this caller's own plain words for "no answer".
fn http_req(method: &str, url: &str, headers: &str, body: &str, unreachable: &str) -> Res<(u32, Vec<u8>)> {
    crate::aiweb::http(method, url, headers, body, "RustTaskbar/0.1", 180_000).map_err(|e| if e == crate::aiweb::UNREACHABLE { unreachable.to_string() } else { e })
}

// ------------------------------------------------------------------------------------------------ the picture

/// The size to ask for: the smallest documented 16:9 size that covers a `w` x `h` screen.
pub fn image_size_for(w: u32, h: u32) -> &'static str {
    if w <= 1376 && h <= 768 {
        "1K"
    } else if w <= 2752 && h <= 1536 {
        "2K"
    } else {
        "4K"
    }
}

/// The first image in a reply, as bytes (base64 "data" next to "type": "image", or Gemini's inline data).
pub fn find_image(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) => {
            if m.get("type").and_then(Value::as_str) == Some("image") {
                if let Some(d) = m.get("data").and_then(Value::as_str) {
                    return Some(d.to_string());
                }
            }
            for k in ["inlineData", "inline_data"] {
                if let Some(d) = m.get(k).and_then(|x| x.get("data")).and_then(Value::as_str) {
                    return Some(d.to_string());
                }
            }
            m.values().find_map(find_image)
        }
        Value::Array(a) => a.iter().find_map(find_image),
        _ => None,
    }
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// One short line for the panel from an HTTP status and reply.
fn error_line(code: u32, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body).to_lowercase();
    match code {
        400 if text.contains("api key") => "The Gemini key was refused".into(),
        400 if text.contains("safety") || text.contains("blocked") || text.contains("prohibited") => "The picture was refused; try other words".into(),
        401 | 403 => "The Gemini key was refused".into(),
        404 => "The image model is not offered to this key".into(),
        429 => "Quota reached; try later".into(),
        500..=599 => "Gemini is busy; try again".into(),
        _ => format!("Gemini said no ({code})"),
    }
}

/// Make a wallpaper for a `w` x `h` screen from `prompt`; returns the saved picture. Blocking (a minute or less):
/// run it on a worker with COM initialised. `dry`: only say what would be sent.
pub fn generate(prompt: &str, w: u32, h: u32, dry: bool) -> Res<String> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("Type what the picture should show".into());
    }
    if !use_gemini() {
        return generate_free(prompt, w, h, dry);
    }
    let key = load_key().ok_or("Add your Gemini key in Settings")?;
    let size = image_size_for(w, h);
    let base = GOOGLE;
    let headers = format!("Content-Type: application/json\r\nx-goog-api-key: {key}\r\n");
    // a desktop picture: wide, calm, no text or frames
    let full = format!("{prompt}\n\nA desktop wallpaper, 16:9 landscape, high detail, no text, no watermark, no borders.");
    if dry {
        return Ok(format!("would ask {} for a {size} 16:9 picture", MODELS[0]));
    }
    let mut last = String::new();
    for model in MODELS {
        let body = json!({"model": model, "input": full, "response_format": {"type": "image", "mime_type": "image/jpeg", "aspect_ratio": "16:9", "image_size": size}});
        let (code, reply) = http_post(&format!("{base}/v1beta/interactions"), &headers, &body.to_string())?;
        if code == 404 {
            last = error_line(code, &reply);
            continue;
        }
        if code != 200 {
            return Err(error_line(code, &reply));
        }
        let v: Value = serde_json::from_slice(&reply).map_err(|_| "Gemini sent something that is not a picture")?;
        let data = find_image(&v).ok_or("No picture came back; try other words")?;
        let bytes = b64_decode(&data).ok_or("The picture could not be read")?;
        let dir = PathBuf::from(std::env::var("USERPROFILE").map_err(|_| "no USERPROFILE")?).join("Pictures").join("AI wallpapers");
        return save_scaled(&dir, &bytes, w, h);
    }
    Err(if last.is_empty() { "No image model answered".into() } else { last })
}

/// The free path: our Worker makes the picture at the screen size (up to 2048 a side).
fn generate_free(prompt: &str, w: u32, h: u32, dry: bool) -> Res<String> {
    let (gw, gh) = free_size(w, h);
    if dry {
        return Ok(format!("would ask the free picture maker for {gw}x{gh}"));
    }
    let body = json!({"prompt": prompt, "width": gw, "height": gh, "id": install_id()});
    let headers = format!("Content-Type: application/json\r\nx-rtb-app: {}\r\n", APP_TOKEN.trim());
    let (code, reply) = http_post(FREE_URL, &headers, &body.to_string())?;
    if code != 200 {
        // the Worker says why in one line
        let msg = serde_json::from_slice::<Value>(&reply).ok().and_then(|v| v["message"].as_str().map(str::to_string));
        return Err(match (code, msg) {
            (_, Some(m)) if code < 500 || code == 503 => m,
            _ => format!("The picture maker said no ({code})"),
        });
    }
    if reply.len() < 1000 {
        return Err("No picture came back; try again".into());
    }
    let dir = PathBuf::from(std::env::var("USERPROFILE").map_err(|_| "no USERPROFILE")?).join("Pictures").join("AI wallpapers");
    save_scaled(&dir, &reply, w, h)
}

/// Scale the picture to cover `w` x `h` exactly (high-quality resample, middle crop) and save it as a JPEG in
/// `dir` (Pictures\AI wallpapers).
fn save_scaled(dir: &std::path::Path, bytes: &[u8], w: u32, h: u32) -> Res<String> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let out = dir.join(format!("wallpaper-{stamp}-{w}x{h}.jpg"));
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        let stream = f.CreateStream().map_err(|e| e.message())?;
        stream.InitializeFromMemory(bytes).map_err(|e| e.message())?;
        let dec = f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).map_err(|e| e.message())?;
        let frame = dec.GetFrame(0).map_err(|e| e.message())?;
        let (mut sw, mut sh) = (0u32, 0u32);
        frame.GetSize(&mut sw, &mut sh).map_err(|e| e.message())?;
        if sw == 0 || sh == 0 {
            return Err("The picture is empty".into());
        }
        let k = (w as f64 / sw as f64).max(h as f64 / sh as f64);
        let (tw, th) = (((sw as f64 * k).round() as u32).max(w), ((sh as f64 * k).round() as u32).max(h));
        let sc = f.CreateBitmapScaler().map_err(|e| e.message())?;
        // Fant for shrinking, high-quality cubic for growing
        let mode = if k < 1.0 { WICBitmapInterpolationModeFant } else { WICBitmapInterpolationModeHighQualityCubic };
        sc.Initialize(&frame, tw, th, mode).map_err(|e| e.message())?;
        let clip = f.CreateBitmapClipper().map_err(|e| e.message())?;
        clip.Initialize(&sc, &WICRect { X: ((tw - w) / 2) as i32, Y: ((th - h) / 2) as i32, Width: w as i32, Height: h as i32 }).map_err(|e| e.message())?;
        let conv = f.CreateFormatConverter().map_err(|e| e.message())?;
        conv.Initialize(&clip, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).map_err(|e| e.message())?;
        let ws = f.CreateStream().map_err(|e| e.message())?;
        let wp = wide(&out.to_string_lossy());
        ws.InitializeFromFilename(PCWSTR(wp.as_ptr()), windows::Win32::Foundation::GENERIC_WRITE.0).map_err(|e| e.message())?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null()).map_err(|e| e.message())?;
        enc.Initialize(&ws, WICBitmapEncoderNoCache).map_err(|e| e.message())?;
        let mut props: Option<windows::Win32::System::Com::StructuredStorage::IPropertyBag2> = None;
        let mut fr: Option<IWICBitmapFrameEncode> = None;
        enc.CreateNewFrame(&mut fr, &mut props).map_err(|e| e.message())?;
        let fr = fr.ok_or("encoder")?;
        fr.Initialize(props.as_ref()).map_err(|e| e.message())?;
        fr.SetSize(w, h).map_err(|e| e.message())?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        fr.SetPixelFormat(&mut fmt).map_err(|e| e.message())?;
        fr.WriteSource(&conv, std::ptr::null()).map_err(|e| e.message())?;
        fr.Commit().map_err(|e| e.message())?;
        enc.Commit().map_err(|e| e.message())?;
    }
    Ok(out.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_cover_the_screen() {
        assert_eq!(image_size_for(1366, 768), "1K");
        assert_eq!(image_size_for(1920, 1080), "2K");
        assert_eq!(image_size_for(2560, 1440), "2K");
        assert_eq!(image_size_for(3840, 2160), "4K");
    }
    #[test]
    fn free_sizes_cover_the_screen() {
        assert_eq!(free_size(1920, 1080), (1920, 1088));
        assert_eq!(free_size(1366, 768), (1376, 768));
        assert_eq!(free_size(2560, 1440), (2048, 1152));
        assert_eq!(free_size(3440, 1440), (2048, 864));
        assert_eq!(free_size(1080, 1920), (1088, 1920));
    }
    #[test]
    fn finds_the_image_in_a_reply() {
        let v = json!({"steps": [{"type": "model_output", "content": [{"type": "text", "text": "ok"}, {"type": "image", "data": "aGk=", "mime_type": "image/jpeg"}]}]});
        assert_eq!(find_image(&v).as_deref(), Some("aGk="));
        let g = json!({"candidates": [{"content": {"parts": [{"inlineData": {"mimeType": "image/png", "data": "aGk="}}]}}]});
        assert_eq!(find_image(&g).as_deref(), Some("aGk="));
        assert_eq!(b64_decode("aGk=").unwrap(), b"hi");
    }
    #[test]
    fn scales_a_picture_to_the_screen() {
        let _c = Com::init();
        // a tiny 4x2 BMP made here, scaled up to 32x18
        let mut bmp = vec![];
        let row = 4 * 3; // already a multiple of 4
        let size = 54 + row * 2;
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(size as u32).to_le_bytes());
        bmp.extend_from_slice(&[0, 0, 0, 0]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&4i32.to_le_bytes());
        bmp.extend_from_slice(&2i32.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&[0u8; 24]);
        bmp.extend(std::iter::repeat_n(120u8, row * 2));
        let dir = std::env::temp_dir().join(format!("rtb-aiwall-{}", std::process::id()));
        let p = save_scaled(&dir, &bmp, 32, 18).unwrap();
        assert!(std::path::Path::new(&p).is_file());
        let img = crate::icons::picture_thumb(&p, 32, 18).unwrap();
        assert_eq!((img.w, img.h), (32, 18));
    }
}
