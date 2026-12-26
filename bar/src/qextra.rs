//! Quick Settings extra UI controls (G7): power mode segmented pill, enhanced media card (cover art, live
//! seekable timeline, multi-player switcher), and native Windows VPN subpage.
use crate::gfx::*;
use crate::model::*;
use crate::theme::Theme;
use crate::ui::{Hit, IconCache, g};
use rtbcore::media::Track;

/// Height of the power mode selector row when shown in Quick Settings.
pub const POWER_ROW_H: f32 = 34.0;

/// Key identifying the currently displayed track's album art.
pub fn media_art_key(tr: &Track) -> String {
    format!("{}|{}|{}", tr.app, tr.title, tr.artist)
}

/// Active media session for the Quick Settings media card, choosing from `media_all` by `m.media_idx` with fallback.
pub fn active_media(m: &Model) -> Option<Track> {
    let valid: Vec<&Track> = m.status.media_all.iter().filter(|t| !t.title.is_empty()).collect();
    if !valid.is_empty() {
        let idx = m.media_idx % valid.len();
        return Some(valid[idx].clone());
    }
    m.status.media.clone().filter(|t| !t.title.is_empty())
}

/// Number of active media sessions with titles.
pub fn media_session_count(m: &Model) -> usize {
    m.status.media_all.iter().filter(|t| !t.title.is_empty()).count()
}

/// Short readable player name from an SMTC `SourceAppUserModelId`.
pub fn short_player_name(app: &str) -> String {
    let raw = app.split('!').next().unwrap_or(app);
    let fname = std::path::Path::new(raw).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| raw.to_string());
    let no_exe = if fname.to_lowercase().ends_with(".exe") { &fname[..fname.len() - 4] } else { &fname };
    let last = no_exe.rsplit('.').next().unwrap_or(no_exe);
    let clean = last.split('_').next().unwrap_or(last);
    if clean.is_empty() { "Player".into() } else { clean.to_string() }
}

/// Extra height contributed by Quick Settings additions (power mode row).
pub fn power_mode_height(m: &Model, s: f32) -> f32 {
    if m.status.quick.power_mode.is_some() { (POWER_ROW_H + 6.0) * s } else { 0.0 }
}

/// Draw the 3-way Power Mode segmented selector (`Efficiency`/`Balanced`/`Performance`, or ASUS `Silent`/`Performance`/`Turbo`) with gliding accent pill.
#[allow(clippy::too_many_arguments)]
pub fn draw_power_mode_row(cv: &Canvas, t: &Theme, m: &mut Model, ix: f32, iw: f32, y: f32, hits: &mut Vec<(R, Hit)>, s: f32) -> f32 {
    let Some(cur) = m.status.quick.power_mode else { return y };
    let r = R::new(ix, y, iw, (POWER_ROW_H * s).round());
    cv.fill_round(r, 10.0 * s, t.tile);
    cv.stroke_round(r, 10.0 * s, t.tile_border, 1.0);
    let pad = 3.0 * s;
    let sw = (r.w - 2.0 * pad) / 3.0;
    let sh = r.h - 2.0 * pad;
    let chosen = (cur as usize).min(2);
    let glide = m.fx.get("qpm_sel", chosen as f32, 0.16);
    let pill = R::new(r.x + pad + glide * sw, r.y + pad, sw, sh);
    cv.fill_round(pill, 7.0 * s, t.accent);
    let labels = if m.status.quick.power_asus { ["Silent", "Performance", "Turbo"] } else { ["Efficiency", "Balanced", "Performance"] };
    for (i, label) in labels.iter().enumerate() {
        let cr = R::new(r.x + pad + i as f32 * sw, r.y + pad, sw, sh);
        let hh = Hit::QPowerMode(i as u8);
        if i != chosen && (m.hover == Some(hh) || m.pressed == Some(hh)) {
            cv.fill_round(cr, 7.0 * s, t.hover);
        }
        let active_k = m.fx.get(&format!("qpm_t:{i}"), if i == chosen { 1.0 } else { 0.0 }, 0.16);
        cv.text(label, cr, 11.5 * s, if i == chosen { 600 } else { 500 }, Align::Center, t.text2.mix(t.on_accent, active_k));
        hits.push((cr, hh));
    }
    y + (POWER_ROW_H + 6.0) * s
}

/// Height of the enhanced media card (including optional player switcher bar when >1 sessions exist).
pub fn media_card_height(m: &Model, s: f32) -> f32 {
    if active_media(m).is_none() {
        return 0.0;
    }
    if media_session_count(m) > 1 { 104.0 * s } else { 82.0 * s }
}

/// Draw the media card: real cover art, player switcher (when >1 players), interactive seek bar, play/pause/prev/next.
/// Returns `(new_y, seek_bar_rect)`.
#[allow(clippy::too_many_arguments)]
pub fn draw_media_card(cv: &Canvas, t: &Theme, m: &mut Model, icons: &mut IconCache, ix: f32, iw: f32, y: f32, hits: &mut Vec<(R, Hit)>, s: f32) -> (f32, R) {
    let Some(tr) = active_media(m) else { return (y, R::default()) };
    let n_sess = media_session_count(m);
    let multi = n_sess > 1;
    let card_h = if multi { 92.0 * s } else { 72.0 * s };
    let r = R::new(ix, y + 4.0 * s, iw, card_h);
    cv.fill_round(r, 14.0 * s, t.tile);
    cv.stroke_round(r, 14.0 * s, t.tile_border, 1.0);

    let mut content_y = r.y;
    if multi {
        let idx = m.media_idx % n_sess;
        let hdr = R::new(r.x + 10.0 * s, r.y + 4.0 * s, r.w - 20.0 * s, 20.0 * s);
        let pname = short_player_name(&tr.app);
        cv.text(&format!("{pname}  ({}/{})", idx + 1, n_sess), R::new(hdr.x, hdr.y, hdr.w - 50.0 * s, hdr.h), 10.5 * s, 600, Align::Left, t.text2);
        let prev_p = R::new(hdr.r() - 44.0 * s, hdr.y, 20.0 * s, hdr.h);
        let next_p = R::new(hdr.r() - 20.0 * s, hdr.y, 20.0 * s, hdr.h);
        for (br, hh, gl) in [(prev_p, Hit::QMediaSwitch(-1), 0xE76Bu32), (next_p, Hit::QMediaSwitch(1), g::CHEVRON_RIGHT)] {
            if m.hover == Some(hh) {
                cv.fill_round(br, 6.0 * s, t.hover);
            }
            cv.glyph(gl, br, 9.5 * s, t.text2);
            hits.push((br, hh));
        }
        content_y += 20.0 * s;
    }

    // Cover art (decoded on status worker), falling back to app icon or music glyph.
    let art = R::new(r.x + 10.0 * s, content_y + 10.0 * s, 50.0 * s, 50.0 * s);
    cv.fill_round(art, 10.0 * s, t.accent_soft);
    let art_key = media_art_key(&tr);
    let mut drew_art = false;
    if let Some((k, img)) = m.status.media_art.iter().find(|(k, _)| k == &art_key) {
        let ck = format!("mediaart:{k}");
        if !icons.0.contains_key(&ck) {
            // the covers of tracks that no longer play go
            let keep: Vec<String> = m.status.media_art.iter().map(|x| format!("mediaart:{}", x.0)).collect();
            icons.0.retain(|ek, _| !ek.starts_with("mediaart:") || keep.contains(ek));
            let b = cv.make_bitmap(img.w, img.h, &img.px);
            icons.0.insert(ck.clone(), b);
        }
        if let Some(Some(b)) = icons.0.get(&ck) {
            if cv.clip_round(art, 10.0 * s) {
                cv.bitmap(b, art, 1.0);
                cv.pop_layer();
                drew_art = true;
            }
        }
    }
    if !drew_art {
        let app_icon = (!tr.app.is_empty())
            .then(|| m.apps.iter().find(|a| a.id == tr.app || a.path.to_lowercase().ends_with(&tr.app.to_lowercase())).map(|a| format!("app:{}", a.id)))
            .flatten();
        if let Some(b) = app_icon.and_then(|k| icons.get(cv, m, &k, (32.0 * s) as u32)) {
            cv.bitmap(&b, R::new(art.cx() - 16.0 * s, art.cy() - 16.0 * s, 32.0 * s, 32.0 * s), 1.0);
        } else {
            cv.glyph(0xE8D6, art, 18.0 * s, t.accent);
        }
    }

    let text_w = r.w - 190.0 * s;
    cv.text_mixed(&tr.title, R::new(art.r() + 12.0 * s, content_y + 12.0 * s, text_w, 20.0 * s), 13.0 * s, 600, Align::Left, t.text);
    cv.text_mixed(&tr.artist, R::new(art.r() + 12.0 * s, content_y + 32.0 * s, text_w, 17.0 * s), 11.5 * s, 400, Align::Left, t.text2);

    // Interactive seek bar with live position extrapolation while playing
    let mut seek_r = R::default();
    if tr.duration_s > 0.0 {
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let pos = tr.live_position_s(now_ms);
        let frac = (pos / tr.duration_s).clamp(0.0, 1.0) as f32;
        let pr = R::new(art.r() + 12.0 * s, content_y + 54.0 * s, text_w, 4.0 * s);
        let shv = m.fx.get("qmd_seek", if m.hover == Some(Hit::QMediaSeek) || m.pressed == Some(Hit::QMediaSeek) { 1.0 } else { 0.0 }, 0.12);
        cv.fill_round(pr, 2.0 * s, t.track);
        cv.fill_round(R::new(pr.x, pr.y, pr.w * frac, pr.h), 2.0 * s, t.accent);
        if shv > 0.01 {
            cv.circle(pr.x + pr.w * frac, pr.cy(), (4.5 + 1.5 * shv) * s, t.accent, true, 0.0);
        }
        hits.push((R::new(pr.x - 4.0 * s, pr.y - 7.0 * s, pr.w + 8.0 * s, 18.0 * s), Hit::QMediaSeek));
        seek_r = pr;
    }

    let playing = tr.status == "playing";
    let btn_cy = content_y + 35.0 * s;
    for (i, gl) in [g::PREV, if playing { g::PAUSE } else { g::PLAY }, g::NEXT].iter().enumerate() {
        let br = R::new(r.r() - 118.0 * s + i as f32 * 36.0 * s, btn_cy - 16.0 * s, 32.0 * s, 32.0 * s);
        let hk = m.fx.get(&format!("qmd:{i}"), if m.hover == Some(Hit::QMedia(i)) || m.pressed == Some(Hit::QMedia(i)) { 1.0 } else { 0.0 }, 0.12);
        if i == 1 {
            cv.circle(br.cx(), br.cy(), (16.0 + 1.5 * hk) * s, t.accent, true, 0.0);
        } else if hk > 0.001 {
            cv.circle(br.cx(), br.cy(), 16.0 * s, t.hover.a(t.hover.3 * hk), true, 0.0);
        }
        cv.glyph(*gl, br, 12.0 * s, if i == 1 { t.on_accent } else { t.text });
        hits.push((br, Hit::QMedia(i)));
    }
    (y + media_card_height(m, s), seek_r)
}

/// Draw the native Windows VPN profiles subpage (`QPage::Vpn`).
#[allow(clippy::too_many_arguments)]
pub fn draw_ras_vpn_page(cv: &Canvas, t: &Theme, m: &Model, ix: f32, iw: f32, y: &mut f32, hits: &mut Vec<(R, Hit)>, s: f32) {
    let list = &m.status.ras_vpns;
    if list.is_empty() {
        cv.text("No Windows VPN profiles", R::new(ix + 10.0 * s, *y, iw, 44.0 * s), 13.0 * s, 400, Align::Left, t.text3);
        *y += 44.0 * s;
        return;
    }
    let row = 52.0 * s;
    for (i, p) in list.iter().enumerate() {
        let r = R::new(ix, *y, iw, row - 6.0 * s);
        if p.connected {
            cv.fill_round(r, 10.0 * s, t.tile);
            cv.stroke_round(r, 10.0 * s, t.tile_border, 1.0);
        } else if m.hover == Some(Hit::QRow(i)) {
            cv.fill_round(r, 10.0 * s, t.hover);
        }
        cv.glyph(g::VPN, R::new(r.x + 10.0 * s, r.y, 24.0 * s, r.h), 15.0 * s, if p.connected { t.accent } else { t.text });
        cv.text_mixed(&p.name, R::new(r.x + 42.0 * s, r.y + 6.0 * s, r.w - 150.0 * s, 20.0 * s), 13.0 * s, 600, Align::Left, t.text);
        let busy = m.qbusy.as_deref() == Some(p.name.as_str());
        let sub = if busy {
            if p.connected { "Disconnecting…" } else { "Connecting…" }
        } else if p.connected {
            "Connected"
        } else {
            "Disconnected"
        };
        cv.text(sub, R::new(r.x + 42.0 * s, r.y + 24.0 * s, r.w - 150.0 * s, 16.0 * s), 11.0 * s, 400, Align::Left, if p.connected { t.accent } else { t.text2 });
        let bw = 96.0 * s;
        let br = R::new(r.r() - 8.0 * s - bw, r.cy() - 14.0 * s, bw, 28.0 * s);
        let bh = Hit::QBtn(i, if p.connected { 0 } else { 1 });
        let hov = m.hover == Some(bh) || m.pressed == Some(bh);
        if p.connected {
            cv.fill_round(br, 8.0 * s, if hov { t.hover } else { t.tile });
            cv.stroke_round(br, 8.0 * s, t.tile_border, 1.0);
            cv.text("Disconnect", br, 12.0 * s, 500, Align::Center, t.text);
        } else {
            cv.fill_round(br, 8.0 * s, if hov { t.accent.mix(C::hex(0xFFFFFF), 0.12) } else { t.accent });
            cv.text("Connect", br, 12.0 * s, 600, Align::Center, t.on_accent);
        }
        hits.push((br, bh));
        hits.push((r, Hit::QRow(i)));
        *y += row;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_selection_and_player_name() {
        let mut m = Model::new(Config::default());
        assert!(active_media(&m).is_none());
        m.status.media_all = vec![
            Track { app: "Spotify.exe".into(), title: "Song A".into(), ..Default::default() },
            Track { app: "Chrome".into(), title: "Video B".into(), ..Default::default() },
        ];
        m.media_idx = 0;
        assert_eq!(active_media(&m).unwrap().title, "Song A");
        m.media_idx = 1;
        assert_eq!(active_media(&m).unwrap().title, "Video B");
        m.media_idx = 2; // wraps cleanly
        assert_eq!(active_media(&m).unwrap().title, "Song A");
        assert_eq!(short_player_name("Spotify.exe"), "Spotify");
        assert_eq!(short_player_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!App"), "ZuneMusic");
    }
}
