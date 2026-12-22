//! Answers shown right in the search results (Sajjad 2026-11-29: «اگه نوشتیم تقویم یا کلندر ... بیاد زیرش نشون بده
//! امروز چه روزی، الان چه مناسبت هایی داریم»): "calendar", «تقویم», "today", «امروز», "date", «تاریخ», "occasions",
//! «مناسبت», "holiday", «تعطیل» -> today in Jalali, Gregorian and Hijri, and today's occasions (the cached official
//! calendar when it is there, else the built-in table).
use crate::{calendar as cal, datetime};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// "calendar"
    pub kind: &'static str,
    /// «شنبه ۸ آذر ۱۴۰۵»
    pub title: String,
    /// "Saturday, 29 November 2026"
    pub sub: String,
    /// «۸ جمادی‌الثانی ۱۴۴۸»
    pub hijri: String,
    /// today's occasions: (text, holiday)
    pub lines: Vec<(String, bool)>,
}

impl Answer {
    pub fn json(&self) -> Value {
        json!({"kind": self.kind, "title": self.title, "sub": self.sub, "hijri": self.hijri, "lines": self.lines.iter().map(|(t, h)| json!({"text": t, "holiday": h})).collect::<Vec<_>>()})
    }
}

const CALENDAR_WORDS: &[&str] = &["calendar", "today", "date", "occasion", "occasions", "holiday", "holidays", "تقویم", "امروز", "تاریخ", "مناسبت", "مناسبتها", "مناسبت‌ها", "تعطیل", "تعطیلی", "تعطیلات", "چندمه", "روزشمار"];

/// Does the query ask for the calendar? A whole word of it ("today's date", «تقویم امروز»), or the start of one
/// typed alone ("calen", «تقو»: the answer shows while typing).
pub fn wants_calendar(q: &str) -> bool {
    let f = crate::search::fold(q.trim());
    let words: Vec<&str> = f.split_whitespace().collect();
    if words.is_empty() || words.len() > 4 {
        return false;
    }
    let folded: Vec<String> = CALENDAR_WORDS.iter().map(|w| crate::search::fold(w)).collect();
    let whole = words.iter().any(|w| {
        let w = w.trim_end_matches("'s").trim_end_matches('?');
        folded.iter().any(|c| c == w)
    });
    // the start of a word, from 4 letters ("cale", «تقوی»); 3 for Persian («تقو»)
    let started = words.len() == 1 && {
        let n = words[0].chars().count();
        let min = if crate::layout::is_persian(words[0]) { 3 } else { 4 };
        n >= min && folded.iter().any(|c| c.starts_with(words[0]) && c.chars().count() > n)
    };
    whole || started
}

pub fn answer(q: &str) -> Option<Answer> {
    if !wants_calendar(q) {
        return None;
    }
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Some(calendar_for(t.wYear as i64, t.wMonth as i64, t.wDay as i64))
}

const EN_MONTHS_LONG: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const EN_DAYS_LONG: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// The answer card for a Gregorian day.
pub fn calendar_for(gy: i64, gm: i64, gd: i64) -> Answer {
    let (jy, jm, jd) = datetime::to_jalali(gy, gm, gd).unwrap_or((0, 1, 1));
    let wd = datetime::weekday(gy, gm, gd);
    let title = format!("{} {}", datetime::FA_WEEKDAYS[wd], cal::fa_digits(&format!("{jd} {} {jy}", cal::JALALI_MONTHS[(jm - 1).clamp(0, 11) as usize])));
    let sub = format!("{}, {gd} {} {gy}", EN_DAYS_LONG[wd], EN_MONTHS_LONG[(gm - 1).clamp(0, 11) as usize]);
    let (hy, hm, hd) = cal::hijri(gy, gm, gd);
    let hijri = cal::fa_digits(&format!("{hd} {} {hy}", cal::HIJRI_MONTHS[(hm - 1).clamp(0, 11) as usize]));
    // the official calendar cached by the calendar page (bahesab / time.ir), else the built-in table
    let lines: Vec<(String, bool)> = match crate::timeir::day(jy, jm, jd) {
        Some(v) => v.into_iter().map(|e| (e.title, e.holiday)).collect(),
        None => cal::occasions(gy, gm, gd).into_iter().map(|o| (o.text.to_string(), o.holiday)).collect(),
    };
    Answer { kind: "calendar", title, sub, hijri, lines }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_words() {
        for q in ["تقویم", "calendar", "Calendar", "cale", "تقو", "today", "today's date", "مناسبت‌های امروز", "تعطیلات"] {
            assert!(wants_calendar(q), "{q}");
        }
        for q in ["cal", "ca", "dark", "date and time settings for my old laptop please", "toda y", "update"] {
            assert!(!wants_calendar(q), "{q}");
        }
    }
    #[test]
    fn a_known_day() {
        let a = calendar_for(2026, 11, 29);
        // 27 Nov 2026 is a Friday (6 Azar), so the 29th is a Sunday
        assert_eq!(a.title, "یکشنبه ۸ آذر ۱۴۰۵");
        assert_eq!(a.sub, "Sunday, 29 November 2026");
        assert!(!a.hijri.is_empty());
    }
}
