//! How often each app is started from the bar (Start page, search, taskbar), kept in `launches.json` next to
//! bar.json: { "<app id>": [times, last start in Unix seconds] }. The Start page's Frequent row and the order inside
//! its groups come from it (Sajjad 2026-11-30: «اونایی که بیشتر استفاده میشن، بیان اول هر دسته»).
//! A start long ago counts less: each start's weight halves every 30 days, so Frequent follows what is used now.
use rtbcore::util;
use std::collections::HashMap;
use std::sync::Mutex;

/// (times started, last start in Unix seconds) per app id; read from the file at first use.
static DATA: Mutex<Option<HashMap<String, (u32, u64)>>> = Mutex::new(None);

/// Days in which a start's weight halves.
const HALF_LIFE_DAYS: f64 = 30.0;

fn path() -> std::path::PathBuf {
    util::data_dir().join("launches.json")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn read_file() -> HashMap<String, (u32, u64)> {
    let Some(v) = std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) else { return HashMap::new() };
    let Some(o) = v.as_object() else { return HashMap::new() };
    o.iter().filter_map(|(k, x)| Some((k.clone(), (x[0].as_u64()? as u32, x[1].as_u64().unwrap_or(0))))).collect()
}

fn with<T>(f: impl FnOnce(&mut HashMap<String, (u32, u64)>) -> T) -> Option<T> {
    let mut g = DATA.lock().ok()?;
    let d = g.get_or_insert_with(read_file);
    Some(f(d))
}

/// One more start of app `id` (an app id, or "path:<file>" for a pinned file); saved on a worker.
pub fn bump(id: &str) {
    if id.is_empty() {
        return;
    }
    let now = now_secs();
    let Some(json) = with(|d| {
        let e = d.entry(id.to_string()).or_insert((0, now));
        e.0 = e.0.saturating_add(1);
        e.1 = now;
        serde_json::to_string(&d.iter().map(|(k, v)| (k.clone(), serde_json::json!([v.0, v.1]))).collect::<serde_json::Map<_, _>>()).unwrap_or_default()
    }) else {
        return;
    };
    std::thread::spawn(move || {
        let _ = util::write_atomic(&path(), json.as_bytes());
    });
}

/// Counts set in memory only (screenshots and the self-test; nothing is written).
pub fn seed(v: &[(String, u32)]) {
    let now = now_secs();
    with(|d| {
        for (k, n) in v {
            d.insert(k.clone(), (*n, now));
        }
    });
}

/// Each app's weight now: its starts, each halved per 30 days since the last one (a quick model of "used lately").
pub fn rank(d: &HashMap<String, (u32, u64)>, now: u64) -> HashMap<String, f64> {
    d.iter()
        .filter(|(_, v)| v.0 > 0)
        .map(|(k, v)| {
            let days = now.saturating_sub(v.1) as f64 / 86400.0;
            (k.clone(), v.0 as f64 * 0.5f64.powf(days / HALF_LIFE_DAYS))
        })
        .collect()
}

/// The weights of every app started at least once.
pub fn scores() -> HashMap<String, f64> {
    let now = now_secs();
    with(|d| rank(d, now)).unwrap_or_default()
}

/// The `n` apps used most (of those `known` holds), most used first; apps scored alike: by id (a steady order).
pub fn top(scores: &HashMap<String, f64>, known: impl Fn(&str) -> bool, n: usize) -> Vec<String> {
    let mut v: Vec<(&String, f64)> = scores.iter().filter(|(k, _)| known(k)).map(|(k, s)| (k, *s)).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    v.into_iter().take(n).map(|(k, _)| k.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frequent_follows_use() {
        let now = 1_800_000_000u64;
        let day = 86400u64;
        let d: HashMap<String, (u32, u64)> = [("a".to_string(), (10, now - 90 * day)), ("b".to_string(), (4, now)), ("c".to_string(), (4, now - day)), ("z".to_string(), (0, now))].into_iter().collect();
        let r = rank(&d, now);
        // ten starts three months ago weigh 10/8 = 1.25: less than four starts today
        assert!((r["a"] - 1.25).abs() < 1e-9);
        assert!(r["b"] > r["c"] && r["c"] > r["a"]);
        assert!(!r.contains_key("z"));
        assert_eq!(top(&r, |_| true, 2), ["b", "c"]);
        // only apps that are still installed
        assert_eq!(top(&r, |k| k != "b", 5), ["c", "a"]);
    }
}
