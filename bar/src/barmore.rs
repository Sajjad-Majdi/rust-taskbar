//! The bar's newer choices (kept together, "more" in bar.json): the clock's form, the small signs of the status
//! island, and whether an app that calls brings a hidden bar back. An older file has none of them: the defaults
//! are how the bar was.
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct BarMore {
    /// 12 hours with AM and PM (else 24)
    pub clock_12h: bool,
    /// Latin digits (else Persian)
    pub clock_latin: bool,
    /// the Gregorian date under the time (else the Persian one)
    pub clock_greg: bool,
    pub clock_secs: bool,
    /// the number of unread notifications by the clock
    pub sign_notifs: bool,
    /// the moon by the clock while Do not disturb is on
    pub sign_dnd: bool,
    pub sign_usb: bool,
    pub sign_restart: bool,
    pub sign_print: bool,
    /// an app that asks for attention brings a hidden bar back for a moment
    pub call_shows: bool,
    /// a sign while a program uses the microphone or the camera
    pub sign_media: bool,
    /// Win+V opens the bar's clipboard list (else Windows' own)
    pub clip_list: bool,
    /// Alt+Tab opens the bar's window switcher with live windows (else Windows' own)
    pub switcher: bool,
    /// a login code found in a new notification waits on the bar for one click
    pub codes: bool,
    /// a new screenshot waits on the bar for a few seconds: drag it out, or open it in Snipping Tool
    pub shot_linger: bool,
}

impl Default for BarMore {
    fn default() -> Self {
        BarMore { clock_12h: false, clock_latin: false, clock_greg: false, clock_secs: false, sign_notifs: true, sign_dnd: true, sign_usb: true, sign_restart: true, sign_print: true, call_shows: true, sign_media: true, clip_list: true, switcher: true, codes: true, shot_linger: true }
    }
}

impl BarMore {
    pub fn from_json(v: &Value) -> BarMore {
        let d = BarMore::default();
        let b = |k: &str, d: bool| v[k].as_bool().unwrap_or(d);
        BarMore {
            clock_12h: b("clock_12h", d.clock_12h),
            clock_latin: b("clock_latin", d.clock_latin),
            clock_greg: b("clock_gregorian", d.clock_greg),
            clock_secs: b("clock_seconds", d.clock_secs),
            sign_notifs: b("sign_notifications", d.sign_notifs),
            sign_dnd: b("sign_do_not_disturb", d.sign_dnd),
            sign_usb: b("sign_usb", d.sign_usb),
            sign_restart: b("sign_restart", d.sign_restart),
            sign_print: b("sign_printer", d.sign_print),
            call_shows: b("attention_shows_bar", d.call_shows),
            sign_media: b("sign_mic_camera", d.sign_media),
            clip_list: b("clipboard_list", d.clip_list),
            switcher: b("window_switcher", d.switcher),
            codes: b("login_codes", d.codes),
            shot_linger: b("screenshot_linger", d.shot_linger),
        }
    }

    /// None: everything as at first (the file stays short).
    pub fn json(&self) -> Option<Value> {
        (*self != BarMore::default()).then(|| {
            json!({
                "clock_12h": self.clock_12h, "clock_latin": self.clock_latin, "clock_gregorian": self.clock_greg, "clock_seconds": self.clock_secs,
                "sign_notifications": self.sign_notifs, "sign_do_not_disturb": self.sign_dnd, "sign_usb": self.sign_usb,
                "sign_restart": self.sign_restart, "sign_printer": self.sign_print, "attention_shows_bar": self.call_shows, "sign_mic_camera": self.sign_media,
                "clipboard_list": self.clip_list, "window_switcher": self.switcher, "login_codes": self.codes, "screenshot_linger": self.shot_linger,
            })
        })
    }

    /// A click in Settings: option `o` (45 to 48, 70 to 80) set to `v`. False: not one of these.
    pub fn set(&mut self, o: u8, v: u8) -> bool {
        match o {
            45 => self.clock_12h = v == 1,
            46 => self.clock_latin = v == 1,
            47 => self.clock_greg = v == 1,
            48 => self.clock_secs = !self.clock_secs,
            70 => self.sign_notifs = !self.sign_notifs,
            71 => self.sign_usb = !self.sign_usb,
            72 => self.sign_restart = !self.sign_restart,
            73 => self.sign_print = !self.sign_print,
            74 => self.sign_dnd = !self.sign_dnd,
            75 => self.call_shows = !self.call_shows,
            76 => self.sign_media = !self.sign_media,
            77 => self.clip_list = !self.clip_list,
            78 => self.switcher = !self.switcher,
            79 => self.codes = !self.codes,
            80 => self.shot_linger = !self.shot_linger,
            _ => return false,
        }
        true
    }

    /// The bar clock's two lines. `narrow`: the island stands upright, there is room for hours and minutes only.
    pub fn clock_lines(&self, c: &rtbcore::datetime::ClockText, narrow: bool) -> (String, String) {
        let (h, mi, sec) = c.hms;
        let secs = if self.clock_secs && !narrow { format!(":{sec:02}") } else { String::new() };
        let time = if self.clock_12h {
            let (h12, m, _) = rtbcore::datetime::to_12h(h, mi);
            let half = if narrow {
                String::new()
            } else if self.clock_latin {
                format!(" {}", c.ampm)
            } else {
                format!(" {}", c.ampm_fa)
            };
            format!("{h12}:{m:02}{secs}{half}")
        } else {
            format!("{h:02}:{mi:02}{secs}")
        };
        let date = if self.clock_greg { c.gregorian_numeric.clone() } else { c.jalali_numeric.clone() };
        if self.clock_latin { (time, date) } else { (rtbcore::util::to_persian_digits(&time), rtbcore::util::to_persian_digits(&date)) }
    }

    /// A number in the clock's digits.
    pub fn num(&self, n: u32) -> String {
        let s = if n > 99 { "99+".to_string() } else { n.to_string() };
        if self.clock_latin { s } else { rtbcore::util::to_persian_digits(&s) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_forms() {
        let mut c = rtbcore::datetime::clock_text(2026, 11, 27, 14, 5);
        c.hms.2 = 9;
        let mut m = BarMore::default();
        assert_eq!(m.clock_lines(&c, false), (c.time24_fa.clone(), c.jalali_short.clone()), "the defaults are the old clock");
        m.clock_latin = true;
        m.clock_12h = true;
        m.clock_greg = true;
        m.clock_secs = true;
        assert_eq!(m.clock_lines(&c, false), ("2:05:09 PM".into(), "2026/11/27".into()));
        assert_eq!(m.clock_lines(&c, true).0, "2:05");
    }

    #[test]
    fn kept_and_read_back() {
        assert_eq!(BarMore::default().json(), None);
        assert_eq!(BarMore::from_json(&Value::Null), BarMore::default());
        let mut m = BarMore::default();
        assert!(m.set(47, 1) && m.set(71, 0) && !m.set(49, 0));
        assert_eq!(BarMore::from_json(&m.json().unwrap()), m);
    }
}
