//! "8 min ago", "Yesterday", "Tuesday", "18 Dec": when something was used, in the page's words.

/// The heading an item stands under on the Recent page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Day {
    Today,
    Yesterday,
    Week,
    Earlier,
}

pub const DAYS: [(Day, &str); 4] = [(Day::Today, "Today"), (Day::Yesterday, "Yesterday"), (Day::Week, "This week"), (Day::Earlier, "Earlier")];

const NAMES: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Day and month of a day counted from 1 January 1970.
fn date(days: i64) -> (i64, usize) {
    // (Howard Hinnant's civil_from_days)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let _ = era;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (d, (m - 1) as usize)
}

/// `when`, `now`: Unix seconds; `off`: seconds the local clock is ahead of UTC.
pub fn say(when: u64, now: u64, off: i64) -> (String, Day) {
    if when == 0 {
        return (String::new(), Day::Earlier);
    }
    let day = |t: u64| (t as i64 + off).div_euclid(86400);
    let (d, today) = (day(when), day(now));
    let ago = now.saturating_sub(when);
    match today - d {
        i64::MIN..=0 => (
            match ago {
                0..60 => "just now".into(),
                60..3600 => format!("{} min ago", ago / 60),
                _ => format!("{} h ago", ago / 3600),
            },
            Day::Today,
        ),
        1 => ("Yesterday".into(), Day::Yesterday),
        2..=6 => (NAMES[d.rem_euclid(7) as usize].into(), Day::Week),
        _ => {
            let (n, m) = date(d);
            (format!("{n} {}", MONTHS[m]), Day::Earlier)
        }
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// How far the local clock is ahead of UTC.
pub fn offset() -> i64 {
    use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    let (l, u) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let s = |t: &windows::Win32::Foundation::SYSTEMTIME| t.wHour as i64 * 3600 + t.wMinute as i64 * 60;
    let days = match (l.wDay as i64 - u.wDay as i64).signum() * if (l.wDay as i64 - u.wDay as i64).abs() > 1 { -1 } else { 1 } {
        d => d * 86400,
    };
    days + s(&l) - s(&u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_in_the_pages_words() {
        // Friday 25 December 2026, 14:32 in Tehran
        let off = 12600;
        let now = 1798196520u64;
        let s = |ago: u64| say(now - ago, now, off).0;
        assert_eq!(s(20), "just now");
        assert_eq!(s(8 * 60), "8 min ago");
        assert_eq!(s(3700), "1 h ago");
        assert_eq!(s(86400), "Yesterday");
        assert_eq!(s(3 * 86400), "Tuesday");
        assert_eq!(s(4 * 86400), "Monday");
        assert_eq!(s(7 * 86400), "18 Dec");
        assert_eq!(s(25 * 86400), "30 Nov");
        // last evening is yesterday, not "17 h ago"
        assert_eq!(say(now - 17 * 3600, now, off), ("Yesterday".into(), Day::Yesterday));
        assert_eq!(say(0, now, off).0, "");
    }
}
