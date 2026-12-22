//! Clock text for the bar: 12-hour time, the Persian (Solar Hijri / Jalali) date and the Gregorian date.
//! Jalali conversion: the jalaali-js algorithm (exact for years -61..3177), in integers.
use crate::util::to_persian_digits;

pub const FA_MONTHS: [&str; 12] = ["فروردین", "اردیبهشت", "خرداد", "تیر", "مرداد", "شهریور", "مهر", "آبان", "آذر", "دی", "بهمن", "اسفند"];
pub const EN_MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/// Monday first (index = JDN % 7)
pub const FA_WEEKDAYS: [&str; 7] = ["دوشنبه", "سه\u{200c}شنبه", "چهارشنبه", "پنجشنبه", "جمعه", "شنبه", "یکشنبه"];
pub const EN_WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

const BREAKS: [i64; 20] = [-61, 9, 38, 199, 426, 686, 756, 818, 1111, 1181, 1210, 1635, 2060, 2097, 2192, 2262, 2324, 2394, 2456, 3178];

fn div(a: i64, b: i64) -> i64 {
    a / b
}
fn md(a: i64, b: i64) -> i64 {
    a % b
}

struct Cal {
    leap: i64,
    gy: i64,
    march: i64,
}

fn jal_cal(jy: i64) -> Option<Cal> {
    let gy = jy + 621;
    let mut leap_j = -14;
    let mut jp = BREAKS[0];
    if jy < jp || jy >= BREAKS[BREAKS.len() - 1] {
        return None;
    }
    let mut jump = 0;
    for &jm in &BREAKS[1..] {
        jump = jm - jp;
        if jy < jm {
            break;
        }
        leap_j += div(jump, 33) * 8 + div(md(jump, 33), 4);
        jp = jm;
    }
    let mut n = jy - jp;
    leap_j += div(n, 33) * 8 + div(md(n, 33) + 3, 4);
    if md(jump, 33) == 4 && jump - n == 4 {
        leap_j += 1;
    }
    let leap_g = div(gy, 4) - div((div(gy, 100) + 1) * 3, 4) - 150;
    let march = 20 + leap_j - leap_g;
    if jump - n < 6 {
        n = n - jump + div(jump + 4, 33) * 33;
    }
    let mut leap = md(md(n + 1, 33) - 1, 4);
    if leap == -1 {
        leap = 4;
    }
    Some(Cal { leap, gy, march })
}

/// Gregorian date -> Julian Day Number.
pub fn g2d(gy: i64, gm: i64, gd: i64) -> i64 {
    let d = div((gy + div(gm - 8, 6) + 100100) * 1461, 4) + div(153 * md(gm + 9, 12) + 2, 5) + gd - 34840408;
    d - div(div(gy + 100100 + div(gm - 8, 6), 100) * 3, 4) + 752
}

/// Julian Day Number -> Gregorian date.
pub fn d2g(jdn: i64) -> (i64, i64, i64) {
    let mut j = 4 * jdn + 139361631;
    j += div(div(4 * jdn + 183187720, 146097) * 3, 4) * 4 - 3908;
    let i = div(md(j, 1461), 4) * 5 + 308;
    let gd = div(md(i, 153), 5) + 1;
    let gm = md(div(i, 153), 12) + 1;
    let gy = div(j, 1461) - 100100 + div(8 - gm, 6);
    (gy, gm, gd)
}

/// Gregorian -> Jalali (year, month 1..12, day).
pub fn to_jalali(gy: i64, gm: i64, gd: i64) -> Option<(i64, i64, i64)> {
    let jdn = g2d(gy, gm, gd);
    let gy0 = d2g(jdn).0;
    let mut jy = gy0 - 621;
    let r = jal_cal(jy)?;
    let jdn1f = g2d(gy0, 3, r.march);
    let mut k = jdn - jdn1f;
    if k >= 0 {
        if k <= 185 {
            return Some((jy, 1 + div(k, 31), md(k, 31) + 1));
        }
        k -= 186;
    } else {
        jy -= 1;
        k += 179;
        if r.leap == 1 {
            k += 1;
        }
    }
    Some((jy, 7 + div(k, 30), md(k, 30) + 1))
}

/// Jalali -> Gregorian.
pub fn from_jalali(jy: i64, jm: i64, jd: i64) -> Option<(i64, i64, i64)> {
    let r = jal_cal(jy)?;
    let jdn = g2d(r.gy, 3, r.march) + (jm - 1) * 31 - div(jm, 7) * (jm - 7) + jd - 1;
    Some(d2g(jdn))
}

pub fn is_jalali_leap(jy: i64) -> bool {
    jal_cal(jy).is_some_and(|c| c.leap == 0)
}

/// Weekday index, Monday = 0.
pub fn weekday(gy: i64, gm: i64, gd: i64) -> usize {
    (g2d(gy, gm, gd) % 7) as usize
}

/// 12-hour time: (h 1..12, minutes, pm)
pub fn to_12h(h: u32, m: u32) -> (u32, u32, bool) {
    let h12 = match h % 12 {
        0 => 12,
        x => x,
    };
    (h12, m, h >= 12)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClockText {
    /// "2:32"
    pub time: String,
    /// "PM"
    pub ampm: String,
    /// "۲:۳۲"
    pub time_fa: String,
    /// "ب.ظ"
    pub ampm_fa: String,
    /// "۶ آذر ۱۴۰۵"
    pub jalali: String,
    /// "جمعه ۶ آذر ۱۴۰۵"
    pub jalali_long: String,
    /// "Nov 27, 2026"
    pub gregorian: String,
    /// "Fri, Nov 27, 2026"
    pub gregorian_long: String,
    /// "1405/09/06"
    pub jalali_numeric: String,
    /// "۱۴:۳۲": the bar's clock, 24-hour (Sajjad 2026-11-28: no AM/PM)
    pub time24_fa: String,
    /// "۱۴۰۵/۰۹/۰۶": the bar's date, year/month/day as numbers
    pub jalali_short: String,
    /// "2026/11/27"
    pub gregorian_numeric: String,
    /// hour (0 to 23), minute, second
    pub hms: (u32, u32, u32),
}

/// All clock strings for a local date and time.
pub fn clock_text(gy: i64, gm: i64, gd: i64, h: u32, mi: u32) -> ClockText {
    let (h12, m, pm) = to_12h(h, mi);
    let time = format!("{h12}:{m:02}");
    let (jy, jm, jd) = to_jalali(gy, gm, gd).unwrap_or((0, 1, 1));
    let wd = weekday(gy, gm, gd);
    let jalali = to_persian_digits(&format!("{jd} {} {jy}", FA_MONTHS[(jm - 1).clamp(0, 11) as usize]));
    let gregorian = format!("{} {gd}, {gy}", EN_MONTHS[(gm - 1).clamp(0, 11) as usize]);
    ClockText {
        time_fa: to_persian_digits(&time),
        ampm: if pm { "PM" } else { "AM" }.into(),
        ampm_fa: if pm { "ب.ظ" } else { "ق.ظ" }.into(),
        jalali_long: format!("{} {jalali}", FA_WEEKDAYS[wd]),
        gregorian_long: format!("{}, {gregorian}", EN_WEEKDAYS[wd]),
        jalali_numeric: format!("{jy}/{jm:02}/{jd:02}"),
        time24_fa: to_persian_digits(&format!("{h:02}:{mi:02}")),
        jalali_short: to_persian_digits(&format!("{jy}/{jm:02}/{jd:02}")),
        gregorian_numeric: format!("{gy}/{gm:02}/{gd:02}"),
        hms: (h, mi, 0),
        time,
        jalali,
        gregorian,
    }
}

/// Clock strings for now (local time).
pub fn now() -> ClockText {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let mut c = clock_text(t.wYear as i64, t.wMonth as i64, t.wDay as i64, t.wHour as u32, t.wMinute as u32);
    c.hms.2 = t.wSecond as u32;
    c
}

impl ClockText {
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "time": self.time, "ampm": self.ampm, "time_fa": self.time_fa, "ampm_fa": self.ampm_fa,
            "jalali": self.jalali, "jalali_long": self.jalali_long, "jalali_numeric": self.jalali_numeric,
            "gregorian": self.gregorian, "gregorian_long": self.gregorian_long,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_dates() {
        assert_eq!(to_jalali(2026, 11, 27), Some((1405, 9, 6)));
        assert_eq!(to_jalali(2026, 3, 21), Some((1405, 1, 1))); // Nowruz 1405
        assert_eq!(to_jalali(2026, 3, 20), Some((1404, 12, 29)));
        assert_eq!(to_jalali(2025, 3, 21), Some((1404, 1, 1)));
        assert_eq!(to_jalali(2024, 3, 20), Some((1403, 1, 1))); // Nowruz 1403 fell on 20 March
        assert_eq!(to_jalali(2025, 3, 20), Some((1403, 12, 30))); // 1403 is a leap year
        assert_eq!(to_jalali(1979, 2, 11), Some((1357, 11, 22)));
        assert_eq!(to_jalali(2000, 1, 1), Some((1378, 10, 11)));
        assert!(is_jalali_leap(1403));
        assert!(!is_jalali_leap(1404));
    }
    #[test]
    fn round_trip_every_day_for_ten_years() {
        let mut jdn = g2d(2020, 1, 1);
        let end = g2d(2030, 12, 31);
        while jdn <= end {
            let (gy, gm, gd) = d2g(jdn);
            assert_eq!(g2d(gy, gm, gd), jdn);
            let (jy, jm, jd) = to_jalali(gy, gm, gd).unwrap();
            assert!((1..=12).contains(&jm) && (1..=31).contains(&jd));
            assert_eq!(from_jalali(jy, jm, jd), Some((gy, gm, gd)));
            jdn += 1;
        }
    }
    #[test]
    fn twelve_hour() {
        assert_eq!(to_12h(0, 5), (12, 5, false));
        assert_eq!(to_12h(12, 0), (12, 0, true));
        assert_eq!(to_12h(14, 32), (2, 32, true));
        assert_eq!(to_12h(11, 59), (11, 59, false));
    }
    #[test]
    fn clock_strings() {
        let c = clock_text(2026, 11, 27, 14, 32);
        assert_eq!(c.time, "2:32");
        assert_eq!(c.ampm, "PM");
        assert_eq!(c.time_fa, "۲:۳۲");
        assert_eq!(c.ampm_fa, "ب.ظ");
        assert_eq!(c.jalali, "۶ آذر ۱۴۰۵");
        assert_eq!(c.jalali_long, "جمعه ۶ آذر ۱۴۰۵");
        assert_eq!(c.jalali_short, "۱۴۰۵/۰۹/۰۶");
        assert_eq!(c.gregorian, "Nov 27, 2026");
        assert_eq!(c.gregorian_long, "Fri, Nov 27, 2026");
        assert_eq!(c.jalali_numeric, "1405/09/06");
        let c = clock_text(2026, 1, 1, 0, 7);
        assert_eq!((c.time.as_str(), c.ampm.as_str()), ("12:07", "AM"));
    }
}
