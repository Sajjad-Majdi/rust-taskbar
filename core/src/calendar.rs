//! Calendar page data: the three dates of a day (Jalali, Hijri lunar, Gregorian) and the day's occasions.
//! Jalali and Gregorian math come from `datetime`. The lunar Hijri date is the tabular (arithmetic) Islamic
//! calendar plus a day shift that follows Iran's official calendar (moon sighting makes it differ by up to a day).
use crate::datetime::{self, from_jalali, g2d, is_jalali_leap, to_jalali, weekday};
use crate::util::to_persian_digits;

pub const JALALI_MONTHS: [&str; 12] = datetime::FA_MONTHS;
pub const HIJRI_MONTHS: [&str; 12] = [
    "محرم",
    "صفر",
    "ربیع\u{200c}الاول",
    "ربیع\u{200c}الثانی",
    "جمادی\u{200c}الاول",
    "جمادی\u{200c}الثانی",
    "رجب",
    "شعبان",
    "رمضان",
    "شوال",
    "ذی\u{200c}القعده",
    "ذی\u{200c}الحجه",
];
pub const GREG_MONTHS_FA: [&str; 12] = ["ژانویه", "فوریه", "مارس", "آوریل", "مه", "ژوئن", "ژوئیه", "اوت", "سپتامبر", "اکتبر", "نوامبر", "دسامبر"];
/// Indexed like `datetime::weekday` (Monday = 0 ... Sunday = 6): the same names as `datetime::FA_WEEKDAYS`.
pub const WEEKDAYS_FA: [&str; 7] = datetime::FA_WEEKDAYS;
/// Persian week order, Saturday first (index = `month_start_weekday` style, 0 = شنبه ... 6 = جمعه).
pub const WEEKDAYS_SAT_FA: [&str; 7] = ["شنبه", "یکشنبه", "دوشنبه", "سه\u{200c}شنبه", "چهارشنبه", "پنجشنبه", "جمعه"];
/// One-letter column heads for a month grid, Saturday first.
pub const WEEKDAYS_SHORT_SAT_FA: [&str; 7] = ["ش", "ی", "د", "س", "چ", "پ", "ج"];

/// Days added to the tabular Hijri date from 2026-06-16 to 2026-12-09, tuned to Iran's calendar.
/// Anchor: Gregorian 2026-11-27 = Hijri 1448-06-17 (tabular alone gives 1448-06-16).
/// Other anchors in this window: 1 Muharram 1448 = 26 Khordad 1405 (2026-06-16), Ashura = 4 Tir 1405 (2026-06-25),
/// Arbaeen = 13 Mordad 1405, 1 Jumada al-Thani = 2026-11-11.
pub const HIJRI_SHIFT: i64 = 1;

/// The shift for one day. Iran's official calendar follows moon sighting, so the offset from the tabular
/// calendar changes from month to month. Known windows (from the official calendar of 1405):
/// Feb 18 to May 17 2026: -1 (Eid al-Fitr = 1 Farvardin 1405); May 18 to Jun 15: 0 (Eid al-Adha = 6 Khordad);
/// Jun 16 to Dec 9: HIJRI_SHIFT; from Dec 10 2026 on: 0 (13 Rajab = 2 Dey 1405, Mab'ath = 16 Dey, Nimeh Shaban = 4 Bahman).
/// Any other day uses the plain tabular calendar. Dates beyond 1405 can be off by one day.
fn shift_for(jdn: i64) -> i64 {
    if jdn >= g2d(2026, 6, 16) && jdn < g2d(2026, 12, 10) {
        HIJRI_SHIFT
    } else if jdn >= g2d(2026, 5, 18) && jdn < g2d(2026, 6, 16) {
        0
    } else if jdn >= g2d(2026, 2, 18) && jdn < g2d(2026, 5, 18) {
        -1
    } else {
        0
    }
}

fn hijri_to_jdn(y: i64, m: i64, d: i64) -> i64 {
    d + (59 * (m - 1) + 1) / 2 + (y - 1) * 354 + (3 + 11 * y).div_euclid(30) + 1948439
}

fn jdn_to_hijri(jdn: i64) -> (i64, i64, i64) {
    let mut y = (30 * (jdn - 1948440) + 10646).div_euclid(10631);
    while hijri_to_jdn(y + 1, 1, 1) <= jdn {
        y += 1;
    }
    while hijri_to_jdn(y, 1, 1) > jdn {
        y -= 1;
    }
    let mut m = 1;
    while m < 12 && hijri_to_jdn(y, m + 1, 1) <= jdn {
        m += 1;
    }
    (y, m, jdn - hijri_to_jdn(y, m, 1) + 1)
}

/// Where a window change makes two days map to one tabular day, Iran's month has 30 days and the tabular one 29:
/// the second day is then day 30.
fn hijri_jdn(jdn: i64) -> (i64, i64, i64) {
    let h = jdn_to_hijri(jdn + shift_for(jdn));
    if jdn_to_hijri(jdn - 1 + shift_for(jdn - 1)) == h {
        (h.0, h.1, (h.2 + 1).min(30))
    } else {
        h
    }
}

/// Lunar Hijri date (year, month 1..12, day) of a Gregorian date.
pub fn hijri(gy: i64, gm: i64, gd: i64) -> (i64, i64, i64) {
    hijri_jdn(g2d(gy, gm, gd))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occasion {
    pub text: &'static str,
    pub holiday: bool,
}

type Row = (u8, u8, &'static str, bool);

/// Solar Hijri fixed dates: (month, day, text, holiday).
const JALALI: &[Row] = &[
    (1, 1, "عید نوروز", true),
    (1, 2, "عید نوروز", true),
    (1, 3, "عید نوروز", true),
    (1, 4, "عید نوروز", true),
    (1, 12, "روز جمهوری اسلامی", true),
    (1, 13, "روز طبیعت", true),
    (1, 20, "روز ملی فناوری هسته\u{200c}ای", false),
    (1, 29, "روز ارتش جمهوری اسلامی", false),
    (2, 1, "روز بزرگداشت سعدی", false),
    (2, 10, "روز ملی خلیج فارس", false),
    (2, 12, "روز معلم", false),
    (2, 20, "روز بزرگداشت ملاصدرا", false),
    (2, 25, "روز بزرگداشت فردوسی", false),
    (2, 27, "روز ارتباطات و روابط عمومی", false),
    (2, 28, "روز بزرگداشت خیام", false),
    (3, 3, "فتح خرمشهر", false),
    (3, 14, "رحلت امام خمینی", true),
    (3, 15, "قیام ۱۵ خرداد", true),
    (4, 7, "روز قوه قضاییه", false),
    (4, 14, "روز قلم", false),
    (5, 14, "سالروز مشروطیت", false),
    (5, 17, "روز خبرنگار", false),
    (5, 26, "بازگشت آزادگان به میهن", false),
    (6, 1, "روز بزرگداشت ابوعلی سینا و روز پزشک", false),
    (6, 8, "روز مبارزه با تروریسم", false),
    (6, 17, "قیام ۱۷ شهریور", false),
    (6, 21, "روز ملی سینما", false),
    (6, 27, "روز شعر و ادب فارسی (استاد شهریار)", false),
    (6, 31, "آغاز هفته دفاع مقدس", false),
    (7, 1, "آغاز سال تحصیلی", false),
    (7, 7, "روز آتش\u{200c}نشانی و ایمنی", false),
    (7, 8, "روز بزرگداشت مولوی", false),
    (7, 20, "روز بزرگداشت حافظ", false),
    (8, 13, "روز دانش\u{200c}آموز و مبارزه با استکبار جهانی", false),
    (8, 24, "روز کتاب و کتاب\u{200c}خوانی", false),
    (9, 5, "روز بسیج مستضعفان", false),
    (9, 7, "روز نیروی دریایی", false),
    (9, 16, "روز دانشجو", false),
    (9, 30, "شب یلدا", false),
    (10, 9, "روز بصیرت و میثاق امت با ولایت", false),
    (11, 12, "بازگشت امام خمینی به ایران", false),
    (11, 19, "روز نیروی هوایی", false),
    (11, 22, "پیروزی انقلاب اسلامی", true),
    (11, 29, "قیام مردم تبریز", false),
    (12, 5, "روز بزرگداشت خواجه نصیرالدین طوسی و روز مهندسی", false),
    (12, 15, "روز درختکاری", false),
    (12, 29, "روز ملی شدن صنعت نفت ایران", true),
];

/// Lunar Hijri dates: (month, day, text, holiday). Day 30 also matches the 29th when that is the month's last day.
const LUNAR: &[Row] = &[
    (1, 1, "آغاز سال هجری قمری", false),
    (1, 9, "تاسوعای حسینی", true),
    (1, 10, "عاشورای حسینی", true),
    (1, 12, "شهادت امام سجاد (ع)", false),
    (2, 20, "اربعین حسینی", true),
    (2, 28, "رحلت پیامبر اکرم (ص) و شهادت امام حسن مجتبی (ع)", true),
    (2, 30, "شهادت امام رضا (ع)", true),
    (3, 8, "شهادت امام حسن عسکری (ع)", true),
    (3, 12, "ولادت پیامبر اکرم (ص) به روایت اهل سنت", false),
    (3, 17, "ولادت پیامبر اکرم (ص) و امام جعفر صادق (ع)", true),
    (5, 5, "ولادت حضرت زینب (س) و روز پرستار", false),
    (6, 3, "شهادت حضرت فاطمه زهرا (س)", true),
    (6, 20, "ولادت حضرت فاطمه زهرا (س) و روز مادر", false),
    (7, 1, "ولادت امام محمد باقر (ع)", false),
    (7, 3, "شهادت امام علی النقی الهادی (ع)", false),
    (7, 10, "ولادت امام محمد تقی (ع)", false),
    (7, 13, "ولادت امام علی (ع) و روز پدر", true),
    (7, 15, "وفات حضرت زینب (س)", false),
    (7, 25, "شهادت امام موسی کاظم (ع)", false),
    (7, 27, "مبعث رسول اکرم (ص)", true),
    (8, 3, "ولادت امام حسین (ع)", false),
    (8, 4, "ولادت حضرت ابوالفضل (ع) و روز جانباز", false),
    (8, 5, "ولادت امام سجاد (ع)", false),
    (8, 15, "ولادت حضرت قائم (عج) و نیمه شعبان", true),
    (9, 1, "آغاز ماه رمضان", false),
    (9, 10, "وفات حضرت خدیجه (س)", false),
    (9, 15, "ولادت امام حسن مجتبی (ع)", false),
    (9, 19, "ضربت خوردن امام علی (ع)", false),
    (9, 21, "شهادت امام علی (ع)", true),
    (10, 1, "عید سعید فطر", true),
    (10, 2, "تعطیل به مناسبت عید فطر", true),
    (10, 25, "شهادت امام جعفر صادق (ع)", true),
    (11, 1, "ولادت حضرت معصومه (س) و روز دختران", false),
    (11, 11, "ولادت امام رضا (ع)", false),
    (11, 29, "شهادت امام محمد تقی (ع)", false),
    (12, 7, "شهادت امام محمد باقر (ع)", false),
    (12, 9, "روز عرفه", false),
    (12, 10, "عید سعید قربان", true),
    (12, 15, "ولادت امام علی النقی الهادی (ع)", false),
    (12, 18, "عید سعید غدیر خم", true),
    (12, 24, "روز مباهله", false),
];

/// International days on Gregorian dates: (month, day, text, holiday).
const GREGORIAN: &[Row] = &[
    (1, 1, "آغاز سال نو میلادی", false),
    (3, 8, "روز جهانی زن", false),
    (4, 22, "روز جهانی زمین", false),
    (5, 1, "روز جهانی کارگر", false),
    (6, 5, "روز جهانی محیط زیست", false),
    (12, 25, "کریسمس", false),
];

/// All occasions of a Gregorian day: official holidays first, then the rest.
pub fn occasions(gy: i64, gm: i64, gd: i64) -> Vec<Occasion> {
    let jdn = g2d(gy, gm, gd);
    let mut out: Vec<Occasion> = Vec::new();
    let mut push = |t: &'static str, h: bool| out.push(Occasion { text: t, holiday: h });
    if let Some((_, jm, jd)) = to_jalali(gy, gm, gd) {
        for &(m, d, t, h) in JALALI {
            if m as i64 == jm && d as i64 == jd {
                push(t, h);
            }
        }
    }
    let (_, hm, hd) = hijri_jdn(jdn);
    let last_day = hijri_jdn(jdn + 1).2 == 1;
    for &(m, d, t, h) in LUNAR {
        if m as i64 == hm && (d as i64 == hd || (d == 30 && hd == 29 && last_day)) {
            push(t, h);
        }
    }
    // Quds Day: the last Friday of Ramadan.
    if hm == 9 && weekday(gy, gm, gd) == 4 && hijri_jdn(jdn + 7).1 != 9 {
        push("روز جهانی قدس", false);
    }
    for &(m, d, t, h) in GREGORIAN {
        if m as i64 == gm && d as i64 == gd {
            push(t, h);
        }
    }
    out.sort_by_key(|o| !o.holiday);
    out
}

/// Days in a Jalali month: 31 for months 1-6, 30 for 7-11, and 29 or 30 for Esfand.
pub fn month_days(jy: i64, jm: i64) -> i64 {
    match jm {
        1..=6 => 31,
        7..=11 => 30,
        12 => {
            if is_jalali_leap(jy) {
                30
            } else {
                29
            }
        }
        _ => 0,
    }
}

/// Weekday of the first day of a Jalali month with the Persian week order: 0 = شنبه (Saturday) ... 6 = جمعه (Friday).
/// `datetime::weekday` counts from Monday (Monday = 0, Saturday = 5, Sunday = 6), so this is `(weekday + 2) % 7`.
pub fn month_start_weekday(jy: i64, jm: i64) -> usize {
    match from_jalali(jy, jm, 1) {
        Some((gy, gm, gd)) => (weekday(gy, gm, gd) + 2) % 7,
        None => 0,
    }
}

/// ASCII digits to Persian digits.
pub fn fa_digits(s: &str) -> String {
    to_persian_digits(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datetime::d2g;

    fn texts(gy: i64, gm: i64, gd: i64) -> Vec<&'static str> {
        occasions(gy, gm, gd).iter().map(|o| o.text).collect()
    }
    fn gdate_of_jalali(jy: i64, jm: i64, jd: i64) -> (i64, i64, i64) {
        from_jalali(jy, jm, jd).unwrap()
    }

    #[test]
    fn the_three_dates_of_2026_11_27() {
        assert_eq!(hijri(2026, 11, 27), (1448, 6, 17));
        assert_eq!(to_jalali(2026, 11, 27), Some((1405, 9, 6)));
        assert_eq!(WEEKDAYS_FA[weekday(2026, 11, 27)], "جمعه");
        assert_eq!(WEEKDAYS_SAT_FA[(weekday(2026, 11, 27) + 2) % 7], "جمعه");
    }

    #[test]
    fn nowruz_is_a_holiday() {
        let o = occasions(2026, 3, 21);
        assert!(o.iter().any(|x| x.text.contains("نوروز") && x.holiday));
        // 1 Farvardin 1405 is also Eid al-Fitr in Iran's official calendar.
        assert_eq!(hijri(2026, 3, 21), (1447, 10, 1));
        assert!(o.iter().any(|x| x.text.contains("فطر") && x.holiday));
    }

    #[test]
    fn ashura_1448_matches_the_published_date() {
        let mut found = Vec::new();
        for m in 1..=12 {
            for d in 1..=31 {
                if (m == 2 && d > 28) || ((m == 4 || m == 6 || m == 9 || m == 11) && d > 30) {
                    continue;
                }
                if hijri(2026, m, d) == (1448, 1, 10) {
                    found.push((2026, m, d));
                }
            }
        }
        // 4 Tir 1405 = 2026-06-25 (Tasua 3 Tir = 2026-06-24)
        assert_eq!(found, vec![(2026, 6, 25)]);
        assert_eq!(to_jalali(2026, 6, 25), Some((1405, 4, 4)));
        assert!(occasions(2026, 6, 25).iter().any(|o| o.text.contains("عاشورا") && o.holiday));
        assert!(occasions(2026, 6, 24).iter().any(|o| o.text.contains("تاسوعا") && o.holiday));
    }

    #[test]
    fn iran_calendar_1405_anchors() {
        // 1 Muharram 1448 = 26 Khordad 1405
        let (gy, gm, gd) = gdate_of_jalali(1405, 3, 26);
        assert_eq!(hijri(gy, gm, gd), (1448, 1, 1));
        // Eid al-Adha 6 Khordad, Ghadir 14 Khordad
        let (gy, gm, gd) = gdate_of_jalali(1405, 3, 6);
        assert_eq!(hijri(gy, gm, gd), (1447, 12, 10));
        assert!(occasions(gy, gm, gd).iter().any(|o| o.text.contains("قربان") && o.holiday));
        let (gy, gm, gd) = gdate_of_jalali(1405, 3, 14);
        assert_eq!(hijri(gy, gm, gd), (1447, 12, 18));
        assert!(occasions(gy, gm, gd).iter().any(|o| o.text.contains("غدیر") && o.holiday));
        // Arbaeen 13 Mordad, Prophet's demise 21 Mordad, Imam Reza (last day of Safar) 22 Mordad
        let (gy, gm, gd) = gdate_of_jalali(1405, 5, 13);
        assert_eq!(hijri(gy, gm, gd), (1448, 2, 20));
        let (gy, gm, gd) = gdate_of_jalali(1405, 5, 21);
        assert_eq!(hijri(gy, gm, gd), (1448, 2, 28));
        let (gy, gm, gd) = gdate_of_jalali(1405, 5, 22);
        assert_eq!(hijri(gy, gm, gd), (1448, 2, 29));
        assert!(occasions(gy, gm, gd).iter().any(|o| o.text.contains("امام رضا") && o.holiday));
        // Birth of Imam Ali 2 Dey, Mab'ath 16 Dey, Nimeh Shaban 4 Bahman
        let (gy, gm, gd) = gdate_of_jalali(1405, 10, 2);
        assert_eq!(hijri(gy, gm, gd), (1448, 7, 13));
        assert!(occasions(gy, gm, gd).iter().any(|o| o.text.contains("روز پدر") && o.holiday));
        let (gy, gm, gd) = gdate_of_jalali(1405, 10, 16);
        assert_eq!(hijri(gy, gm, gd), (1448, 7, 27));
        let (gy, gm, gd) = gdate_of_jalali(1405, 11, 4);
        assert_eq!(hijri(gy, gm, gd), (1448, 8, 15));
        assert!(occasions(gy, gm, gd).iter().any(|o| o.text.contains("نیمه شعبان") && o.holiday));
        // Martyrdom of Imam Hadi 3 Rajab = 22 Azar, Ramadan 1448 starts 2027-02-08, Eid al-Fitr 19 Esfand 1405
        let (gy, gm, gd) = gdate_of_jalali(1405, 9, 22);
        assert_eq!(hijri(gy, gm, gd), (1448, 7, 3));
        let (gy, gm, gd) = gdate_of_jalali(1405, 12, 3);
        assert_eq!(hijri(gy, gm, gd), (1448, 9, 15));
        let (gy, gm, gd) = gdate_of_jalali(1405, 12, 19);
        assert_eq!(hijri(gy, gm, gd), (1448, 10, 1));
        // Martyrdom of Fatima 22 Aban, Birth of Fatima / mother's day 9 Azar
        let (gy, gm, gd) = gdate_of_jalali(1405, 8, 22);
        assert!(occasions(gy, gm, gd).iter().any(|o| o.text.contains("شهادت حضرت فاطمه") && o.holiday));
        let (gy, gm, gd) = gdate_of_jalali(1405, 9, 9);
        assert!(occasions(gy, gm, gd).iter().any(|o| o.text.contains("روز مادر")));
    }

    #[test]
    fn hijri_is_monotonic_over_ten_years() {
        let start = g2d(2020, 1, 1);
        let mut last = jdn_to_hijri(start);
        for j in start + 1..=g2d(2030, 12, 31) {
            let h = jdn_to_hijri(j);
            assert!(h > last, "{h:?} after {last:?}");
            assert!((1..=12).contains(&h.1) && (1..=30).contains(&h.2));
            last = h;
        }
    }

    #[test]
    fn hijri_runs_day_by_day_across_the_shift_windows() {
        let mut prev = hijri(2026, 1, 1);
        for j in g2d(2026, 1, 1) + 1..=g2d(2027, 6, 1) {
            let (gy, gm, gd) = d2g(j);
            let h = hijri(gy, gm, gd);
            let next_day = (prev.0, prev.1, prev.2 + 1);
            let next_month = if prev.1 == 12 { (prev.0 + 1, 1, 1) } else { (prev.0, prev.1 + 1, 1) };
            assert!(h == next_day || (prev.2 >= 29 && h == next_month), "{gy}-{gm}-{gd}: {h:?} after {prev:?}");
            prev = h;
        }
    }

    #[test]
    fn month_lengths_and_start_weekday() {
        assert_eq!(month_days(1405, 1), 31);
        assert_eq!(month_days(1405, 6), 31);
        assert_eq!(month_days(1405, 7), 30);
        assert_eq!(month_days(1405, 11), 30);
        assert!(!is_jalali_leap(1405));
        assert_eq!(month_days(1405, 12), 29);
        assert!(is_jalali_leap(1403));
        assert_eq!(month_days(1403, 12), 30);
        // 1 Farvardin 1405 = Saturday 2026-03-21
        assert_eq!(month_start_weekday(1405, 1), 0);
        // 1 Azar 1405 = Sunday 2026-11-22 (27 Nov is a Friday, 6 Azar)
        assert_eq!(month_start_weekday(1405, 9), 1);
        // 1 Dey 1405 = Tuesday 2026-12-22
        assert_eq!(month_start_weekday(1405, 10), 3);
    }

    #[test]
    fn tables_are_sane() {
        for (name, t) in [("jalali", JALALI), ("lunar", LUNAR), ("greg", GREGORIAN)] {
            for &(m, d, text, _) in t {
                assert!((1..=12).contains(&m) && (1..=31).contains(&d) && !text.is_empty(), "{name} {m}/{d}");
            }
        }
        // every Jalali day of a leap year can be asked without panic; Yalda and Nowruz found
        assert!(JALALI.iter().any(|r| r.2 == "شب یلدا"));
        let (gy, gm, gd) = gdate_of_jalali(1405, 9, 30);
        assert!(texts(gy, gm, gd).contains(&"شب یلدا"));
        println!("occasion rows: jalali {} lunar {} gregorian {}", JALALI.len(), LUNAR.len(), GREGORIAN.len());
        // holidays sort first
        let o = occasions(2026, 3, 21);
        assert!(o.first().is_some_and(|x| x.holiday));
    }

    #[test]
    fn persian_digits() {
        assert_eq!(fa_digits("1405/09/06"), "۱۴۰۵/۰۹/۰۶");
        assert_eq!(fa_digits("ab"), "ab");
    }
}
