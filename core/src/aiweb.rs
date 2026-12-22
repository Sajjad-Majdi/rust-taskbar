//! The AI behind AI search (Sajjad 2026-11-29: «لاگین با جفتشو بزار»): the user's own sign-in to DeepSeek or Le Chat
//! (Mistral) in a small window of the app's own (`ailogin`), then the site's web backend is called directly. No API
//! key, no relay, nothing shipped or hard-coded: the session is kept here, DPAPI-encrypted for this Windows user.
//!
//! Order: DeepSeek (plain HTTPS, `deepseek`), then Mistral (Le Chat, inside a hidden WebView2 page with the sign-in
//! window's profile, `mistral`), then the optional Gemini key of AI wallpapers (Settings) as the last fallback,
//! straight to Google (no relay of any kind, Sajjad 2026-11-30). Any failure falls through to the next one; when
//! none works the user sees one plain line (`NO_ANSWER`, or where to sign in) and the reasons go to the log.
use crate::util::*;
use serde_json::{Value, json};
use std::ffi::c_void;
use windows::Win32::Networking::WinHttp::*;
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    DeepSeek,
    Mistral,
}

impl Provider {
    pub fn id(self) -> &'static str {
        match self {
            Provider::DeepSeek => "deepseek",
            Provider::Mistral => "mistral",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Provider::DeepSeek => "DeepSeek",
            Provider::Mistral => "Mistral",
        }
    }
    pub fn parse(s: &str) -> Option<Provider> {
        match s.to_ascii_lowercase().as_str() {
            "deepseek" | "ds" => Some(Provider::DeepSeek),
            "mistral" | "lechat" | "le-chat" => Some(Provider::Mistral),
            _ => None,
        }
    }
    /// The page the hidden browser opens to make its calls from (same origin as the API).
    pub fn home_url(self) -> &'static str {
        match self {
            Provider::DeepSeek => "https://chat.deepseek.com/",
            Provider::Mistral => "https://chat.mistral.ai/chat",
        }
    }
    /// The site's own sign-in page, shown in the sign-in window.
    pub fn login_url(self) -> &'static str {
        match self {
            Provider::DeepSeek => "https://chat.deepseek.com/sign_in",
            Provider::Mistral => "https://chat.mistral.ai/chat",
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the kept sessions (DPAPI)

fn session_path(p: Provider) -> std::path::PathBuf {
    data_dir().join(format!("ai-{}.bin", p.id()))
}

pub fn dpapi(data: &[u8], protect: bool) -> Res<Vec<u8>> {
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

/// Keep a session: DeepSeek's token, or Le Chat's cookies as one Cookie header.
pub fn save_session(p: Provider, secret: &str) -> Res<()> {
    if secret.trim().is_empty() {
        return Err("empty session".into());
    }
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    write_atomic(&session_path(p), &dpapi(secret.as_bytes(), true)?)
}

pub fn session(p: Provider) -> Option<String> {
    let b = std::fs::read(session_path(p)).ok()?;
    String::from_utf8(dpapi(&b, false).ok()?).ok().filter(|s| !s.trim().is_empty())
}

pub fn signed_in(p: Provider) -> bool {
    session_path(p).is_file()
}

/// Sign out: the kept session goes (the sign-in window's own cookies go too, in `ailogin::forget`).
pub fn sign_out(p: Provider) -> Res<()> {
    let path = session_path(p);
    if path.is_file() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// DeepSeek keeps `userToken` in localStorage as {"value": "...", "__version": "0"} (or the bare token).
pub fn token_from_storage(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "null" {
        return None;
    }
    // ExecuteScript hands back a JSON string: unwrap it first
    let inner = serde_json::from_str::<Value>(raw).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| raw.to_string());
    let t = match serde_json::from_str::<Value>(&inner) {
        Ok(v) if v.is_object() => v["value"].as_str().unwrap_or("").to_string(),
        Ok(Value::String(s)) => s,
        _ => inner,
    };
    let t = t.trim().to_string();
    (t.len() >= 16 && !t.contains(char::is_whitespace)).then_some(t)
}

// ---------------------------------------------------------------------------------------------------------------
// status

/// What Settings and `rtb ai-status` show.
pub fn status() -> Value {
    json!({
        "deepseek": {"signed_in": signed_in(Provider::DeepSeek), "ready": signed_in(Provider::DeepSeek)},
        "mistral": {"signed_in": signed_in(Provider::Mistral), "ready": signed_in(Provider::Mistral)},
        "gemini": {"key": crate::aiwall::has_key()},
    })
}

/// Can AI search run at all (a sign-in or a key)?
pub fn available() -> bool {
    signed_in(Provider::DeepSeek) || signed_in(Provider::Mistral) || crate::aiwall::has_key()
}

// ---------------------------------------------------------------------------------------------------------------
// one completion through the chain

/// Ask the first AI that works: (answer text, who answered). `system` and `prompt` go as one message to the web
/// chats (they have no system part). A failure is one plain line (`NO_ANSWER`, `SIGN_IN_AGAIN` when every sign-in
/// asked has expired, `NEEDS_SIGN_IN` when nobody can be asked); the reasons go to the log.
pub fn complete(system: &str, prompt: &str) -> Res<(String, &'static str)> {
    complete_with(system, prompt, &|p, text| match p {
        Some(Provider::DeepSeek) => crate::deepseek::complete(&session(Provider::DeepSeek).ok_or("DeepSeek: not signed in")?, text),
        Some(Provider::Mistral) => crate::mistral::complete(text, &|| false),
        None => gemini(system, prompt),
    })
}

/// The only lines the user ever sees about the AI (Sajjad 2026-11-30: no names of the AIs, no region, quota or relay
/// words, no chained reasons); the reasons go to the log.
pub const NO_ANSWER: &str = "AI search could not answer";
pub const NEEDS_SIGN_IN: &str = "AI search needs a sign-in: Settings \u{203a} AI";
pub const SIGN_IN_AGAIN: &str = "Sign in again to use AI search: Settings \u{203a} AI";

/// The line shown for a failed AI search: the sign-in lines stay, anything else becomes `NO_ANSWER` (its reason
/// goes to the log).
pub fn plain(e: &str) -> String {
    if e == NEEDS_SIGN_IN || e == SIGN_IN_AGAIN || e == NO_ANSWER {
        return e.to_string();
    }
    if !cfg!(test) {
        crate::taskbar::log(&format!("AI search: {e}"));
    }
    NO_ANSWER.to_string()
}

/// The chain itself, with the callers swapped in tests.
pub fn complete_with(system: &str, prompt: &str, call: &dyn Fn(Option<Provider>, &str) -> Res<String>) -> Res<(String, &'static str)> {
    let one = format!("{system}\n\n{prompt}");
    let mut why = vec![];
    let mut expired = 0;
    for p in [Provider::DeepSeek, Provider::Mistral] {
        if !signed_in(p) && !cfg!(test) {
            continue;
        }
        match call(Some(p), &one) {
            Ok(t) => return Ok((t, p.name())),
            Err(e) => {
                expired += e.contains("sign in again") as usize;
                why.push(e);
            }
        }
    }
    if crate::aiwall::has_key() || cfg!(test) {
        match call(None, &one) {
            Ok(t) => return Ok((t, "Gemini")),
            Err(e) => why.push(format!("Gemini: {e}")),
        }
    }
    if why.is_empty() {
        return Err(NEEDS_SIGN_IN.into());
    }
    if !cfg!(test) {
        crate::taskbar::log(&format!("AI search: {}", why.join(" | ")));
    }
    Err(if expired == why.len() { SIGN_IN_AGAIN } else { NO_ANSWER }.into())
}

const GEMINI_MODELS: [&str; 2] = ["gemini-3.5-flash-lite", "gemini-3.1-flash-lite"];

/// The Gemini key of AI wallpapers, as the last fallback (straight to Google).
fn gemini(system: &str, prompt: &str) -> Res<String> {
    let (key, base) = crate::aiwall::gemini_route().ok_or("no Gemini key")?;
    let body = json!({
        "systemInstruction": {"parts": [{"text": system}]},
        "contents": [{"role": "user", "parts": [{"text": prompt}]}],
        "generationConfig": {"temperature": 0.2, "maxOutputTokens": 800},
    });
    let mut last = String::new();
    for m in GEMINI_MODELS {
        let url = format!("{base}/v1beta/models/{m}:generateContent");
        let headers = format!("Content-Type: application/json\r\nx-goog-api-key: {key}\r\n");
        let (code, b) = http("POST", &url, &headers, &body.to_string(), "RustTaskbar/0.4", 40_000)?;
        if code == 200 {
            let v: Value = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
            let parts = v["candidates"][0]["content"]["parts"].as_array().cloned().unwrap_or_default();
            let t: String = parts.iter().filter(|p| !p["thought"].as_bool().unwrap_or(false)).filter_map(|p| p["text"].as_str()).collect();
            if !t.is_empty() {
                return Ok(t);
            }
        }
        last = match code {
            429 => "the free quota is used up, try later".into(),
            400 | 401 | 403 => "the key was refused".into(),
            c => format!("answered {c}"),
        };
        if matches!(code, 400 | 401 | 403) {
            break;
        }
    }
    Err(last)
}

// ---------------------------------------------------------------------------------------------------------------
// HTTP (WinHTTP; HTTPS_PROXY, else the system proxy, so it works behind a VPN)

struct Handles(Vec<*mut c_void>);
impl Drop for Handles {
    fn drop(&mut self) {
        for h in self.0.iter().rev() {
            if !h.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(*h);
                }
            }
        }
    }
}

pub(crate) const UNREACHABLE: &str = "cannot reach the AI (check the internet, VPN or proxy)";
/// No answer of ours is larger (a 4K picture as text is about 40 MB).
const MAX_BODY: usize = 128 * 1024 * 1024;

/// One HTTPS request: (status, body). `headers` are "Name: value\r\n" lines; `agent` is the User-Agent.
pub fn http(method: &str, url: &str, headers: &str, body: &str, agent: &str, timeout_ms: i32) -> Res<(u32, Vec<u8>)> {
    unsafe {
        let wurl = wide(url);
        let mut host = [0u16; 256];
        let mut path = [0u16; 2048];
        let mut extra = [0u16; 2048];
        let mut uc = URL_COMPONENTS {
            dwStructSize: size_of::<URL_COMPONENTS>() as u32,
            lpszHostName: windows::core::PWSTR(host.as_mut_ptr()),
            dwHostNameLength: host.len() as u32,
            lpszUrlPath: windows::core::PWSTR(path.as_mut_ptr()),
            dwUrlPathLength: path.len() as u32,
            lpszExtraInfo: windows::core::PWSTR(extra.as_mut_ptr()),
            dwExtraInfoLength: extra.len() as u32,
            ..Default::default()
        };
        WinHttpCrackUrl(&wurl[..wurl.len() - 1], 0, &mut uc).map_err(|e| e.message())?;
        let full_path = wide(&format!("{}{}", from_wide(&path), from_wide(&extra)));
        let wagent = wide(agent);
        // a variable that is there but empty means no proxy
        let env_proxy = ["HTTPS_PROXY", "https_proxy"].iter().find_map(|k| std::env::var(k).ok().filter(|p| !p.trim().is_empty())).map(|p| {
            let p = p.trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
            wide(p.rsplit('@').next().unwrap_or(p))
        });
        let s = match &env_proxy {
            Some(p) => WinHttpOpen(PCWSTR(wagent.as_ptr()), WINHTTP_ACCESS_TYPE_NAMED_PROXY, PCWSTR(p.as_ptr()), PCWSTR::null(), 0),
            None => WinHttpOpen(PCWSTR(wagent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0),
        };
        if s.is_null() {
            return Err(UNREACHABLE.into());
        }
        let mut hs = Handles(vec![s]);
        let _ = WinHttpSetTimeouts(s, 10_000, 15_000, timeout_ms, timeout_ms);
        let c = WinHttpConnect(s, PCWSTR(host.as_ptr()), uc.nPort, 0);
        hs.0.push(c);
        if c.is_null() {
            return Err(UNREACHABLE.into());
        }
        let verb = wide(method);
        let r = WinHttpOpenRequest(c, PCWSTR(verb.as_ptr()), PCWSTR(full_path.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE);
        hs.0.push(r);
        if r.is_null() {
            return Err(UNREACHABLE.into());
        }
        let wh: Vec<u16> = headers.encode_utf16().collect();
        let b = body.as_bytes();
        // an empty slice must go as None (windows-rs would pass a dangling pointer)
        if WinHttpSendRequest(r, if wh.is_empty() { None } else { Some(&wh) }, if b.is_empty() { None } else { Some(b.as_ptr().cast()) }, b.len() as u32, b.len() as u32, 0).is_err() || WinHttpReceiveResponse(r, std::ptr::null_mut()).is_err() {
            return Err(UNREACHABLE.into());
        }
        let mut status = 0u32;
        let mut sz = 4u32;
        let _ = WinHttpQueryHeaders(r, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut _), &mut sz, std::ptr::null_mut());
        let mut out = vec![];
        loop {
            let mut avail = 0u32;
            // a transfer that breaks off is an error, never a short answer
            if WinHttpQueryDataAvailable(r, &mut avail).is_err() {
                return Err(UNREACHABLE.into());
            }
            if avail == 0 {
                break;
            }
            if out.len() + avail as usize > MAX_BODY {
                return Err("the answer is too large".into());
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut got = 0u32;
            if WinHttpReadData(r, chunk.as_mut_ptr() as *mut _, avail, &mut got).is_err() {
                return Err(UNREACHABLE.into());
            }
            if got == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..got as usize]);
        }
        Ok((status, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_forms() {
        assert_eq!(token_from_storage(r#""{\"value\":\"abcdefghijklmnopqrstuvwx\",\"__version\":\"0\"}""#).as_deref(), Some("abcdefghijklmnopqrstuvwx"));
        assert_eq!(token_from_storage(r#"{"value":"abcdefghijklmnopqrstuvwx","__version":"0"}"#).as_deref(), Some("abcdefghijklmnopqrstuvwx"));
        assert_eq!(token_from_storage("\"abcdefghijklmnopqrstuvwx\"").as_deref(), Some("abcdefghijklmnopqrstuvwx"));
        assert_eq!(token_from_storage("null"), None);
        assert_eq!(token_from_storage("\"short\""), None);
    }
    #[test]
    fn chain_falls_through_in_order() {
        use std::cell::RefCell;
        let seen = RefCell::new(vec![]);
        let r = complete_with("sys", "q", &|p, text| {
            seen.borrow_mut().push(p.map(|p| p.id()).unwrap_or("gemini"));
            assert!(text.starts_with("sys\n\nq"));
            match p {
                Some(Provider::DeepSeek) => Err("DeepSeek: the sign-in has expired, sign in again".into()),
                Some(Provider::Mistral) => Err("Mistral answered 500".into()),
                None => Ok("{}".into()),
            }
        });
        assert_eq!(r.unwrap(), ("{}".to_string(), "Gemini"));
        assert_eq!(*seen.borrow(), ["deepseek", "mistral", "gemini"]);
        let r = complete_with("s", "q", &|p, _| if p == Some(Provider::DeepSeek) { Ok("x".into()) } else { panic!("not asked") });
        assert_eq!(r.unwrap().1, "DeepSeek");
        // what the user sees is one plain line, never the reasons or the names of the AIs
        let e = complete_with("s", "q", &|_, _| Err("no".into())).unwrap_err();
        assert_eq!(e, NO_ANSWER);
        let e = complete_with("s", "q", &|p, _| Err(match p { Some(p) => format!("{}: the sign-in has expired, sign in again", p.name()), None => "the key was refused".into() })).unwrap_err();
        assert_eq!(e, NO_ANSWER);
        let r = complete_with("s", "q", &|p, _| if p == Some(Provider::Mistral) { Ok("m".into()) } else { Err("x".into()) });
        assert_eq!(r.unwrap(), ("m".to_string(), "Mistral"));
        for e in ["Mistral answered 500", "Gemini: the free quota is used up, try later", "relay down"] {
            let shown = plain(e);
            assert_eq!(shown, NO_ANSWER);
            for word in ["Mistral", "Gemini", "DeepSeek", "relay", "region", "quota", "ready"] {
                assert!(!shown.contains(word));
            }
        }
        assert_eq!(plain(NEEDS_SIGN_IN), NEEDS_SIGN_IN);
    }
    #[test]
    fn sessions_are_encrypted_on_disk() {
        let blob = dpapi(b"secret-token-123", true).unwrap();
        assert!(!blob.windows(6).any(|w| w == b"secret"));
        assert_eq!(dpapi(&blob, false).unwrap(), b"secret-token-123");
    }
}
