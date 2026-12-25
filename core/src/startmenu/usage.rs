//! How often each app is started (menu, search, taskbar), kept in `launches.json`: { "<app id>": [times, last start in
//! Unix seconds] }. A start long ago counts less: each start's weight halves every 30 days.
use crate::util;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;

/// Days in which a start's weight halves.
const HALF_LIFE_DAYS: f64 = 30.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    data: HashMap<String, (u32, u64)>,
    /// the file is there and could not be read: it is not written over
    locked: bool,
}

fn path() -> PathBuf {
    util::data_dir().join("launches.json")
}

impl Usage {
    pub fn read() -> Usage {
        // bytes that are no text are a broken file, not a held one: counting goes on
        match std::fs::read(path()) {
            Ok(b) => match parse(&String::from_utf8_lossy(&b)) {
                Some(data) => Usage { data, locked: false },
                None => {
                    // broken: kept beside, and counted anew
                    let _ = std::fs::copy(path(), path().with_extension("json.broken"));
                    Usage::default()
                }
            },
            Err(e) => Usage { data: HashMap::new(), locked: e.kind() != std::io::ErrorKind::NotFound },
        }
    }

    /// One more start of this app.
    pub fn count(&mut self, id: &str, now: u64) {
        if id.is_empty() {
            return;
        }
        let e = self.data.entry(id.to_string()).or_insert((0, now));
        e.0 = e.0.saturating_add(1);
        e.1 = now;
    }

    pub fn save(&mut self) -> util::Res<()> {
        if self.locked {
            // what the file holds and what was counted since
            let old = Usage::read();
            if old.locked {
                return Err("launches.json cannot be read".into());
            }
            for (k, v) in old.data {
                let e = self.data.entry(k).or_insert((0, 0));
                *e = (e.0.saturating_add(v.0), e.1.max(v.1));
            }
            self.locked = false;
        }
        let v: Map<String, Value> = self.data.iter().map(|(k, v)| (k.clone(), json!([v.0, v.1]))).collect();
        util::write_atomic(&path(), Value::Object(v).to_string().as_bytes())
    }

    /// The app's weight now: its starts, halved for every 30 days since the last one.
    pub fn score(&self, id: &str, now: u64) -> f32 {
        self.data.get(id).map(|(n, last)| *n as f64 * 0.5f64.powf(now.saturating_sub(*last) as f64 / 86400.0 / HALF_LIFE_DAYS)).unwrap_or(0.0) as f32
    }

    /// The last start of every app.
    pub fn last(&self) -> impl Iterator<Item = (&str, u64)> {
        self.data.iter().filter(|(_, v)| v.0 > 0 && v.1 > 0).map(|(k, v)| (k.as_str(), v.1))
    }
}

fn parse(s: &str) -> Option<HashMap<String, (u32, u64)>> {
    let v: Value = serde_json::from_str(s).ok()?;
    Some(v.as_object()?.iter().filter_map(|(k, x)| Some((k.clone(), (x[0].as_u64()? as u32, x[1].as_u64().unwrap_or(0))))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_long_ago_weighs_less() {
        let now = 1_800_000_000u64;
        let day = 86400;
        let mut u = Usage { data: parse(&format!(r#"{{"a":[10,{}],"b":[3,{now}],"z":[0,{now}],"odd":"x"}}"#, now - 90 * day)).unwrap(), locked: false };
        // ten starts three months ago weigh 10/8 = 1.25: less than three starts today
        assert!((u.score("a", now) - 1.25).abs() < 1e-6);
        assert_eq!((u.score("b", now), u.score("z", now), u.score("new", now)), (3.0, 0.0, 0.0));
        u.count("a", now);
        u.count("", now);
        assert_eq!(u.score("a", now), 11.0);
        assert_eq!(u.last().count(), 2);
        assert_eq!(parse("[1]"), None);
    }
}
