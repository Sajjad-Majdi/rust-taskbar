//! The calendar page (a click on the clock; Sajjad 2026-11-28: the full dates and the day's occasions, like the
//! Persian calendar apps). Top: the chosen day in the three calendars. Then the Jalali month as a grid (Saturday on
//! the right, Fridays and holidays red, each day with its Gregorian number), then that day's occasions: time.ir's
//! list when its month is cached, else the built-in table.
use crate::gfx::*;
use crate::model::Model;
use crate::theme::Theme;
use crate::ui::{Hit, float_glass, g};
use rtbcore::calendar as cal;
use rtbcore::datetime;

pub const CAL_W: f32 = 376.0;

/// Today, as (Gregorian y, m, d).
pub fn today() -> (i64, i64, i64) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (t.wYear as i64, t.wMonth as i64, t.wDay as i64)
}

/// Today in the Jalali calendar.
pub fn today_jalali() -> (i64, i64, i64) {
    let (gy, gm, gd) = today();
    datetime::to_jalali(gy, gm, gd).unwrap_or((1405, 1, 1))
}

fn fa(n: i64) -> String {
    cal::fa_digits(&n.to_string())
}

/// The occasions of a Jalali day: (text, holiday). time.ir's when its month is cached, else the built-in table.
pub fn day_occasions(m: &Model, jy: i64, jm: i64, jd: i64) -> Vec<(String, bool)> {
    if let Some(list) = m.cal_events.get(&(jy, jm)) {
        return list.iter().filter(|e| e.jd == jd).map(|e| (e.title.clone(), e.holiday)).collect();
    }
    let Some((gy, gm, gd)) = datetime::from_jalali(jy, jm, jd) else { return vec![] };
    cal::occasions(gy, gm, gd).into_iter().map(|o| (o.text.to_string(), o.holiday)).collect()
}

/// Draw the page above (or under, when the status area is at the top) `anchor`, the clock.
pub fn draw_calendar(cv: &Canvas, t: &Theme, m: &Model, anchor: R, w: f32, h: f32, s: f32, hover: Option<Hit>) -> (R, Vec<(R, Hit)>) {
    let pad = 18.0 * s;
    let pw = (CAL_W * s).round();
    let iw = pw - 2.0 * pad;
    let (jy, jm) = m.cal_month;
    let (sy, sm, sd) = m.cal_sel;
    let today = today_jalali();
    let mut occ = day_occasions(m, sy, sm, sd);
    occ.truncate(6);
    // sizes first: the header, the month, the grid, the occasions, the footer
    let head_h = 86.0 * s;
    let month_h = 40.0 * s;
    let wk_h = 24.0 * s;
    let cell_h = 44.0 * s;
    let first = cal::month_start_weekday(jy, jm);
    let days = cal::month_days(jy, jm);
    let rows = ((first as i64 + days + 6) / 7) as f32;
    let occ_line = 22.0 * s;
    let occ_h = if occ.is_empty() { 0.0 } else { 14.0 * s + occ.iter().map(|(o, _)| if cv.measure(o, 12.5 * s, 400) > iw - 18.0 * s { 2.0 } else { 1.0 }).sum::<f32>() * occ_line };
    let foot_h = 44.0 * s;
    let ph = (pad + head_h + 10.0 * s + month_h + wk_h + rows * cell_h + 8.0 * s + occ_h + foot_h).round();
    let (px, py) = crate::ui::pop_place(anchor, pw, ph, w, h, 12.0 * s, m.pop_edge, true, s);
    let (px, py) = crate::ui::to_wall(px, py, pw, ph, m.pop_isl, w, h, m.pop_edge, s);
    let py = py.clamp(8.0 * s, (h - ph - 8.0 * s).max(8.0 * s)).round();
    let panel = R::new(px, py, pw, ph);
    float_glass(cv, t, panel, 20.0 * s, s, None, m.cfg.blur);
    let mut hits = vec![];
    let ix = panel.x + pad;
    let hov = |hh: Hit| hover == Some(hh);

    // 1. the chosen day in the three calendars: the day number big on the left, the dates right-aligned
    let mut y = panel.y + pad;
    let (gy, gm, gd) = datetime::from_jalali(sy, sm, sd).unwrap_or((2026, 1, 1));
    let wd = datetime::weekday(gy, gm, gd);
    let is_holiday = wd == 4 || occ.iter().any(|(_, h)| *h);
    cv.text_font(&fa(sd), R::new(ix, y, 84.0 * s, head_h - 8.0 * s), Font::Fa, 46.0 * s, 600, Align::Left, if is_holiday { t.danger } else { t.accent }, false);
    let tx = ix + 90.0 * s;
    let tw = panel.r() - pad - tx;
    let jal = format!("{} {} {} {}", cal::WEEKDAYS_FA[wd], fa(sd), cal::JALALI_MONTHS[(sm - 1) as usize], fa(sy));
    cv.text_mixed(&jal, R::new(tx, y + 4.0 * s, tw, 24.0 * s), 16.0 * s, 600, Align::Right, t.text);
    let en_wd = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][wd];
    let en_m = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"][(gm - 1) as usize];
    cv.text(&format!("{en_wd}, {en_m} {gd}, {gy}"), R::new(tx, y + 34.0 * s, tw, 18.0 * s), 12.5 * s, 400, Align::Right, t.text2);
    let (hy, hm, hd) = cal::hijri(gy, gm, gd);
    let hij = format!("\u{200f}{} {} {}", fa(hd), cal::HIJRI_MONTHS[((hm - 1).clamp(0, 11)) as usize], fa(hy));
    cv.text_mixed(&hij, R::new(tx, y + 58.0 * s, tw, 18.0 * s), 12.5 * s, 400, Align::Right, t.text2);
    y += head_h;
    cv.line(ix, y + 4.0 * s, panel.r() - pad, y + 4.0 * s, t.line, 1.0);
    y += 10.0 * s;

    // 2. the month: the name in the middle; the right arrow goes back in time (the grid runs right to left)
    let title = format!("{} {}", cal::JALALI_MONTHS[(jm - 1) as usize], fa(jy));
    cv.text_mixed(&title, R::new(ix + 40.0 * s, y, iw - 80.0 * s, month_h), 15.0 * s, 600, Align::Center, t.text);
    let next_r = R::new(ix, y + 4.0 * s, 32.0 * s, month_h - 8.0 * s);
    let prev_r = R::new(panel.r() - pad - 32.0 * s, y + 4.0 * s, 32.0 * s, month_h - 8.0 * s);
    for (r, hh, glyph) in [(next_r, Hit::CalNext, 0xE76Bu32), (prev_r, Hit::CalPrev, g::CHEVRON_RIGHT)] {
        if hov(hh) {
            cv.fill_round(r, 10.0 * s, t.hover);
        }
        cv.glyph(glyph, r, 12.0 * s, t.text2);
        hits.push((r, hh));
    }
    y += month_h;

    // 3. the grid: Saturday at the right, Friday at the left (red)
    let cw = iw / 7.0;
    let col_x = |c: usize| panel.r() - pad - (c as f32 + 1.0) * cw;
    for (c, d) in cal::WEEKDAYS_SHORT_SAT_FA.iter().enumerate() {
        cv.text_mixed(d, R::new(col_x(c), y, cw, wk_h), 12.0 * s, 600, Align::Center, if c == 6 { t.danger } else { t.text3 });
    }
    y += wk_h;
    for d in 1..=days {
        let k = first as i64 + d - 1;
        let (row, col) = ((k / 7) as f32, (k % 7) as usize);
        let r = R::new(col_x(col), y + row * cell_h, cw, cell_h);
        let hh = Hit::CalDay(d as u8);
        let is_today = (jy, jm, d) == today;
        let is_sel = (jy, jm, d) == (sy, sm, sd);
        let dayocc = day_occasions(m, jy, jm, d);
        let red = col == 6 || dayocc.iter().any(|(_, hol)| *hol);
        let dot = R::new(r.cx() - 18.0 * s, r.y + 3.0 * s, 36.0 * s, 36.0 * s);
        if is_today {
            cv.fill_round(dot, 18.0 * s, t.accent);
        } else if is_sel {
            cv.stroke_round(dot, 18.0 * s, t.accent, 1.5 * s);
        } else if hov(hh) {
            cv.fill_round(dot, 18.0 * s, t.hover);
        }
        let (fg, fg2) = if is_today { (t.on_accent, t.on_accent.a(0.8)) } else if red { (t.danger, t.danger.a(0.7)) } else { (t.text, t.text3) };
        cv.text_font(&fa(d), R::new(r.x, r.y + 5.0 * s, r.w, 20.0 * s), Font::Fa, 14.0 * s, if is_today { 700 } else { 500 }, Align::Center, fg, false);
        if let Some((_, _, gday)) = datetime::from_jalali(jy, jm, d) {
            cv.text(&gday.to_string(), R::new(r.x, r.y + 24.0 * s, r.w, 12.0 * s), 9.5 * s, 400, Align::Center, fg2);
        }
        if !dayocc.is_empty() && !is_today {
            cv.circle(r.cx(), r.y + 41.0 * s, 1.8 * s, if red { t.danger } else { t.accent }, true, 0.0);
        }
        hits.push((r, hh));
    }
    y += rows * cell_h + 8.0 * s;

    // 4. the chosen day's occasions (holidays red)
    if !occ.is_empty() {
        cv.line(ix, y, panel.r() - pad, y, t.line, 1.0);
        y += 10.0 * s;
        for (o, hol) in &occ {
            let two = cv.measure(o, 12.5 * s, 400) > iw - 18.0 * s;
            let lh = if two { 2.0 * occ_line } else { occ_line };
            let c = if *hol { t.danger } else { t.text };
            cv.circle(panel.r() - pad - 3.0 * s, y + occ_line / 2.0, 2.2 * s, if *hol { t.danger } else { t.accent }, true, 0.0);
            cv.text_wrap_at(o, R::new(ix, y + 2.0 * s, iw - 14.0 * s, lh), 12.5 * s, 400, c, if two { 2 } else { 1 }, Align::Right);
            y += lh;
        }
    }

    // 5. the footer: back to today, Windows' notifications, the date settings
    let fy = panel.b() - foot_h + 6.0 * s;
    cv.line(ix, fy - 4.0 * s, panel.r() - pad, fy - 4.0 * s, t.line, 1.0);
    let mut fx = ix;
    let not_today = (jy, jm) != (today.0, today.1) || (sy, sm, sd) != today;
    let links: Vec<(&str, Hit)> = if not_today { vec![("Today", Hit::CalToday), ("Date and time", Hit::CalLink(1))] } else { vec![("Date and time", Hit::CalLink(1))] };
    for (label, hh) in links {
        let lw = cv.measure(label, 12.5 * s, 500) + 20.0 * s;
        let r = R::new(fx, fy + 2.0 * s, lw, 30.0 * s);
        if hov(hh) {
            cv.fill_round(r, 9.0 * s, t.hover);
        }
        cv.text(label, r, 12.5 * s, 500, Align::Center, if hh == Hit::CalToday { t.accent } else { t.text2 });
        hits.push((r, hh));
        fx += lw + 4.0 * s;
    }
    // the bell: Windows' own notification centre, with the number of unread ones
    let mut bx = panel.r() - pad - 30.0 * s;
    {
        let br = R::new(bx, fy + 2.0 * s, 30.0 * s, 30.0 * s);
        if hov(Hit::CalLink(0)) {
            cv.fill_round(br, 9.0 * s, t.hover);
        }
        cv.glyph(crate::signs::BELL, br, 14.0 * s, t.text2);
        let n = m.status.unread.unwrap_or(0);
        if n > 0 {
            crate::signs::count(cv, t, &m.cfg.more.num(n), br.r() - 5.0 * s, br.y + 7.0 * s, 1.0, s * 0.9);
        }
        hits.push((br, Hit::CalLink(0)));
        bx -= 36.0 * s;
    }
    if let Some(dnd) = m.status.dnd {
        let dr = R::new(bx, fy + 2.0 * s, 30.0 * s, 30.0 * s);
        if dnd {
            cv.fill_round(dr, 9.0 * s, t.accent_soft);
        } else if hov(Hit::CalDnd) {
            cv.fill_round(dr, 9.0 * s, t.hover);
        }
        cv.glyph(0xE708, dr, 13.0 * s, if dnd { t.accent } else { t.text2 });
        hits.push((dr, Hit::CalDnd));
    }
    (panel, hits)
}

/// The month `d` months away from (jy, jm).
pub fn add_months(jy: i64, jm: i64, d: i64) -> (i64, i64) {
    let k = jy * 12 + (jm - 1) + d;
    (k.div_euclid(12), k.rem_euclid(12) + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn months_roll_over_the_year() {
        assert_eq!(add_months(1405, 12, 1), (1406, 1));
        assert_eq!(add_months(1405, 1, -1), (1404, 12));
        assert_eq!(add_months(1405, 9, 0), (1405, 9));
    }
}
