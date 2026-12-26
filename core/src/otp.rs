//! A one-time login code in a notification's words ("Your code is 482913", «کد ورود شما: ۴۸۲۹۱۳»), so the bar can
//! offer it for one click (Smooth's notification island, 2026-12-26). Pure text work: tested here.

/// Words that stand next to a code, in English and Persian.
const NEAR: &[&str] = &[
    "code", "otp", "passcode", "pin", "verification", "verify", "login", "log in", "sign in", "sign-in", "one-time", "one time", "2fa", "security", "confirm",
    "كد", "کد", "رمز", "تایید", "تأیید", "ورود", "یکبار", "یک‌بار", "یک بار", "فعالسازی", "فعال‌سازی", "احراز",
];

/// Persian and Arabic digits as Latin ones (a code is copied as the site expects it).
pub fn latin_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '۰'..='۹' => char::from_u32(c as u32 - '۰' as u32 + '0' as u32).unwrap_or(c),
            '٠'..='٩' => char::from_u32(c as u32 - '٠' as u32 + '0' as u32).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// The code in `text`, when the text speaks of a code: 4 to 8 digits standing alone (a space or "-" may split them in
/// two halves, "123 456"), or 6 to 8 letters and digits with at least two digits ("G-482913" gives "482913"). Years,
/// times, amounts and phone numbers are not codes.
pub fn find_code(text: &str) -> Option<String> {
    let t = latin_digits(text);
    let low = t.to_lowercase();
    if !NEAR.iter().any(|w| low.contains(w)) {
        return None;
    }
    let chars: Vec<char> = t.chars().collect();
    let mut best: Option<String> = None;
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && (chars[i].is_ascii_alphanumeric() || (matches!(chars[i], ' ' | '-') && i + 1 < chars.len() && chars[i + 1].is_ascii_digit() && chars[i - 1].is_ascii_digit())) {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        let before = if start > 0 { chars[start - 1] } else { ' ' };
        let after = chars.get(i).copied().unwrap_or(' ');
        // a part of an amount, a time, a date, a phone number or an address is not a code
        let time_colon = before == ':' && start >= 2 && chars[start - 2].is_ascii_digit();
        if matches!(before, '$' | '€' | '£' | '+' | '/' | '.' | ',' | '@' | '#') || time_colon || matches!(after, ':' | '/' | '%' | '@') || (after == '.' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())) {
            continue;
        }
        if let Some(c) = as_code(&word) {
            // a code of digits alone is the best one; a longer mixed one only when no other is there
            let better = match &best {
                None => true,
                Some(b) => b.chars().any(|c| !c.is_ascii_digit()) && c.chars().all(|c| c.is_ascii_digit()),
            };
            if better {
                best = Some(c);
            }
        }
    }
    best
}

fn as_code(word: &str) -> Option<String> {
    let joined: String = word.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let digits = joined.chars().filter(|c| c.is_ascii_digit()).count();
    if joined.chars().all(|c| c.is_ascii_digit()) {
        let n = joined.len();
        // 19xx and 20xx alone are years
        let year = n == 4 && (joined.starts_with("19") || joined.starts_with("20"));
        return ((4..=8).contains(&n) && !year).then_some(joined);
    }
    // "G-482913": the digits after a short prefix
    if let Some((pre, rest)) = word.split_once('-')
        && pre.len() <= 3
        && pre.chars().all(|c| c.is_ascii_alphabetic())
        && (4..=8).contains(&rest.len())
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return Some(rest.to_string());
    }
    // a mixed code: upper-case letters and digits, as sites send them
    ((6..=8).contains(&joined.len()) && digits >= 2 && joined.chars().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())).then_some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_found() {
        assert_eq!(find_code("Your verification code is 482913").as_deref(), Some("482913"));
        assert_eq!(find_code("G-482913 is your Google verification code.").as_deref(), Some("482913"));
        assert_eq!(find_code("کد ورود شما: ۴۸۲۹۱۳").as_deref(), Some("482913"));
        assert_eq!(find_code("کد:۴۸۲۹۱۳").as_deref(), Some("482913"));
        assert_eq!(find_code("code:123456").as_deref(), Some("123456"));
        assert_eq!(find_code("Telegram code: 12345. Do not give it to anyone").as_deref(), Some("12345"));
        assert_eq!(find_code("Use 123 456 to sign in").as_deref(), Some("123456"));
        assert_eq!(find_code("Your login code: AB12CD").as_deref(), Some("AB12CD"));
    }

    #[test]
    fn no_code_where_none_is() {
        assert_eq!(find_code("Meeting at 14:30 about the 2026 budget"), None);
        assert_eq!(find_code("You paid $1250.00, receipt 2026"), None);
        assert_eq!(find_code("New message from Ali"), None);
        // a number without any word of a code
        assert_eq!(find_code("Order 482913 shipped"), None);
        assert_eq!(find_code("Your code expires in 2026"), None);
        assert_eq!(find_code("Call +989121234567 for your code"), None);
    }
}
