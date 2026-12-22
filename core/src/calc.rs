//! Calculator for typed search text: "12*7+3", "(2+3)^2", "sqrt(16)", "200*15%", "۱۲×۳".
//! Persian digits in -> Persian digits out. Only text that is clearly a calculation (an operator or a function,
//! and the whole text parses) gives an answer, so "87" or "rust" never shows a calculator row.
use crate::util::{has_persian_digits, to_ascii_digits, to_persian_digits};

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub value: f64,
    /// the value as shown (Persian digits when the input had them)
    pub text: String,
    /// the expression as understood, for the small line above the answer
    pub expr: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    LParen,
    RParen,
    Func(Func),
    Comma,
    /// pi, e
    Const(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Func {
    Sqrt,
    Sin,
    Cos,
    Tan,
    Ln,
    Log,
    Abs,
    Round,
    Floor,
    Ceil,
    Min,
    Max,
}

fn normalize(s: &str) -> String {
    to_ascii_digits(s)
        .chars()
        .map(|c| match c {
            '×' | '·' | '∙' => '*',
            '÷' => '/',
            '−' | '–' => '-',
            '٫' => '.',  // Persian decimal separator
            '٬' => ',',  // Persian thousands separator
            '٪' => '%',
            '（' => '(',
            '）' => ')',
            _ => c,
        })
        .collect()
}

fn lex(s: &str) -> Option<(Vec<Tok>, bool)> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    let mut has_op = false;
    // the open brackets, and which of them hold a function's arguments (a comma there parts two of them)
    let mut open: Vec<bool> = vec![];
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let st = i;
            while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.' || (cs[i] == ',' && !open.contains(&true) && i + 3 < cs.len() + 1 && thousands_group(&cs, i))) {
                i += 1;
            }
            // 1e5 / 2.5e-3
            if i < cs.len() && (cs[i] == 'e' || cs[i] == 'E') && i + 1 < cs.len() && (cs[i + 1].is_ascii_digit() || ((cs[i + 1] == '-' || cs[i + 1] == '+') && i + 2 < cs.len() && cs[i + 2].is_ascii_digit())) {
                i += 2;
                while i < cs.len() && cs[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let t: String = cs[st..i].iter().filter(|c| **c != ',').collect();
            out.push(Tok::Num(t.parse().ok()?));
            continue;
        }
        if c.is_ascii_alphabetic() {
            let st = i;
            while i < cs.len() && cs[i].is_ascii_alphabetic() {
                i += 1;
            }
            let w: String = cs[st..i].iter().collect::<String>().to_ascii_lowercase();
            let t = match w.as_str() {
                "pi" => Tok::Const(std::f64::consts::PI),
                "e" => Tok::Const(std::f64::consts::E),
                "sqrt" => Tok::Func(Func::Sqrt),
                "sin" => Tok::Func(Func::Sin),
                "cos" => Tok::Func(Func::Cos),
                "tan" => Tok::Func(Func::Tan),
                "ln" => Tok::Func(Func::Ln),
                "log" => Tok::Func(Func::Log),
                "abs" => Tok::Func(Func::Abs),
                "round" => Tok::Func(Func::Round),
                "floor" => Tok::Func(Func::Floor),
                "ceil" => Tok::Func(Func::Ceil),
                "min" => Tok::Func(Func::Min),
                "max" => Tok::Func(Func::Max),
                "x" => {
                    has_op = true;
                    Tok::Op('*')
                }
                _ => return None,
            };
            if matches!(t, Tok::Func(_)) {
                has_op = true;
            }
            out.push(t);
            continue;
        }
        if c == '√' {
            out.push(Tok::Func(Func::Sqrt));
            has_op = true;
            i += 1;
            continue;
        }
        let t = match c {
            '+' | '-' | '*' | '/' | '^' | '%' => {
                has_op = true;
                Tok::Op(c)
            }
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            ',' => Tok::Comma,
            _ => return None,
        };
        match t {
            Tok::LParen => open.push(matches!(out.last(), Some(Tok::Func(_)))),
            Tok::RParen => {
                open.pop();
            }
            _ => {}
        }
        out.push(t);
        i += 1;
    }
    // 2(3), (2+3)4, 2pi: a product without its sign
    has_op |= out.windows(2).any(|w| matches!((w[0], w[1]), (Tok::Num(_) | Tok::Const(_) | Tok::RParen, Tok::LParen) | (Tok::RParen, Tok::Num(_) | Tok::Const(_))) || matches!((w[0], w[1]), (Tok::Num(_), Tok::Const(c)) if c == std::f64::consts::PI));
    Some((out, has_op))
}

/// "1,234" style: a comma followed by exactly three digits and then no further digit.
fn thousands_group(cs: &[char], i: usize) -> bool {
    i > 0 && cs[i - 1].is_ascii_digit() && cs.get(i + 1..i + 4).is_some_and(|d| d.iter().all(|c| c.is_ascii_digit())) && !cs.get(i + 4).is_some_and(|c| c.is_ascii_digit())
}

struct P {
    t: Vec<Tok>,
    i: usize,
}

impl P {
    fn peek(&self) -> Option<Tok> {
        self.t.get(self.i).copied()
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.peek();
        self.i += 1;
        t
    }
    // expr := term (('+'|'-') term)*
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(Tok::Op(o @ ('+' | '-'))) = self.peek() {
            self.i += 1;
            let mut r = self.term()?;
            // "200 + 10%" = 200 + 10% of 200
            if let Some(Tok::Op('%')) = self.peek() {
                self.i += 1;
                r = v * r / 100.0;
            }
            v = if o == '+' { v + r } else { v - r };
        }
        Some(v)
    }
    // term := unary (('*'|'/'|implicit) unary)*
    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            match self.peek() {
                Some(Tok::Op(o @ ('*' | '/'))) => {
                    self.i += 1;
                    let r = self.unary()?;
                    v = if o == '*' { v * r } else { v / r };
                }
                // 10 % 3: the rest of a division, in its turn from the left
                Some(Tok::Op('%')) if self.operand_after_percent() => {
                    self.i += 1;
                    let r = self.unary()?;
                    v %= r;
                }
                // (2+3)4
                Some(Tok::Num(_)) if self.i > 0 && self.t[self.i - 1] == Tok::RParen => {
                    let r = self.unary()?;
                    v *= r;
                }
                // 2(3+4), 2pi, 3sqrt(4)
                Some(Tok::LParen) | Some(Tok::Func(_)) | Some(Tok::Const(_)) => {
                    let r = self.unary()?;
                    v *= r;
                }
                _ => return Some(v),
            }
        }
    }
    fn unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.i += 1;
                Some(-self.unary()?)
            }
            Some(Tok::Op('+')) => {
                self.i += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }
    // power := postfix ('^' unary)?   (right-assoc)
    fn power(&mut self) -> Option<f64> {
        let b = self.postfix()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.i += 1;
            let e = self.unary()?;
            return Some(b.powf(e));
        }
        Some(b)
    }
    // postfix: a '%' not followed by an operand = /100 (the "+ 10%" case is handled in expr)
    fn postfix(&mut self) -> Option<f64> {
        let v = self.atom()?;
        if let Some(Tok::Op('%')) = self.peek() {
            if !self.operand_after_percent() && !self.before_is_additive() {
                self.i += 1;
                return Some(v / 100.0);
            }
        }
        Some(v)
    }
    /// A '%' with a number after it is the rest of a division, not a share.
    fn operand_after_percent(&self) -> bool {
        matches!(self.t.get(self.i + 1), Some(Tok::Num(_) | Tok::Const(_) | Tok::LParen | Tok::Func(_)))
    }
    /// The number just read is the right side of + or - (then expr turns "x + y%" into a share of x).
    fn before_is_additive(&self) -> bool {
        self.i >= 2 && matches!(self.t.get(self.i - 2), Some(Tok::Op('+' | '-')))
    }
    fn atom(&mut self) -> Option<f64> {
        match self.next()? {
            Tok::Num(n) | Tok::Const(n) => Some(n),
            Tok::LParen => {
                let v = self.expr()?;
                // a missing closing bracket at the very end is forgiven: "(2+3"
                if self.peek() == Some(Tok::RParen) {
                    self.i += 1;
                } else if self.peek().is_some() {
                    return None;
                }
                Some(v)
            }
            Tok::Func(f) => {
                let args = if self.peek() == Some(Tok::LParen) {
                    self.i += 1;
                    let mut a = vec![self.expr()?];
                    while self.peek() == Some(Tok::Comma) {
                        self.i += 1;
                        a.push(self.expr()?);
                    }
                    if self.peek() == Some(Tok::RParen) {
                        self.i += 1;
                    } else if self.peek().is_some() {
                        return None;
                    }
                    a
                } else {
                    vec![self.power()?] // sqrt 16, √16
                };
                apply(f, &args)
            }
            _ => None,
        }
    }
}

/// sin of an angle in degrees, exact at the quarter turns (sin(180) is 0, not 1.2e-16).
fn sin_deg(x: f64) -> f64 {
    let d = x.rem_euclid(360.0);
    if d == 0.0 || d == 180.0 {
        0.0
    } else if d == 90.0 {
        1.0
    } else if d == 270.0 {
        -1.0
    } else {
        x.to_radians().sin()
    }
}

fn apply(f: Func, a: &[f64]) -> Option<f64> {
    let x = *a.first()?;
    let one = a.len() == 1;
    Some(match f {
        Func::Sqrt if one => x.sqrt(),
        // degrees: what people type into a search box
        Func::Sin if one => sin_deg(x),
        Func::Cos if one => sin_deg(x + 90.0),
        Func::Tan if one => sin_deg(x) / sin_deg(x + 90.0),
        Func::Ln if one => x.ln(),
        Func::Log if one => x.log10(),
        Func::Abs if one => x.abs(),
        Func::Round if one => x.round(),
        Func::Floor if one => x.floor(),
        Func::Ceil if one => x.ceil(),
        Func::Min => a.iter().copied().fold(f64::INFINITY, f64::min),
        Func::Max => a.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        _ => return None,
    })
}

/// Format a result: up to 12 significant digits, no trailing zeros, thousands grouped, -0 -> 0.
pub fn format(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "∞".into() } else { "-∞".into() };
    }
    let v = if v == 0.0 { 0.0 } else { v };
    let a = v.abs();
    if a != 0.0 && !(1e-9..1e15).contains(&a) {
        let s = format!("{:.6e}", v);
        // 1.500000e3 -> 1.5e3
        if let Some((m, e)) = s.split_once('e') {
            let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
            return format!("{m}e{e}");
        }
        return s;
    }
    let digits = if a == 0.0 { 0 } else { 12i32 - (a.log10().floor() as i32 + 1) };
    let mut s = format!("{:.*}", digits.clamp(0, 12) as usize, v);
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" {
        s = "0".into();
    }
    group(&s)
}

fn group(s: &str) -> String {
    let (neg, s) = s.strip_prefix('-').map(|r| (true, r)).unwrap_or((false, s));
    let (int, frac) = s.split_once('.').map(|(a, b)| (a, Some(b))).unwrap_or((s, None));
    let mut g = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            g.push(',');
        }
        g.push(c);
    }
    let mut out = if neg { format!("-{g}") } else { g };
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

/// Evaluate search text. None when it is not a calculation.
pub fn eval(input: &str) -> Option<Answer> {
    let raw = input.trim().trim_start_matches('=').trim();
    if raw.is_empty() || raw.len() > 200 {
        return None;
    }
    let persian = has_persian_digits(raw);
    let n = normalize(raw);
    let (toks, has_op) = lex(&n)?;
    if !has_op || toks.is_empty() {
        return None;
    }
    // "-5" or "+5" alone is a number, not a calculation
    if toks.len() == 2 && matches!(toks[0], Tok::Op('-' | '+')) && matches!(toks[1], Tok::Num(_)) {
        return None;
    }
    let mut p = P { t: toks, i: 0 };
    let v = p.expr()?;
    if p.i != p.t.len() || !v.is_finite() {
        return None;
    }
    let mut text = format(v);
    if persian {
        text = to_persian_digits(&text).replace(',', "٬").replace('.', "٫");
    }
    Some(Answer { value: v, text, expr: raw.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(s: &str) -> f64 {
        eval(s).unwrap_or_else(|| panic!("no answer for {s}")).value
    }
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }
    #[test]
    fn basics() {
        assert_eq!(v("12*7+3"), 87.0);
        assert_eq!(v("2+3*4"), 14.0);
        assert_eq!(v("(2+3)*4"), 20.0);
        assert_eq!(v("2^3^2"), 512.0);
        assert_eq!(v("-2^2"), -4.0);
        assert_eq!(v("10/4"), 2.5);
        assert_eq!(v("= 1+1"), 2.0);
        assert_eq!(v("2(3+4)"), 14.0);
        assert_eq!(v("1,234*2"), 2468.0);
        assert_eq!(v("1.5e3+1"), 1501.0);
        assert_eq!(v("(2+3"), 5.0);
    }
    #[test]
    fn functions_and_constants() {
        assert_eq!(v("sqrt(16)"), 4.0);
        assert_eq!(v("√16+1"), 5.0);
        assert!(close(v("sin(30)"), 0.5));
        assert!(close(v("2*pi"), 2.0 * std::f64::consts::PI));
        assert_eq!(v("max(3,9,2)"), 9.0);
        assert_eq!(v("log(1000)"), 3.0);
    }
    #[test]
    fn percent() {
        assert_eq!(v("200*15%"), 30.0);
        assert_eq!(v("200+10%"), 220.0);
        assert_eq!(v("200-10%"), 180.0);
        assert_eq!(v("50%"), 0.5);
        assert_eq!(v("10%3"), 1.0);
    }
    #[test]
    fn persian_in_persian_out() {
        let a = eval("۱۲×۷+۳").unwrap();
        assert_eq!(a.value, 87.0);
        assert_eq!(a.text, "۸۷");
        let a = eval("۱۰÷۴").unwrap();
        assert_eq!(a.text, "۲٫۵");
        let a = eval("۱۰۰۰*۳").unwrap();
        assert_eq!(a.text, "۳٬۰۰۰");
    }
    #[test]
    fn not_a_calculation() {
        for s in ["87", "rust", "", "-5", "hello world", "notepad++", "1+", "2*/3", "c:\\x", "sin", "e"] {
            assert!(eval(s).is_none(), "{s} should not be a calculation");
        }
        assert!(eval("1/0").is_none()); // infinite: no row
    }
    #[test]
    fn formatting() {
        assert_eq!(format(0.1 + 0.2), "0.3");
        assert_eq!(format(1234567.0), "1,234,567");
        assert_eq!(format(-0.0), "0");
        assert_eq!(format(1.0 / 3.0), "0.333333333333");
        assert_eq!(format(2e20), "2e20");
        assert_eq!(eval("2*3").unwrap().text, "6");
    }
}
