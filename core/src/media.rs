//! Media playing now, from Windows' media sessions (GlobalSystemMediaTransportControlsSessionManager), with
//! play/pause/next/previous. Commands take `Mode`; tests and probes never send one.
use crate::settings::Mode;
use crate::util::Res;
use serde_json::{Value, json};
use windows::Media::Control::*;

#[derive(Clone, Debug, Default)]
pub struct Track {
    /// AUMID of the app playing (e.g. "Chrome", "Spotify.exe")
    pub app: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// "playing" | "paused" | "stopped" | "changing" | "closed" | "opened"
    pub status: String,
    pub position_s: f64,
    pub duration_s: f64,
    pub start_s: f64,
    pub can_play_pause: bool,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
    pub has_art: bool,
    /// Monotonic sample time (ms since UNIX_EPOCH) for extrapolating live position while playing.
    pub sampled_ms: i64,
}

impl Track {
    /// Current playback position in seconds, extrapolating elapsed time since `LastUpdatedTime` while playing.
    pub fn live_position_s(&self, now_ms: i64) -> f64 {
        if self.duration_s <= 0.0 {
            return 0.0;
        }
        let extra = if self.status == "playing" && self.sampled_ms > 0 && now_ms > self.sampled_ms {
            ((now_ms - self.sampled_ms) as f64 / 1000.0).min(30.0)
        } else {
            0.0
        };
        (self.position_s + extra).clamp(0.0, self.duration_s)
    }

    pub fn json(&self) -> Value {
        json!({
            "app": self.app, "title": self.title, "artist": self.artist, "album": self.album, "status": self.status,
            "position_s": self.position_s, "duration_s": self.duration_s, "can_play_pause": self.can_play_pause,
            "can_next": self.can_next, "can_previous": self.can_previous, "can_seek": self.can_seek, "has_art": self.has_art,
        })
    }
}

fn manager() -> Res<GlobalSystemMediaTransportControlsSessionManager> {
    GlobalSystemMediaTransportControlsSessionManager::RequestAsync().map_err(|e| e.message())?.get().map_err(|e| e.message())
}

fn read(s: &GlobalSystemMediaTransportControlsSession) -> Track {
    let mut t = Track { app: s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default(), ..Default::default() };
    if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|op| op.get()) {
        t.title = p.Title().map(|h| h.to_string()).unwrap_or_default();
        t.artist = p.Artist().map(|h| h.to_string()).unwrap_or_default();
        t.album = p.AlbumTitle().map(|h| h.to_string()).unwrap_or_default();
        t.has_art = p.Thumbnail().is_ok();
    }
    if let Ok(pi) = s.GetPlaybackInfo() {
        t.status = match pi.PlaybackStatus() {
            Ok(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing) => "playing",
            Ok(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused) => "paused",
            Ok(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Stopped) => "stopped",
            Ok(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Changing) => "changing",
            Ok(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Opened) => "opened",
            _ => "closed",
        }
        .into();
        if let Ok(c) = pi.Controls() {
            t.can_play_pause = c.IsPlayPauseToggleEnabled().unwrap_or(false);
            t.can_next = c.IsNextEnabled().unwrap_or(false);
            t.can_previous = c.IsPreviousEnabled().unwrap_or(false);
            t.can_seek = c.IsPlaybackPositionEnabled().unwrap_or(false);
        }
    }
    if let Ok(tl) = s.GetTimelineProperties() {
        // TimeSpan = 100 ns ticks
        let start = tl.StartTime().map(|d| d.Duration as f64 / 1e7).unwrap_or(0.0);
        let end = tl.EndTime().map(|d| d.Duration as f64 / 1e7).unwrap_or(0.0);
        let raw_pos = tl.Position().map(|d| d.Duration as f64 / 1e7).unwrap_or(0.0);
        t.start_s = start;
        t.duration_s = (end - start).max(0.0);
        t.position_s = (raw_pos - start).clamp(0.0, t.duration_s);
        // Convert WinRT DateTime (100ns ticks since 1601-01-01) to UNIX ms when valid, else now.
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let lu_ms = tl
            .LastUpdatedTime()
            .ok()
            .map(|dt| (dt.UniversalTime / 10_000) - 11_644_473_600_000i64)
            .filter(|&ms| (now_ms - ms).abs() < 3_600_000)
            .unwrap_or(now_ms);
        t.sampled_ms = lu_ms;
    }
    t
}

fn find_session(m: &GlobalSystemMediaTransportControlsSessionManager, app: Option<&str>) -> Res<GlobalSystemMediaTransportControlsSession> {
    if let Some(a) = app.filter(|s| !s.is_empty()) {
        if let Ok(list) = m.GetSessions() {
            for s in list {
                if s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default().eq_ignore_ascii_case(a) {
                    return Ok(s);
                }
            }
        }
    }
    m.GetCurrentSession().map_err(|_| "nothing is playing".to_string())
}

/// The current session (the one Windows shows in its own media flyout), if any.
pub fn current() -> Res<Option<Track>> {
    let m = manager()?;
    Ok(m.GetCurrentSession().ok().map(|s| read(&s)))
}

/// Every media session.
pub fn all() -> Res<Vec<Track>> {
    let m = manager()?;
    let list = m.GetSessions().map_err(|e| e.message())?;
    Ok(list.into_iter().map(|s| read(&s)).collect())
}

/// play_pause | play | pause | next | previous on the current session.
pub fn command(what: &str, mode: Mode) -> Res<Value> {
    command_for(None, what, mode)
}

/// play_pause | play | pause | next | previous on a specific app session (or current if `app` is None).
pub fn command_for(app: Option<&str>, what: &str, mode: Mode) -> Res<Value> {
    if !["play_pause", "play", "pause", "next", "previous"].contains(&what) {
        return Err("unknown media command".into());
    }
    let m = manager()?;
    let s = find_session(&m, app)?;
    let t = read(&s);
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("{what} on {} ({})", t.app, t.title)}));
    }
    let op = match what {
        "play_pause" => s.TryTogglePlayPauseAsync(),
        "play" => s.TryPlayAsync(),
        "pause" => s.TryPauseAsync(),
        "next" => s.TrySkipNextAsync(),
        _ => s.TrySkipPreviousAsync(),
    }
    .map_err(|e| e.message())?;
    let ok = op.get().map_err(|e| e.message())?;
    Ok(json!({"sent": what, "accepted": ok}))
}

/// Seek playback position (seconds from track start) on the specified app session (or current).
pub fn seek(app: Option<&str>, pos_s: f64, mode: Mode) -> Res<Value> {
    let m = manager()?;
    let s = find_session(&m, app)?;
    let t = read(&s);
    let clamped = pos_s.clamp(0.0, t.duration_s.max(0.0));
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("seek {} to {:.1}s", t.title, clamped)}));
    }
    let ticks = ((t.start_s + clamped) * 1e7).round() as i64;
    let ok = s.TryChangePlaybackPositionAsync(ticks).map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    Ok(json!({"seek_s": clamped, "accepted": ok}))
}

/// Album art of the current session as encoded bytes (usually PNG/JPEG), for the bar to decode.
pub fn art() -> Res<Vec<u8>> {
    art_for(None)
}

/// Album art of a specific app session (or current if `app` is None).
pub fn art_for(app: Option<&str>) -> Res<Vec<u8>> {
    use windows::Storage::Streams::*;
    let m = manager()?;
    let s = find_session(&m, app)?;
    let p = s.TryGetMediaPropertiesAsync().map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    let r = p.Thumbnail().map_err(|_| "no art".to_string())?;
    let st = r.OpenReadAsync().map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    let n = st.Size().map_err(|e| e.message())? as u32;
    if n == 0 || n > 16 * 1024 * 1024 {
        return Err("invalid art size".into());
    }
    let reader = DataReader::CreateDataReader(&st).map_err(|e| e.message())?;
    reader.LoadAsync(n).map_err(|e| e.message())?.get().map_err(|e| e.message())?;
    let mut buf = vec![0u8; n as usize];
    reader.ReadBytes(&mut buf).map_err(|e| e.message())?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_position_extrapolates_and_clamps() {
        let tr = Track { status: "playing".into(), position_s: 10.0, duration_s: 60.0, sampled_ms: 100_000, ..Default::default() };
        assert!((tr.live_position_s(105_000) - 15.0).abs() < 1e-6);
        assert!((tr.live_position_s(200_000) - 40.0).abs() < 1e-6); // capped at +30s
        let paused = Track { status: "paused".into(), ..tr };
        assert!((paused.live_position_s(105_000) - 10.0).abs() < 1e-6);
    }
}
