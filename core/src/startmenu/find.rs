//! Search inside the menu: apps, settings and sums at once from the `Snapshot`; files come later from the service.
//! The ranking is the approved design page's (`match`, `near`, `search` in index.html), checked against it.
use super::{Ctl, Snapshot};

#[derive(Clone, Debug, PartialEq)]
pub struct FileHit {
    pub path: String,
    pub name: String,
    /// its folder's name
    pub place: String,
    pub folder: bool,
    /// changed, Unix seconds (0: not known)
    pub when: u64,
}

/// One row of the results, in the order they stand. `marks`: the letters that matched (char indexes into the name).
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// the answer of a sum, ready to show and to copy
    Sum { shown: String, copy: String },
    App { id: String, marks: Vec<usize> },
    Set { id: &'static str, marks: Vec<usize> },
    File { hit: FileHit, marks: Vec<usize> },
    /// "7 more apps"
    More { kind: Kind, n: usize },
    Web(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    App,
    Set,
    File,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// (the row, a gap stands before it)
    pub rows: Vec<(Row, bool)>,
    /// nothing on this PC matches (only the web row is there)
    pub none: bool,
}

/// `more`: the kinds shown whole. `files`: what the service found for this text (None: still looking). `late`: the
/// files came after the first rows were shown, so they never push the first row away.
pub fn find(data: &Snapshot, text: &str, files: Option<&[FileHit]>, more: &[Kind], late: bool) -> Found {
    let q = query(text);
    if q.is_empty() {
        return Found::default();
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
    let files = files.unwrap_or(&[]);
    let apps = run(data.apps.iter().map(|a| (a.app.name.as_str(), "")), &typed, other, |_| true, liked);
    let sets = run(data.sets.iter().map(|s| (s.name, s.words)), &typed, other, |i| data.sets[i].ctl != Ctl::Power || typed.letters >= power_letters(data.sets[i].id), set_bonus);
    let files_found = run(files.iter().map(|f| (f.name.as_str(), "")), &typed, other, |_| true, |_| 0.0);

    let mut kinds: Vec<(Kind, Vec<Hit>, usize, f64)> = vec![];
    if let Some(h) = apps.first() {
        let best = h.score + 6.0 + use_of(h.at);
        kinds.push((Kind::App, apps, 3, best));
    }
    if let Some(h) = sets.first() {
        let best = h.score + if data.sets[h.at].ctl == Ctl::Power { -9.0 } else { 3.0 };
        kinds.push((Kind::Set, sets, 2, best));
    }
    if let Some(h) = files_found.first() {
        let best = h.score;
        kinds.push((Kind::File, files_found, 3, best));
    }
    kinds.sort_by(|a, b| b.3.total_cmp(&a.3));
    if late {
        kinds.sort_by_key(|k| k.0 == Kind::File);
    }

    let mut rows: Vec<(Row, bool)> = vec![];
    if let Some((shown, copy)) = sum(text) {
        rows.push((Row::Sum { shown, copy }, false));
    }
    let room = match kinds.len() {
        1 => 6,
        2 => 4,
        _ => 0,
    };
    for (kind, hits, least, _) in kinds {
        let whole = more.contains(&kind);
        let mut hits = hits;
        // copies of one folder: a file name stands once (the newest), its twins wait behind "more files"
        let mut single = hits.len();
        if kind == Kind::File && !whole {
            let mut names = std::collections::HashSet::new();
            let (first, twins): (Vec<Hit>, Vec<Hit>) = hits.into_iter().partition(|h| names.insert(files[h.at].name.to_lowercase()));
            single = first.len();
            hits = first.into_iter().chain(twins).collect();
        }
        let mut n = if whole { hits.len() } else { least.max(room) };
        // "1 more" takes the same row as the one it hides
        if !whole && hits.len() == n + 1 {
            n += 1;
        }
        let n = n.min(single);
        let rest = hits.len().saturating_sub(n);
        for (i, h) in hits.into_iter().take(n).enumerate() {
            let row = match kind {
                Kind::App => Row::App { id: data.apps[h.at].app.id.clone(), marks: h.marks },
                Kind::Set => Row::Set { id: data.sets[h.at].id, marks: h.marks },
                Kind::File => Row::File { hit: files[h.at].clone(), marks: h.marks },
            };
            let gap = i == 0 && !rows.is_empty();
            rows.push((row, gap));
        }
        if rest > 0 {
            rows.push((Row::More { kind, n: rest }, false));
        }
    }
    let none = rows.is_empty();
    rows.push((Row::Web(text.trim().to_string()), !none));
    Found { rows, none }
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

/// Would this name stand among the results of this text?
pub(super) fn shows(name: &str, text: &str) -> bool {
    let q = query(text);
    let mut n = vec![];
    norm_into(name, &mut n);
    matched(&n, &Terms::new(&q), "").is_some() || matched(&n, &Terms::new(&query(&other_layout(text))), "").is_some_and(|m| m.0 >= 48.0)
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

    fn page_data(p: &Value) -> (Snapshot, Vec<FileHit>) {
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
        let files = list(&p["files"]).iter().map(|f| FileHit { path: s(&f[0]), name: s(&f[0]), place: s(&f[1]), folder: false, when: 0 }).collect();
        (Snapshot { apps, sets, ..Default::default() }, files)
    }

    /// Order, marks, gaps and rests of every query the page answered.
    #[test]
    fn the_same_rows_as_the_design_page() {
        let p = page();
        let (data, files) = page_data(&p);
        let mut wrong = vec![];
        for c in list(&p["cases"]) {
            let q = c["q"].as_str().unwrap();
            let more: Vec<Kind> = c["more"].as_array().map(|a| a.iter().map(|k| match k.as_str().unwrap() { "app" => Kind::App, "set" => Kind::Set, _ => Kind::File }).collect()).unwrap_or_default();
            let got = find(&data, q, Some(&files), &more, c["late"] == true);
            let marks = |m: &Vec<usize>| format!("{m:?}").replace(' ', "");
            let mine: Vec<String> = got
                .rows
                .iter()
                .map(|(r, gap)| {
                    let t = match r {
                        Row::Sum { shown, .. } => format!("calc {shown}"),
                        Row::App { id, marks: m } => format!("app {id} {}", marks(m)),
                        Row::Set { id, marks: m } => format!("set {id} {}", marks(m)),
                        Row::File { hit, marks: m } => format!("file {} {}", hit.name, marks(m)),
                        Row::More { kind, n } => format!("more {kind:?} {n}").to_lowercase(),
                        Row::Web(t) => format!("web {t}"),
                    };
                    format!("{}{t}", if *gap { "- " } else { "" })
                })
                .collect();
            let theirs: Vec<String> = list(&c["rows"])
                .iter()
                .map(|r| {
                    let (t, n) = (r["t"].as_str().unwrap(), r["n"].as_str().unwrap());
                    let body = match t {
                        "app" | "file" => format!("{t} {n} {}", r["m"]),
                        "set" => format!("set {} {}", r["id"].as_str().unwrap(), r["m"]),
                        "more" => format!("more {} {}", r["k"].as_str().unwrap(), n.split(' ').next().unwrap()),
                        _ => format!("{t} {n}"),
                    };
                    format!("{}{body}", if r["gap"] == true { "- " } else { "" })
                })
                .collect();
            if mine != theirs || got.none != (c["none"] == true) {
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
        let make = |z: u64, i: usize| if z == 0 { Fav::App(i.to_string()) } else { Fav::Group(Group { key: i as u32, name: String::new(), size: size(z), ids: vec![] }) };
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
        let (data, _) = page_data(&page());
        let power = |q: &str| find(&data, q, None, &[], false).rows.iter().any(|(r, _)| matches!(r, Row::Set { id, .. } if id.starts_with("p-")));
        assert!(!power("lo") && power("loc") && !power("res") && power("rest") && !power("shu") && power("shut") && !power("sig") && power("sign"));
        // the same keys on the Persian layout
        assert!(!power("سا") && !power("قثس") && power("قثسف"));
    }

    #[test]
    fn a_favourite_wins_among_equals() {
        use crate::startmenu::{Fav, Group};
        let app = |n: &str, used: f32| Item { app: App { name: n.into(), id: n.into(), ..Default::default() }, cat: Cat::Tool, hand: false, extra: false, used };
        let group = Fav::Group(Group { key: 1, name: "G".into(), size: 1, ids: vec!["Visual Code".into()] });
        let data = Snapshot { apps: vec![app("Virtual Assistant", 1.0), app("Visual Code", 0.0), app("Devi", 0.0)], favs: vec![group, Fav::App("Devi".into())], ..Default::default() };
        let first = |q: &str| match &find(&data, q, None, &[], false).rows[0].0 {
            Row::App { id, .. } => id.clone(),
            r => format!("{r:?}"),
        };
        assert_eq!(first("vi"), "Visual Code");
    }

    #[test]
    fn one_file_name_stands_once() {
        let file = |p: &str, n: &str| FileHit { path: p.into(), name: n.into(), place: String::new(), folder: false, when: 0 };
        let files = [file("new", "plan.txt"), file("old", "Plan.txt"), file("x", "plan b.txt")];
        let rows = |more: &[Kind]| find(&Snapshot::default(), "plan", Some(&files), more, false).rows;
        let paths = |v: &[(Row, bool)]| v.iter().filter_map(|(r, _)| match r { Row::File { hit, .. } => Some(hit.path.clone()), _ => None }).collect::<Vec<_>>();
        let v = rows(&[]);
        assert_eq!(paths(&v), ["new", "x"]);
        assert!(v.iter().any(|(r, _)| *r == Row::More { kind: Kind::File, n: 1 }));
        assert_eq!(paths(&rows(&[Kind::File])), ["new", "old", "x"]);
    }

    #[test]
    fn nothing_typed_and_nothing_found() {
        let (data, _) = page_data(&page());
        assert_eq!(find(&data, "  ", None, &[], false), Found::default());
        let f = find(&data, " zzzz ", None, &[], false);
        assert_eq!((f.none, f.rows), (true, vec![(Row::Web("zzzz".into()), false)]));
    }

    #[test]
    fn heavy_use_never_beats_a_better_match() {
        let app = |n: &str, used: f32| Item { app: App { name: n.into(), id: n.into(), ..Default::default() }, cat: Cat::Tool, hand: false, extra: false, used };
        let data = Snapshot { apps: vec![app("My Paint Box", 4000.0), app("Paint", 0.0)], ..Default::default() };
        // 100 points for the whole name; 74 and at most 25 for the other
        assert!(matches!(&find(&data, "paint", None, &[], false).rows[0].0, Row::App { id, .. } if id == "Paint"));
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
        let (data, files) = page_data(&page());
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
                std::hint::black_box(find(&big, q, Some(&files), &[], false));
            }
        }
        let each = t.elapsed().as_secs_f64() * 1000.0 / 120.0;
        println!("find: {each:.3} ms for {} apps (this build)", big.apps.len());
        // a build without optimising is about ten times slower than the shipped one
        assert!(each < if cfg!(debug_assertions) { 20.0 } else { 2.0 }, "{each} ms");
    }
}
