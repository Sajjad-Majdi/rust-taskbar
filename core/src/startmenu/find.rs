//! Search inside the menu: apps, settings, open windows and sums at once from the `Snapshot`; files and folders come
//! from `files` in parts. The matching is the approved design page's (`match`, `near` in index.html).
use super::{Ctl, Snapshot};
use crate::winlist::WinInfo;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileHit {
    pub path: String,
    pub name: String,
    pub folder: bool,
    /// bytes (None: not known, or a folder)
    pub size: Option<u64>,
    /// changed, Unix seconds (0: not known)
    pub when: u64,
}

impl FileHit {
    /// The folder it lies in ("D:\\"; empty: a drive itself).
    pub fn dir(&self) -> &str {
        let p = self.path.trim_end_matches('\\');
        p.rfind('\\').map(|i| if i == 2 { &p[..3] } else { &p[..i] }).unwrap_or("")
    }
}

/// One row of the results. `marks`: the letters that matched (char indexes into the name).
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// the answer of a sum, ready to show and to copy
    Sum { shown: String, copy: String },
    /// today: the Persian date, and the other two calendars with today's occasion
    Day { title: String, sub: String },
    App { id: String, marks: Vec<usize> },
    Set { id: &'static str, marks: Vec<usize> },
    /// a page or a dialog of Windows Settings
    Page { id: &'static str, title: String, marks: Vec<usize> },
    Window { hwnd: isize, title: String, exe: String, marks: Vec<usize> },
    File { hit: FileHit, marks: Vec<usize> },
    Web(String),
}

/// What is looked for: the row of filters under the field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    All,
    App,
    File,
    Folder,
    Image,
    Video,
    Music,
    Doc,
    Set,
    Window,
}

/// The filters in their order: name on the screen, the word that picks it while typing.
pub const KINDS: [(Kind, &str, &str); 10] = [
    (Kind::All, "All", ":all"),
    (Kind::App, "Apps", ":app"),
    (Kind::File, "Files", ":file"),
    (Kind::Folder, "Folders", ":folder"),
    (Kind::Image, "Images", ":image"),
    (Kind::Video, "Videos", ":video"),
    (Kind::Music, "Music", ":music"),
    (Kind::Doc, "Documents", ":doc"),
    (Kind::Set, "Settings", ":set"),
    (Kind::Window, "Windows", ":win"),
];

impl Kind {
    /// Files belong to what it shows.
    pub fn files(self) -> bool {
        !matches!(self, Kind::App | Kind::Set | Kind::Window)
    }
}

/// A filter typed as the first or the last word (":file report"), and the text without it.
pub fn typed_kind(text: &str) -> (Option<Kind>, String) {
    let of = |w: &str| KINDS.iter().find(|k| k.2.eq_ignore_ascii_case(w)).map(|k| k.0);
    let t = text.trim();
    let (first, rest) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
    if let Some(k) = of(first) {
        return (Some(k), rest.trim().to_string());
    }
    if let Some((rest, last)) = t.rsplit_once(char::is_whitespace)
        && let Some(k) = of(last)
    {
        return (Some(k), rest.trim().to_string());
    }
    (None, text.to_string())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// what stands above the files, best first: (the row, a gap stands before it)
    pub rows: Vec<(Row, bool)>,
    /// how many there are of the kind that is looked for (files not counted)
    pub count: usize,
    /// the first one is no app or window with the text in its name, and no setting whose name begins with it: a file
    /// with the text in its name goes before it
    pub weak: bool,
    /// found only by a hidden word or with a wrong letter: they stand under every hit in a name
    pub hidden: Vec<Row>,
}

/// Apps, settings, windows and sums. With `Kind::All` the best of each, else everything of that kind.
pub fn find(data: &Snapshot, wins: &[WinInfo], text: &str, kind: Kind) -> Found {
    let q = query(text);
    if q.is_empty() {
        return all_of(data, wins, kind);
    }
    let typed = Terms::new(&q);
    let other = Some(query(&other_layout(text))).filter(|a| *a != q && a.chars().count() > 1).map(|a| Terms::new(&a));
    let other = other.as_ref();

    // a much used app is worth up to a quarter of the page's hundred points; more use than that is no better match
    let most = data.apps.iter().map(|a| a.used).fold(0.0f32, f32::max);
    let scale = if most > 99.0 { 99.0 / most as f64 } else { 1.0 };
    let use_of = |i: usize| (data.apps[i].used as f64 * scale).max(0.0) / 4.0;
    // a favourite goes before others that match as well and are used no more than a little: less than one step of the match
    let liked = |i: usize| if super::favs::has(&data.favs, &data.apps[i].app.id) { (use_of(i) + 1.5).min(99.0 / 4.0) } else { use_of(i) };
    let set_bonus = |i: usize| match data.sets[i].ctl {
        Ctl::Page => 0.0,
        Ctl::Power => -9.0,
        _ => 3.0,
    };
    let want = |k: Kind| kind == Kind::All || kind == k;

    // (the row, its score)
    let mut kinds: Vec<(Vec<(Row, f64)>, usize)> = vec![];
    if want(Kind::App) {
        let v = run(data.apps.iter().map(|a| (a.app.name.as_str(), "")), &typed, other, |_| true, liked);
        kinds.push((v.into_iter().map(|h| (Row::App { id: data.apps[h.at].app.id.clone(), marks: h.marks }, if h.score >= NAMED { h.score + 6.0 + use_of(h.at) } else { h.score })).collect(), 4));
    }
    if want(Kind::Set) {
        let v = run(data.sets.iter().map(|s| (s.name, s.words)), &typed, other, |i| data.sets[i].ctl != Ctl::Power || typed.letters >= power_letters(data.sets[i].id), set_bonus);
        let mut v: Vec<(Row, f64)> = v.into_iter().map(|h| (Row::Set { id: data.sets[h.at].id, marks: h.marks }, set_points(data.sets[h.at].id, data.sets[h.at].name, text, h.score, set_bonus(h.at)))).collect();
        // every other page and dialog of Windows, in both languages
        let mut pages = pages(text);
        if pages.is_empty() && v.is_empty() && typed.letters > 2 {
            pages = self::pages(&other_layout(text));
        }
        v.extend(pages);
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        kinds.push((v, 3));
    }
    if want(Kind::Window) {
        let v = crate::search::search_windows(text, wins, 200);
        kinds.push((v.into_iter().filter_map(|h| Some((window(wins.iter().find(|w| w.hwnd.to_string() == h.target)?, h.matched), points(h.score) - 2.0))).collect(), 2));
    }
    kinds.retain(|k| !k.0.is_empty());
    kinds.sort_by(|a, b| b.0[0].1.total_cmp(&a.0[0].1));

    let mut rows: Vec<(Row, bool)> = vec![];
    let count = kinds.iter().map(|k| k.0.len()).sum();
    let first = kinds.first().map(|k| &k.0[0]);
    let weak = first.is_none_or(|(r, score)| *score < NAMED || matches!(r, Row::Set { .. } | Row::Page { .. }) && *score < BEGINS);
    let mut hidden = vec![];
    if kind == Kind::All {
        if let Some((shown, copy)) = sum(text) {
            rows.push((Row::Sum { shown, copy }, false));
        }
        if let Some(a) = crate::answers::answer(text) {
            let today = a.lines.iter().find(|l| l.1).or(a.lines.first()).map(|l| format!("\u{200e} \u{b7} \u{200f}{}\u{200e}", l.0)).unwrap_or_default();
            rows.push((Row::Day { title: a.title, sub: format!("{} \u{b7} \u{200f}{}\u{200e}{today}", a.sub, a.hijri) }, false));
        }
    }
    let sure = !rows.is_empty();
    for (v, few) in kinds {
        if kind != Kind::All {
            rows.extend(v.into_iter().map(|x| (x.0, false)));
            continue;
        }
        let (named, other): (Vec<_>, Vec<_>) = v.into_iter().partition(|x| x.1 >= NAMED);
        for (n, (row, _)) in named.into_iter().take(few).enumerate() {
            let gap = n == 0 && !rows.is_empty();
            rows.push((row, gap));
        }
        hidden.extend(other.into_iter().take(2).map(|x| x.0));
    }
    Found { rows, count, weak: weak && !sure, hidden }
}

/// From so many points on the text stands in the name; from so many on a setting's name begins with it.
const NAMED: f64 = 45.0;
const BEGINS: f64 = 80.0;

/// The points of a setting: by its shown or its Persian name. One whose name does not begin with the text stands after
/// the apps with the text in theirs; one found by another word only is under all of them.
fn set_points(id: &str, shown: &str, text: &str, score: f64, bonus: f64) -> f64 {
    let page = crate::setcat::find(super::sets::page(id).unwrap_or(id));
    let names = [Some(shown), page.map(|p| p.fa), page.map(|p| p.en).filter(|_| super::sets::page(id).is_none())].into_iter().flatten();
    let other = other_layout(text);
    let fit = names.clone().filter_map(|n| rank(n, text)).min().or_else(|| names.filter_map(|n| rank(n, &other)).min().filter(|_| score >= 44.0));
    match fit {
        Some(0) => 100.0 + bonus,
        Some(1) => 90.0 + bonus,
        Some(2) => 50.0,
        Some(_) => 47.0,
        // the first letters of its words, or the keys of the other layout
        None if score >= 68.0 => 49.0,
        None => score.min(42.0),
    }
}

/// The points of the design page for a score of the old search.
fn points(score: i32) -> f64 {
    match score {
        1000.. => 100.0,
        900.. => 90.0,
        780.. => 74.0,
        690.. => 70.0,
        480.. => 48.0,
        _ => 36.0,
    }
}

fn window(w: &WinInfo, marks: Vec<usize>) -> Row {
    Row::Window { hwnd: w.hwnd, title: w.title.clone(), exe: w.exe.clone(), marks }
}

/// Pages and dialogs of Windows that are not among the menu's own settings.
fn pages(text: &str) -> Vec<(Row, f64)> {
    let own = |id: &str| super::sets::has_page(id) || id == "hiddenfiles";
    crate::setcat::search(text, 60)
        .into_iter()
        .filter(|h| !own(&h.target))
        .filter_map(|h| Some((Row::Page { id: crate::setcat::find(&h.target)?.id, title: h.title.clone(), marks: h.matched.clone() }, set_points(&h.target, &h.title, text, points(h.score).min(60.0), -1.0))))
        .collect()
}

/// Nothing is typed: the whole list of the kind.
fn all_of(data: &Snapshot, wins: &[WinInfo], kind: Kind) -> Found {
    let rows: Vec<Row> = match kind {
        Kind::App => {
            let mut v: Vec<&super::Item> = data.apps.iter().filter(|a| !a.extra).collect();
            v.sort_by(|a, b| b.used.total_cmp(&a.used));
            v.into_iter().map(|a| Row::App { id: a.app.id.clone(), marks: vec![] }).collect()
        }
        Kind::Set => {
            let own = data.sets.iter().filter(|s| s.ctl != Ctl::Power).map(|s| Row::Set { id: s.id, marks: vec![] });
            let more = crate::setcat::PAGES.iter().chain(crate::setcat::TOGGLES).filter(|s| !super::sets::has_page(s.id) && s.id != "hiddenfiles");
            own.chain(more.map(|s| Row::Page { id: s.id, title: s.en.to_string(), marks: vec![] })).collect()
        }
        Kind::Window => wins.iter().filter(|w| !w.title.is_empty()).map(|w| window(w, vec![])).collect(),
        _ => vec![],
    };
    Found { count: rows.len(), rows: rows.into_iter().map(|r| (r, false)).collect(), weak: true, hidden: vec![] }
}

/// How well a name fits, as the files are ordered: 0 the whole name, 1 its start, 2 the start of a word, 3 the middle.
pub(super) fn rank(name: &str, text: &str) -> Option<usize> {
    let q = Terms::new(&query(text));
    let mut n = vec![];
    norm_into(name, &mut n);
    let first = q.words.first()?;
    if !q.words.iter().all(|w| position(&n, w).is_some()) {
        return None;
    }
    let at_word = |w: &[char]| n.starts_with(w) || (1..n.len()).any(|i| n[i - 1] == ' ' && n[i..].starts_with(w));
    let stem = n.len() - name.rsplit_once('.').map(|x| x.1.chars().count() + 1).unwrap_or(0);
    let all: Vec<char> = q.words.join(&' ');
    Some(if n.starts_with(&all) && (n.len() == all.len() || stem == all.len()) { 0 } else if n.starts_with(first) { 1 } else if q.words.iter().all(|w| at_word(w)) { 2 } else { 3 })
}

/// The letters of a file's name that the text stands on (its search signs left out).
pub fn marks(name: &str, text: &str) -> Vec<usize> {
    let mut n = vec![];
    norm_into(name, &mut n);
    let of = |text: &str| {
        let mut v = vec![];
        for w in text.split(|c: char| c.is_whitespace() || "\"<>|*?\\".contains(c)) {
            // "ext:pdf" and the like say nothing about the letters, "!word" says it is not there
            if w.starts_with('!') || w.contains(':') {
                continue;
            }
            for t in query(w).split(' ').filter(|t| !t.is_empty()) {
                let t: Vec<char> = t.chars().collect();
                let word = (0..n.len()).find(|&i| (i == 0 || n[i - 1] == ' ') && n[i..].starts_with(&t));
                if let Some(i) = word.or_else(|| position(&n, &t)) {
                    v.extend(i..i + t.len());
                }
            }
        }
        v
    };
    let mut v = of(text);
    if v.is_empty() {
        v = of(&other_layout(text));
    }
    v.sort_unstable();
    v.dedup();
    v
}

/// Lock and Sleep from three letters, what ends the session from four.
fn power_letters(id: &str) -> usize {
    if id == "p-lock" || id == "p-sleep" { 3 } else { 4 }
}

struct Hit {
    at: usize,
    score: f64,
    marks: Vec<usize>,
}

/// The matches of one kind, best first. The other keyboard layout is asked only when the typed text finds nothing good.
fn run<'a>(list: impl Iterator<Item = (&'a str, &'a str)> + Clone, typed: &Terms, other: Option<&Terms>, allowed: impl Fn(usize) -> bool, bonus: impl Fn(usize) -> f64) -> Vec<Hit> {
    let mut name = vec![];
    let mut hits: Vec<Hit> = vec![];
    for (at, (n, words)) in list.clone().enumerate() {
        norm_into(n, &mut name);
        if let Some((score, marks)) = matched(&name, typed, words).filter(|_| allowed(at)) {
            hits.push(Hit { at, score, marks });
        }
    }
    if let Some(o) = other.filter(|_| hits.first().is_none_or(|h| h.score < 50.0)) {
        let mut have = vec![false; hits.last().map(|h| h.at + 1).unwrap_or(0)];
        hits.iter().for_each(|h| have[h.at] = true);
        for (at, (n, words)) in list.enumerate() {
            // the length rule of the power words holds here too: a wrong layout never makes them come earlier
            if have.get(at) == Some(&true) || !allowed(at) {
                continue;
            }
            norm_into(n, &mut name);
            if let Some((score, marks)) = matched(&name, o, words).filter(|m| m.0 >= 48.0) {
                hits.push(Hit { at, score: score - 4.0, marks });
            }
        }
    }
    hits.sort_by(|a, b| (b.score + bonus(b.at)).total_cmp(&(a.score + bonus(a.at))));
    hits
}

// ---------------------------------------------------------------------------------------------------------------
// text

/// One letter as it is compared: lower case, one form of the Persian letters that have two, ASCII digits, and a space
/// for what parts words. Always one for one, so a place in the result is the place in the name.
fn norm_char(c: char) -> char {
    match c {
        'ي' | 'ى' => 'ی',
        'ك' => 'ک',
        '\u{200c}' | '_' | '-' | '.' => ' ',
        'أ' | 'إ' | 'آ' => 'ا',
        '\u{06F0}'..='\u{06F9}' => (b'0' + (c as u32 - 0x06F0) as u8) as char,
        '\u{0660}'..='\u{0669}' => (b'0' + (c as u32 - 0x0660) as u8) as char,
        c if c.is_ascii() => c.to_ascii_lowercase(),
        c => {
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(x), None) => x,
                _ => c,
            }
        }
    }
}

fn norm_into(s: &str, out: &mut Vec<char>) {
    out.clear();
    out.extend(s.chars().map(norm_char));
}

fn query(text: &str) -> String {
    text.chars().map(norm_char).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

const FA: &str = "ضصثقفغعهخحجچشسیبلاتنمکگظطزرذدپو";
const EN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,";

/// The text as the same keys give it on the other keyboard layout (Persian and English), both ways.
pub fn other_layout(text: &str) -> String {
    let one = |c: char| match c {
        'ئ' => 'm',
        // the Arabic forms of two letters come from the same keys
        'ي' => 'd',
        'ك' => ';',
        c if c.is_ascii_alphabetic() => EN.chars().position(|x| x == c).and_then(|i| FA.chars().nth(i)).unwrap_or(c),
        c if c.is_ascii() => c,
        c => FA.chars().position(|x| x == c).and_then(|i| EN.chars().nth(i)).unwrap_or(c),
    };
    text.trim().chars().map(|c| one(c.to_ascii_lowercase())).collect()
}

struct Terms {
    words: Vec<Vec<char>>,
    /// letters without the spaces
    letters: usize,
}

impl Terms {
    fn new(q: &str) -> Terms {
        let words: Vec<Vec<char>> = q.split(' ').filter(|w| !w.is_empty()).map(|w| w.chars().collect()).collect();
        Terms { letters: words.iter().map(Vec::len).sum(), words }
    }
}

fn position(hay: &[char], what: &[char]) -> Option<usize> {
    if what.len() > hay.len() {
        return None;
    }
    hay.windows(what.len()).position(|w| w == what)
}

/// How well the words find a name (normalised), 30..=100, and the letters they stand on. `words`: other words the
/// thing is found by.
fn matched(n: &[char], q: &Terms, words: &str) -> Option<(f64, Vec<usize>)> {
    if q.words.is_empty() {
        return None;
    }
    let mut total = 0.0;
    let mut marks: Vec<usize> = vec![];
    for t in &q.words {
        let word_start = || (1..n.len()).find(|&i| n[i - 1] == ' ' && n[i..].starts_with(t));
        let score = if n.starts_with(t) {
            marks.extend(0..t.len());
            if n.len() == t.len() { 100.0 } else { 90.0 }
        } else if let Some(i) = word_start() {
            marks.extend(i..i + t.len());
            74.0
        } else if let Some(i) = position(n, t).filter(|_| t.len() > 2) {
            marks.extend(i..i + t.len());
            48.0
        } else if let Some((first, m)) = initials(n, t).filter(|_| t.len() > 1) {
            marks.extend(m);
            if first { 72.0 } else { 52.0 }
        } else if (t.len() > 2 || t.len() > 1 && q.words.len() > 1) && !words.is_empty() && words.split(' ').any(|w| word_starts(w, t)) {
            42.0
        } else if let Some(i) = position(n, t).filter(|_| t.len() == 2) {
            marks.extend(i..i + 2);
            46.0
        } else if t.len() > 3 && n.split(|c| *c == ' ').any(|w| near(t, &w[..w.len().min(t.len())]) || near(t, &w[..w.len().min(t.len() + 1)])) {
            30.0
        } else {
            return None;
        };
        total += score;
    }
    marks.sort_unstable();
    marks.dedup();
    Some((total / q.words.len() as f64, marks))
}

fn starts(word: &str, t: &[char]) -> bool {
    let mut w = word.chars().map(norm_char);
    t.iter().all(|c| w.next() == Some(*c))
}

/// A Persian word with a half space is found by each of its parts, and written as one.
fn word_starts(word: &str, t: &[char]) -> bool {
    starts(word, t) || word.contains('\u{200c}') && (word.split('\u{200c}').any(|p| starts(p, t)) || starts(&word.replace('\u{200c}', ""), t))
}

/// The starts of words one after another: "vsc", "viscode" -> Visual Studio Code. (It begins at the first word, places.)
fn initials(n: &[char], t: &[char]) -> Option<(bool, Vec<usize>)> {
    if !n.contains(&t[0]) {
        return None;
    }
    let at: Vec<usize> = (0..n.len()).filter(|&k| k == 0 || n[k - 1] == ' ').collect();
    fn chain(n: &[char], at: &[usize], t: &[char], w: usize, p: usize, out: &mut Vec<usize>) -> bool {
        if p == t.len() {
            return true;
        }
        let Some(&s) = at.get(w) else { return false };
        let fits = n[s..].iter().zip(&t[p..]).take_while(|(a, b)| a == b && **a != ' ').count();
        for e in (1..=fits).rev() {
            let len = out.len();
            out.extend(s..s + e);
            if chain(n, at, t, w + 1, p + e, out) {
                return true;
            }
            out.truncate(len);
        }
        false
    }
    let mut out = vec![];
    (0..at.len()).find(|&w| chain(n, &at, t, w, 0, &mut out)).map(|w| (w == 0, out))
}

/// The same word with one wrong, missing or swapped letter; the first letter is always right.
fn near(a: &[char], b: &[char]) -> bool {
    if a.len().abs_diff(b.len()) > 1 || a.first() != b.first() {
        return false;
    }
    let i = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (x, y) = (&a[i..], &b[i..]);
    fn rest(s: &[char]) -> &[char] {
        s.get(1..).unwrap_or(&[])
    }
    rest(x) == rest(y) || rest(x) == y || x == rest(y) || (x.len() > 1 && y.len() > 1 && x[0] == y[1] && x[1] == y[0] && x[2..] == y[2..])
}

// ---------------------------------------------------------------------------------------------------------------
// sums

/// The answer of a sum: as shown ("1,234.5") and as copied ("1234.5").
fn sum(text: &str) -> Option<(String, String)> {
    let t: String = crate::util::to_ascii_digits(text.trim()).to_lowercase();
    // a date or a phone number, not a subtraction
    let parts: Vec<&str> = t.split('-').collect();
    if parts.len() > 2 && !parts[0].is_empty() && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit() || c.is_whitespace())) && parts.last().is_some_and(|p| !p.is_empty()) {
        return None;
    }
    if !t.chars().any(|c| c.is_ascii_digit() || c == 'π') && !t.contains("pi") {
        return None;
    }
    // "20% of 50"
    let t = match t.split_once('%') {
        Some((a, b)) if b.trim_start().starts_with("of ") => format!("{a}%*{}", &b.trim_start()[3..]),
        _ => t,
    };
    let v = crate::calc::eval(&t)?.value;
    let shown = crate::calc::format(v);
    // ten places after the point, as the page shows them
    let shown = match shown.split_once('.') {
        Some((_, f)) if f.len() > 10 && !shown.contains('e') => crate::calc::format((v * 1e10).round() / 1e10),
        _ => shown,
    };
    let copy = shown.replace(',', "");
    Some((shown, copy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::App;
    use crate::startmenu::{Cat, Item, Set, favs};
    use serde_json::Value;

    fn page() -> Value {
        serde_json::from_str(include_str!("page-fixture.json")).unwrap()
    }
    fn s(v: &Value) -> String {
        v.as_str().unwrap().to_string()
    }
    fn list(v: &Value) -> &Vec<Value> {
        v.as_array().unwrap()
    }
    fn leak(v: &Value) -> &'static str {
        Box::leak(s(v).into_boxed_str())
    }

    fn page_data(p: &Value) -> Snapshot {
        let apps = list(&p["apps"]).iter().map(|a| Item { app: App { name: s(&a[0]), id: s(&a[0]), ..Default::default() }, cat: Cat::Tool, hand: false, extra: false, used: a[1].as_f64().unwrap() as f32 }).collect();
        let sets = list(&p["sets"])
            .iter()
            .map(|x| Set {
                id: leak(&x[0]),
                name: leak(&x[1]),
                words: leak(&x[3]),
                ctl: match x[2].as_str().unwrap() {
                    "sw" => Ctl::Switch(false),
                    "sl" => Ctl::Slider(0.5),
                    "act" => Ctl::Power,
                    _ => Ctl::Page,
                },
            })
            .collect();
        Snapshot { apps, sets, ..Default::default() }
    }

    /// The apps of every query the page answered: the same ones first, in the same order, with the same letters marked.
    #[test]
    fn the_same_apps_as_the_design_page() {
        let p = page();
        let data = page_data(&p);
        let mut wrong = vec![];
        for c in list(&p["cases"]) {
            let q = c["q"].as_str().unwrap();
            let got = find(&data, &[], q, Kind::App);
            let mine: Vec<String> = got.rows.iter().filter_map(|(r, _)| if let Row::App { id, marks } = r { Some(format!("{id} {marks:?}").replace(", ", ",")) } else { None }).collect();
            let theirs: Vec<String> = list(&c["rows"]).iter().filter(|r| r["t"] == "app").map(|r| format!("{} {}", s(&r["n"]), r["m"])).collect();
            if !mine.starts_with(&theirs) {
                wrong.push(format!("{q}\n   mine {mine:?}\n   page {theirs:?}"));
            }
        }
        assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn the_same_grid_as_the_design_page() {
        use crate::startmenu::{Fav, Group};
        // (the page held 4, 6 and 9 places on the tiles that hold 9, 12 and 16 now)
        let size = |z: u64| match z { 4 => 9, 6 => 12, 9 => 16, z => z as u8 };
        let make = |z: u64, i: usize| if z == 0 { Fav::App(i.to_string()) } else { Fav::Group(Group { key: i as u32, name: String::new(), size: size(z), grid: 0, ids: vec![] }) };
        for p in list(&page()["packs"]) {
            let v: Vec<Fav> = list(&p["sizes"]).iter().enumerate().map(|(i, z)| make(z.as_u64().unwrap(), i)).collect();
            let (cells, rows) = favs::pack(&v, favs::COLS);
            let mine: Vec<Value> = cells.iter().map(|c| serde_json::json!([c.col, c.row, c.w, c.h])).collect();
            assert_eq!((Value::from(mine), rows as u64), (p["cells"].clone(), p["rows"].as_u64().unwrap()));
            let n = |k: &str| p[k].as_f64().unwrap() as f32;
            assert_eq!(favs::best_index(&v, &make(p["item"].as_u64().unwrap(), 99), n("col"), n("row"), n("near"), favs::COLS) as u64, p["best"].as_u64().unwrap(), "{p}");
        }
    }

    #[test]
    fn power_words_need_their_letters() {
        let data = page_data(&page());
        let power = |q: &str| find(&data, &[], q, Kind::All).rows.iter().any(|(r, _)| matches!(r, Row::Set { id, .. } if id.starts_with("p-")));
        assert!(!power("lo") && power("loc") && !power("res") && power("rest") && !power("shu") && power("shut") && !power("sig") && power("sign"));
        // the same keys on the Persian layout
        assert!(!power("سا") && !power("قثس") && power("قثسف"));
    }

    #[test]
    fn a_favourite_wins_among_equals() {
        use crate::startmenu::{Fav, Group};
        let app = |n: &str, used: f32| Item { app: App { name: n.into(), id: n.into(), ..Default::default() }, cat: Cat::Tool, hand: false, extra: false, used };
        let group = Fav::Group(Group { key: 1, name: "G".into(), size: 1, grid: 0, ids: vec!["Visual Code".into()] });
        let data = Snapshot { apps: vec![app("Virtual Assistant", 1.0), app("Visual Code", 0.0), app("Devi", 0.0)], favs: vec![group, Fav::App("Devi".into())], ..Default::default() };
        let first = |q: &str| match &find(&data, &[], q, Kind::All).rows[0].0 {
            Row::App { id, .. } => id.clone(),
            r => format!("{r:?}"),
        };
        assert_eq!(first("vi"), "Visual Code");
    }

    #[test]
    fn files_are_ranked_whole_start_word_middle() {
        let r = |n: &str, q: &str| rank(n, q);
        assert_eq!([r("Report.pdf", "report"), r("report 2.pdf", "report"), r("my-report.pdf", "report"), r("breporter.txt", "report"), r("plan.txt", "report")], [Some(0), Some(1), Some(2), Some(3), None]);
        assert_eq!(r("main.rs", "main.rs"), Some(0));
        assert_eq!(marks("my_report ext.pdf", "ext:pdf rep"), [3, 4, 5]);
        assert_eq!(marks("rust.txt", "قعسف"), [0, 1, 2, 3]);
    }

    #[test]
    fn a_filter_can_be_typed() {
        assert_eq!(typed_kind(":file report"), (Some(Kind::File), "report".into()));
        assert_eq!(typed_kind("report :SET"), (Some(Kind::Set), "report".into()));
        assert_eq!(typed_kind("ext:pdf a"), (None, "ext:pdf a".into()));
    }

    #[test]
    fn windows_pages_and_dialogs_are_found_in_both_languages() {
        let data = Snapshot { sets: crate::startmenu::sets::list(&Default::default()), ..Default::default() };
        let has = |q: &str, id: &str| find(&data, &[], q, Kind::Set).rows.iter().any(|(r, _)| matches!(r, Row::Page { id: x, .. } | Row::Set { id: x, .. } if *x == id));
        assert!(has("bluetooth", "bt") && has("بلوتوث", "bt") && has("device manager", "run:devmgmt.msc") && has("متغیرهای محیطی", "run:envvars"));
        let v = find(&data, &[], "", Kind::Set);
        assert!(v.rows.len() > 100);
    }

    #[test]
    fn a_hidden_word_never_leads() {
        let data = Snapshot { sets: crate::startmenu::sets::list(&Default::default()), ..Default::default() };
        let f = find(&data, &[], "عکس", Kind::All);
        assert!(f.weak && f.rows.is_empty() && !f.hidden.is_empty(), "{f:?}");
        // its Persian name begins with the text
        let f = find(&data, &[], "بلوتوث", Kind::All);
        assert!(!f.weak && matches!(f.rows[0].0, Row::Set { id: "bt", .. }), "{f:?}");
        // inside the name: it is there, but a file goes first
        let f = find(&data, &[], "encryption", Kind::All);
        assert!(f.weak && !f.rows.is_empty(), "{f:?}");
    }

    #[test]
    fn open_windows_are_found() {
        let w = WinInfo { hwnd: 7, title: "Thesis.docx - Word".into(), exe: r"C:\x\winword.exe".into(), ..Default::default() };
        let f = find(&Snapshot::default(), &[w], "thesis", Kind::All);
        assert!(matches!(&f.rows[0].0, Row::Window { hwnd: 7, .. }) && !f.weak);
    }

    #[test]
    fn nothing_typed_and_nothing_found() {
        let data = page_data(&page());
        assert!(find(&data, &[], "  ", Kind::All).rows.is_empty());
        let f = find(&data, &[], " zzzz ", Kind::All);
        assert!(f.rows.is_empty() && f.weak);
    }

    #[test]
    fn heavy_use_never_beats_a_better_match() {
        let app = |n: &str, used: f32| Item { app: App { name: n.into(), id: n.into(), ..Default::default() }, cat: Cat::Tool, hand: false, extra: false, used };
        let data = Snapshot { apps: vec![app("My Paint Box", 4000.0), app("Paint", 0.0)], ..Default::default() };
        // 100 points for the whole name; 74 and at most 25 for the other
        assert!(matches!(&find(&data, &[], "paint", Kind::All).rows[0].0, Row::App { id, .. } if id == "Paint"));
    }

    #[test]
    fn sums() {
        let v = |t: &str| sum(t).map(|x| x.0);
        assert_eq!(v("20% of 50").as_deref(), Some("10"));
        assert_eq!(sum("۱۲۳۴×۲"), Some(("2,468".into(), "2468".into())));
        assert_eq!(v("1/3").as_deref(), Some("0.3333333333"));
        for t in ["2026-12-25", "0912-345-6789", "vlc", "-", "e", "c++", "7"] {
            assert_eq!(v(t), None, "{t}");
        }
        assert_eq!(v("9-4").as_deref(), Some("5"));
    }

    #[test]
    fn three_hundred_apps_are_quick() {
        let data = page_data(&page());
        let mut big = data.clone();
        for i in 0..300 - data.apps.len() {
            let mut a = data.apps[i % data.apps.len()].clone();
            a.app.name = format!("{} {i}", a.app.name);
            big.apps.push(a);
        }
        let qs = ["c", "visual", "telegarm", "زاقخئث", "win s", "zzzz"];
        let t = std::time::Instant::now();
        for _ in 0..20 {
            for q in qs {
                std::hint::black_box(find(&big, &[], q, Kind::All));
            }
        }
        let each = t.elapsed().as_secs_f64() * 1000.0 / 120.0;
        println!("find: {each:.3} ms for {} apps (this build)", big.apps.len());
        // a build without optimising is about ten times slower than the shipped one
        assert!(each < if cfg!(debug_assertions) { 20.0 } else { 2.0 }, "{each} ms");
    }
}
