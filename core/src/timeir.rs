//! The day's occasions (Sajjad, 2026-11-28: «مناسبت هارو از time.ir بگیر», then «مناسبت های سالنمای رسمی ایران رو
//! باید داشته باشه کامل»). time.ir's home page carries only part of the month (no «روز دانشجو», no «روز مجلس»), so the
//! whole official year comes from bahesab.ir's year page (every day of the official calendar, holidays marked), and
//! time.ir's events are added where they say something more. Cached per Jalali month in the data folder; with no
//! cache (offline) the built-in table in `calendar::occasions` is used instead.
use crate::util::*;
use serde_json::{Value, json};

/// One occasion of a day, as time.ir lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub title: String,
    pub holiday: bool,
    pub jy: i64,
    pub jm: i64,
    pub jd: i64,
}

const URL: &str = "https://www.time.ir/";
/// The official calendar of a year: `{year}` is the Jalali year.
const BAHESAB: &str = "https://www.bahesab.ir/time/{year}/";

/// Persian digits (or ASCII) to a number.
fn fa_num(s: &str) -> Option<i64> {
    let d: String = s.chars().filter_map(|c| match c {
        '۰'..='۹' => char::from_digit(c as u32 - '۰' as u32, 10),
        '0'..='9' => Some(c),
        _ => None,
    }).collect();
    d.parse().ok()
}

/// Arabic letter forms to Persian ones, runs of space to one.
fn clean(s: &str) -> String {
    s.replace('ي', "ی").replace('ك', "ک").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The official occasions of Jalali year `jy` in a bahesab.ir year page: each day is
/// `<span class="M2[ ho]">D MONTH</span>` then its occasions joined by " - " (a holiday's carries «تعطیل»), up to `<br`.
pub fn parse_bahesab(html: &str, jy: i64) -> Vec<Event> {
    let mut out: Vec<Event> = vec![];
    let mut rest = html;
    while let Some(i) = rest.find("<span class=\"M2") {
        rest = &rest[i + 1..];
        let Some(gt) = rest.find('>') else { break };
        let Some(end) = rest[gt..].find("</span>") else { break };
        let head = clean(&rest[gt + 1..gt + end]);
        let body_start = gt + end + "</span>".len();
        let after = &rest[body_start..];
        let stop = [after.find("<br"), after.find("<span class=\"M2"), after.find("</p>")].into_iter().flatten().min().unwrap_or(after.len());
        let body = &after[..stop];
        let mut words = head.split(' ');
        let (Some(jd), Some(mname)) = (words.next().and_then(fa_num), words.next()) else { continue };
        let Some(jm) = crate::calendar::JALALI_MONTHS.iter().position(|m| *m == mname).map(|k| k as i64 + 1) else { continue };
        // the occasions: tags out, then split at " - "
        let mut text = String::new();
        let mut in_tag = false;
        for c in body.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => text.push(c),
                _ => {}
            }
        }
        for item in text.split(" - ") {
            let holiday = item.contains("«تعطیل»");
            let title = clean(&item.replace("«تعطیل»", "")).trim_matches(|c: char| c == '-' || c.is_whitespace()).to_string();
            if title.is_empty() {
                continue;
            }
            let e = Event { title, holiday, jy, jm, jd };
            if !out.iter().any(|x| (x.jm, x.jd, &x.title) == (e.jm, e.jd, &e.title)) {
                out.push(e);
            }
        }
    }
    out
}

/// Two names of the same occasion ("روز نیروی دریایی" and "سالروز عملیات مروارید و روز نیروی دریایی ارتش"): one
/// holds the other, or most of the shorter one's words are in the longer one.
fn same_occasion(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> Vec<String> {
        clean(s).replace('\u{200c}', " ").split(|c: char| c.is_whitespace() || "()،,.-«»".contains(c)).filter(|w| w.chars().count() > 1 && !matches!(*w, "و" | "روز" | "ع" | "س" | "به")).map(String::from).collect()
    };
    let (wa, wb) = (norm(a), norm(b));
    let (short, long) = if wa.len() <= wb.len() { (wa, wb) } else { (wb, wa) };
    if short.is_empty() {
        return false;
    }
    let hit = short.iter().filter(|w| long.contains(w)).count();
    hit * 10 >= short.len() * 7
}

/// The official list with time.ir's events added where they name something new.
pub fn merge(official: Vec<Event>, extra: &[Event]) -> Vec<Event> {
    let mut out = official;
    for e in extra {
        match out.iter_mut().find(|x| (x.jy, x.jm, x.jd) == (e.jy, e.jm, e.jd) && same_occasion(&x.title, &e.title)) {
            Some(x) => x.holiday |= e.holiday,
            None => out.push(e.clone()),
        }
    }
    out
}

/// What the month's cache becomes: the new list when the official year came and it is no shorter than what is
/// kept, else the new events merged into the kept ones (a partial read never drops occasions).
fn keep_full(kept: Vec<Event>, new: Vec<Event>, official: bool) -> Vec<Event> {
    if official && new.len() >= kept.len() { new } else { merge(kept, &new) }
}

/// The first number after `"key":` in `s`.
fn num_after(s: &str, key: &str) -> Option<i64> {
    let pat = format!("\"{key}\":");
    let i = s.find(&pat)? + pat.len();
    let digits: String = s[i..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// The events in a time.ir page. The page data is JSON inside a JavaScript string, so its quotes come escaped
/// (\"); each event starts `{"id":N,"title":"…"` and its own fields come before its media object.
pub fn parse(html: &str) -> Vec<Event> {
    // one level of the string's own escapes goes (\" and \\); the JSON inside keeps its own
    let mut s = String::with_capacity(html.len());
    let mut it = html.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(n @ ('"' | '\\')) = it.peek().copied() {
                it.next();
                s.push(n);
                continue;
            }
        }
        s.push(c);
    }
    let mut out: Vec<Event> = vec![];
    let mut from = 0;
    while let Some(k) = s[from..].find(",\"title\":\"") {
        let t0 = from + k;
        from = t0 + 10;
        // an event: "{"id":<digits>" right before ,"title"
        let head = &s[..t0];
        let Some(open) = head.rfind("{\"id\":") else { continue };
        if !head[open + 6..].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let rest = &s[t0 + 10..];
        let Some(tend) = rest.find("\",\"") else { continue };
        let raw = &rest[..tend];
        // the title may hold JSON escapes (‌): decode it as a JSON string
        let title = serde_json::from_str::<String>(&format!("\"{raw}\"")).unwrap_or_else(|_| raw.to_string());
        // this object's own fields: up to the next object or title (a media object inside, a banner after)
        let Some(end) = rest.find("\"object_name\":\"event\"") else { continue };
        let stop = [rest.find("{\"id\":"), rest.find(",\"title\":\""), rest.find("\"object_name\":\"")].into_iter().flatten().min().unwrap_or(end).min(end);
        let obj = &rest[..stop];
        if !obj.contains("\"jalali_month\"") {
            continue;
        }
        let (Some(jy), Some(jm), Some(jd)) = (num_after(obj, "jalali_year"), num_after(obj, "jalali_month"), num_after(obj, "jalali_day")) else { continue };
        let holiday = obj.find("\"is_holiday\":").map(|i| obj[i + 13..].starts_with("true")).unwrap_or(false);
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() || !(1..=12).contains(&jm) || !(1..=31).contains(&jd) {
            continue;
        }
        let e = Event { title, holiday, jy, jm, jd };
        if !out.contains(&e) {
            out.push(e);
        }
    }
    out
}

fn cache_path(jy: i64, jm: i64) -> std::path::PathBuf {
    data_dir().join(format!("timeir-{jy}-{jm:02}.json"))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The cached events of a Jalali month (None: never fetched).
pub fn month(jy: i64, jm: i64) -> Option<Vec<Event>> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(cache_path(jy, jm)).ok()?).ok()?;
    Some(
        v["events"]
            .as_array()?
            .iter()
            .filter_map(|e| Some(Event { title: e["title"].as_str()?.to_string(), holiday: e["holiday"].as_bool().unwrap_or(false), jy, jm, jd: e["day"].as_i64()? }))
            .collect(),
    )
}

/// The cached events of one day (None: that month was never fetched).
pub fn day(jy: i64, jm: i64, jd: i64) -> Option<Vec<Event>> {
    Some(month(jy, jm)?.into_iter().filter(|e| e.jd == jd).collect())
}

/// Fetch again when the month was never fetched or the copy is a day old (time.ir adds and fixes events).
pub fn stale(jy: i64, jm: i64) -> bool {
    let Ok(s) = std::fs::read_to_string(cache_path(jy, jm)) else { return true };
    let fetched = serde_json::from_str::<Value>(&s).ok().and_then(|v| v["fetched"].as_u64()).unwrap_or(0);
    now_secs().saturating_sub(fetched) > 24 * 3600
}

/// Read the occasions of this Jalali year and cache each month. The number of events, or why not.
pub fn refresh() -> Res<usize> {
    refresh_year(0)
}

/// The same for the Jalali year `year` (0: this one). One read at a time.
pub fn refresh_year(year: i64) -> Res<usize> {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    struct Free;
    impl Drop for Free {
        fn drop(&mut self) {
            BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        // another read runs: its answer comes to the same cache
        return Ok(0);
    }
    let _free = Free;
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let Some((jy_now, jm_now, _)) = crate::datetime::to_jalali(t.wYear as i64, t.wMonth as i64, t.wDay as i64) else {
        return Err("no Jalali date for today".into());
    };
    let jy = if year == 0 { jy_now } else { year };
    // the official year (every month), then time.ir's month on top; either alone is still worth keeping
    let official = match crate::aiwall::http_get(&BAHESAB.replace("{year}", &jy.to_string())) {
        Ok((200, body)) => parse_bahesab(&String::from_utf8_lossy(&body), jy),
        _ => vec![],
    };
    let timeir = match crate::aiwall::http_get(URL) {
        Ok((200, body)) if jy == jy_now => parse(&String::from_utf8_lossy(&body)),
        _ => vec![],
    };
    // time.ir: only this month (the page lists it whole; a few events of other months may appear, never all)
    let timeir: Vec<Event> = timeir.into_iter().filter(|e| (e.jy, e.jm) == (jy, jm_now)).collect();
    if official.is_empty() && timeir.is_empty() {
        return Err("neither bahesab.ir nor time.ir gave occasions".into());
    }
    let months: Vec<i64> = if official.is_empty() { vec![jm_now] } else { (1..=12).collect() };
    let mut n = 0;
    for jm in months {
        let base: Vec<Event> = official.iter().filter(|e| e.jm == jm).cloned().collect();
        let extra: Vec<Event> = timeir.iter().filter(|e| e.jm == jm).cloned().collect();
        let all = merge(base, &extra);
        let mut all = keep_full(month(jy, jm).unwrap_or_default(), all, !official.is_empty());
        all.sort_by_key(|e| e.jd);
        n += all.len();
        let list: Vec<Value> = all.iter().map(|e| json!({"day": e.jd, "title": e.title, "holiday": e.holiday})).collect();
        let v = json!({"fetched": now_secs(), "source": "bahesab.ir + time.ir", "events": list});
        write_atomic(&cache_path(jy, jm), serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes())?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    // three days cut from bahesab.ir's 1405 page (2026-11-28)
    const BAHESAB_SAMPLE: &str = r#"<span class="M2">۱۵ آذر</span> - روز حسابدار <br><span class="M2">۱۶  آذر</span>   - روز دانشجو    - روز جهانی هواپیمایی<br><span class="M2 ho">۱۴ خرداد</span><span class="so"> - عید سعید غدیر خم «تعطیل»</span><span class="so"> - رحلت امام خمینی «تعطیل»</span><br>"#;

    #[test]
    fn the_official_year_comes_out_of_bahesab() {
        let e = parse_bahesab(BAHESAB_SAMPLE, 1405);
        let titles: Vec<&str> = e.iter().map(|x| x.title.as_str()).collect();
        assert_eq!(titles, ["روز حسابدار", "روز دانشجو", "روز جهانی هواپیمایی", "عید سعید غدیر خم", "رحلت امام خمینی"], "{e:?}");
        assert_eq!((e[1].jm, e[1].jd, e[1].holiday), (9, 16, false));
        assert!(e[3].holiday && e[3].jm == 3 && e[3].jd == 14);
    }

    #[test]
    fn time_ir_adds_only_what_is_new() {
        let ev = |t: &str, d: i64| Event { title: t.into(), holiday: false, jy: 1405, jm: 9, jd: d };
        let official = vec![ev("روز نیروی دریایی", 7), ev("روز دانشجو", 16)];
        let extra = vec![ev("سالروز عملیات مروارید و روز نیروی دریایی ارتش", 7), ev("روز جهانی ایدز", 10)];
        let m = merge(official, &extra);
        assert_eq!(m.len(), 3, "{m:?}");
        assert!(m.iter().any(|e| e.title == "روز جهانی ایدز"));
    }

    #[test]
    fn a_partial_read_keeps_the_full_month() {
        let ev = |t: &str, d: i64| Event { title: t.into(), holiday: false, jy: 1405, jm: 9, jd: d };
        let kept = vec![ev("روز نیروی دریایی", 7), ev("روز دانشجو", 16)];
        let m = keep_full(kept.clone(), vec![ev("روز جهانی ایدز", 10)], false);
        assert_eq!(m.len(), 3, "{m:?}");
        assert_eq!(keep_full(kept.clone(), vec![], true), kept);
        assert_eq!(keep_full(kept.clone(), kept.clone(), true), kept);
    }

    // two events cut from the real page (2026-11-28), quotes escaped as in the page data
    const SAMPLE: &str = r#"x{\"id\":96,\"title\":\"روز بسیج مستضعفان\",\"body\":\"\",\"reoccur\":true,\"base\":0,\"gregorian_year\":2026,\"gregorian_month\":11,\"gregorian_day\":26,\"jalali_year\":1405,\"jalali_month\":9,\"jalali_day\":5,\"hijri_year\":1448,\"is_holiday\":false,\"date_string\":\"۵ آذر\",\"media\":null,\"object_name\":\"event\"},{\"id\":97,\"title\":\"ولادت حضرت فاطمه‌ی زهرا\",\"body\":\"$1d\",\"jalali_year\":1405,\"jalali_month\":9,\"jalali_day\":9,\"is_holiday\":true,\"media\":{\"id\":335,\"title\":\"عکس\",\"object_name\":\"media\"},\"object_name\":\"event\"}"#;

    #[test]
    fn events_come_out_of_the_page_data() {
        let e = parse(SAMPLE);
        assert_eq!(e.len(), 2, "{e:?}");
        assert_eq!(e[0], Event { title: "روز بسیج مستضعفان".into(), holiday: false, jy: 1405, jm: 9, jd: 5 });
        assert!(e[1].holiday && e[1].jd == 9);
        // the JSON escape became a real zero-width non-joiner
        assert!(e[1].title.contains('\u{200c}'));
        // the media object's own "title" is not an event
        assert!(!e.iter().any(|x| x.title == "عکس"));
    }

    #[test]
    fn a_media_title_before_the_dates_is_not_an_event() {
        let page = r#"{\"id\":5,\"title\":\"روز آزمون\",\"media\":{\"id\":9,\"title\":\"عکس\",\"object_name\":\"media\"},\"jalali_year\":1405,\"jalali_month\":9,\"jalali_day\":3,\"is_holiday\":false,\"object_name\":\"event\"}"#;
        assert!(parse(page).iter().all(|e| e.title != "عکس"));
    }

    #[test]
    fn nothing_from_a_page_without_events() {
        assert!(parse("<html>no data</html>").is_empty());
    }
}
