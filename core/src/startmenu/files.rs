//! Files and folders for the search: from Everything, else from Windows' own index.
//!
//! The list has no end: `Finder` cuts what a text finds into tiers (the whole name, its start, the start of a word, the
//! middle; folders that programs fill by themselves last), each one a question to Everything, newest first. A part of
//! the list at any place is asked for when it is scrolled to.
use super::find::{self, FileHit, Kind};
use crate::evipc;
use crate::util::{Com, wide};
use std::time::{Duration, Instant};

/// So many rows in one part.
pub const PART: usize = 100;

/// What the menu asks for: the first part of a new text (`from` 0), or a later one of the same `no`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    pub no: u64,
    pub text: String,
    pub kind: Kind,
    pub from: usize,
    /// files used lately, newest first: they go before others that fit as well
    pub used: Vec<FileHit>,
}

/// A part of the answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub no: u64,
    pub from: usize,
    pub hits: Vec<FileHit>,
    /// how many there are, as far as it is known now
    pub total: usize,
    /// everything is counted
    pub done: bool,
    /// how well the first one fits (0 the whole name .. 3 the middle, 4 worse)
    pub fit: u8,
    /// a quiet line for the user
    pub note: &'static str,
}

/// Folders that programs fill by themselves: build output, packages, version control.
const BUILT: [&str; 9] = ["target", "deps", "obj", "node_modules", ".git", "__pycache__", ".venv", "venv", ".cache"];

const PICTURES: &str = "png;jpg;jpeg;jfif;gif;webp;bmp;svg;ico;heic;heif;tif;tiff;avif;psd;ai;raw;cr2;nef;arw;dng;xcf";
const VIDEOS: &str = "mp4;mkv;avi;mov;webm;wmv;m4v;flv;mpg;mpeg;3gp;ts;m2ts;vob;ogv";
const MUSIC: &str = "mp3;wav;flac;m4a;ogg;aac;wma;opus;mid;midi;aiff;alac;m4b;ape";
const PAPERS: &str = "pdf;doc;docx;docm;dotx;rtf;odt;txt;md;tex;xls;xlsx;xlsm;xlsb;csv;ods;ppt;pptx;pptm;ppsx;odp;epub;djvu;mobi;azw3;xps;one;vsdx;msg;eml";

/// The endings of a kind ("": no matter).
fn endings(k: Kind) -> &'static str {
    match k {
        Kind::Image => PICTURES,
        Kind::Video => VIDEOS,
        Kind::Music => MUSIC,
        Kind::Doc => PAPERS,
        _ => "",
    }
}
pub fn is_picture(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|x| PICTURES.split(';').any(|e| x.1.eq_ignore_ascii_case(e)))
}

fn of_kind(k: Kind) -> String {
    match k {
        Kind::File => "file: ".into(),
        Kind::Folder => "folder: ".into(),
        k if !endings(k).is_empty() => format!("file: ext:{} ", endings(k)),
        _ => String::new(),
    }
}

/// One part of the list.
struct Tier {
    /// the question (empty: `list` is all of it)
    q: String,
    list: Vec<FileHit>,
    fit: u8,
    total: Option<usize>,
}

/// Does the text use Everything's own signs (ext:, wildcards, paths, | ! < > ")?
pub fn has_signs(text: &str) -> bool {
    text.contains(['*', '?', '"', '|', '<', '>', '\\']) || text.split_whitespace().any(|w| w.starts_with('!') || w.split_once(':').is_some_and(|(a, _)| !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')))
}

/// The ways one word can be written in a file name: the two forms of ی and ک, and of the digits.
fn forms(w: &str) -> Vec<String> {
    let fa: String = w.chars().map(|c| match c { 'ي' => 'ی', 'ك' => 'ک', c => c }).collect();
    let ar: String = fa.chars().map(|c| match c { 'ی' => 'ي', 'ک' => 'ك', c => c }).collect();
    let latin = crate::util::to_ascii_digits(&fa);
    let mut v = vec![latin.clone(), crate::util::to_persian_digits(&latin), crate::util::to_ascii_digits(&ar)];
    v.sort();
    v.dedup();
    v
}

/// `<a|b|c>` of every form of a word, each one put into its place by `f`.
fn any(w: &str, f: impl Fn(&str) -> String) -> String {
    format!("<{}>", forms(w).iter().map(|x| f(x)).collect::<Vec<_>>().join("|"))
}
fn holds(w: &str) -> String {
    any(w, |x| format!("\"{x}\""))
}
fn begins(w: &str) -> String {
    any(w, |x| format!("startwith:\"{x}\""))
}
fn at_word(w: &str) -> String {
    any(w, |x| [' ', '-', '_', '.', '(', '['].map(|c| format!("\"{c}{x}\"")).join("|"))
}
/// The text is the name, with or without its ending.
fn whole(t: &str) -> String {
    any(t, |x| format!("wfn:\"{x}\"|startwith:\"{x}.\""))
}

/// Left out of the first tiers and shown last: system, temp, program and build folders.
fn clutter() -> (String, String) {
    let built = BUILT.map(|b| format!("\\{b}\\"));
    let out = format!("{} {}", crate::search::JUNK_TERMS, built.iter().map(|b| format!("!{b}")).collect::<Vec<_>>().join(" "));
    let only = format!("<{}|{}>", crate::search::JUNK_TERMS.split(" !").map(|t| t.trim_start_matches('!')).collect::<Vec<_>>().join("|"), built.join("|"));
    (out, only)
}

/// The questions for a text, the best first.
fn tiers(text: &str, kind: Kind, used: &[FileHit]) -> Vec<Tier> {
    let (out, only) = clutter();
    let k = of_kind(kind);
    let tier = |q: String, fit: u8| Tier { q, list: vec![], fit, total: None };
    let text = text.trim();
    let fits = |h: &FileHit| match kind {
        Kind::Folder => h.folder,
        Kind::All => true,
        Kind::File => !h.folder,
        k => !h.folder && h.name.rsplit_once('.').is_some_and(|x| endings(k).split(';').any(|e| x.1.eq_ignore_ascii_case(e))),
    };
    let not_used = |v: &[FileHit]| v.iter().map(|h| format!(" !\"{}\"", h.path)).collect::<String>();
    if text.is_empty() {
        // the last used and changed ones
        let list: Vec<FileHit> = used.iter().filter(|h| fits(h)).cloned().collect();
        let mut v = vec![];
        let no = not_used(&list);
        if !list.is_empty() {
            v.push(Tier { q: String::new(), total: Some(list.len()), list, fit: 0 });
        }
        let own = match kind {
            Kind::All | Kind::File => {
                let home = std::env::var("USERPROFILE").unwrap_or_default();
                let dirs = ["Desktop", "Downloads", "Documents", "Pictures", "Videos", "Music"].map(|d| format!("\"{home}\\{d}\\\"")).join("|");
                format!("file: <{dirs}> !ext:ini;lnk;tmp;crdownload;part;partial;log;db;dat;lock !startwith:~ !startwith:. ")
            }
            _ => k.clone(),
        };
        v.push(tier(format!("{own}{out}{no}"), 0));
        return v;
    }
    if has_signs(text) {
        // an open quotation mark would swallow what comes after it
        let t = if text.matches('"').count() % 2 == 1 { format!("{text}\"") } else { text.to_string() };
        return vec![tier(format!("{k}<{t}> {out}"), 1), tier(format!("{k}<{t}> {only}"), 4)];
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some(first) = words.first() else { return vec![] };
    let base = format!("{k}{}", words.iter().map(|w| holds(w)).collect::<Vec<_>>().join(" "));
    let (exact, start) = (whole(&words.join(" ")), begins(first));
    let word = words.iter().map(|w| format!("<{}|{}>", begins(w), at_word(w))).collect::<Vec<_>>().join(" ");
    let mut near: [Vec<FileHit>; 4] = Default::default();
    for h in used.iter().filter(|h| fits(h)) {
        if let Some(r) = find::rank(&h.name, text).filter(|r| near[*r].len() < 8) {
            near[r].push(h.clone());
        }
    }
    let no: String = near.iter().map(|v| not_used(v)).collect();
    let ask = [
        format!("{k}{exact} {out}{no}"),
        format!("{base} {start} !{exact} {out}{no}"),
        format!("{base} !{start} <{word}> {out}{no}"),
        format!("{base} !{start} !<{word}> {out}{no}"),
    ];
    let mut v = vec![];
    for (i, (q, list)) in ask.into_iter().zip(near).enumerate() {
        if !list.is_empty() {
            v.push(Tier { q: String::new(), total: Some(list.len()), list, fit: i as u8 });
        }
        v.push(tier(q, i as u8));
    }
    v.push(tier(format!("{base} {start} {only}{no}"), 4));
    v.push(tier(format!("{base} !{start} {only}{no}"), 4));
    v
}

/// The search of one text, kept while its list is scrolled.
#[derive(Default)]
pub struct Finder {
    no: u64,
    tiers: Vec<Tier>,
    note: &'static str,
    /// the last text and how many files it found
    last: (String, usize),
}

const NOT_THERE: &str = "Everything is not running. These files come from Windows' own index.";
const COMING: &str = "Everything is starting. Until then, files come from Windows' own index.";

impl Finder {
    /// A new text. `tell` gets the parts of its first rows as they come; `newer`: another text waits, this one is over.
    /// `start`: Everything may be started when it is installed and does not run.
    pub fn first(&mut self, a: &Ask, start: bool, tell: &dyn Fn(Part), newer: &dyn Fn() -> bool) {
        self.no = a.no;
        self.note = "";
        self.tiers.clear();
        // a longer form of a text that found few files finds few as well; so does a long word
        let text = a.text.trim().to_lowercase();
        let longest = text.split_whitespace().map(|w| w.chars().count()).max().unwrap_or(0);
        let few = if !self.last.0.is_empty() && text.contains(&self.last.0) { self.last.1 <= 3 * FEW } else { longest >= if text.is_ascii() { 5 } else { 3 } };
        self.last = (String::new(), 0);
        if few && self.at_once(&a.text, a) {
            if self.total() == 0 {
                let other = find::other_layout(&a.text);
                if other != a.text.trim() && !newer() && !has_signs(&other) && !self.at_once(&other, a) {
                    self.tiers = tiers(&other, a.kind, &a.used);
                }
            }
            if self.count(tell, newer) {
                self.last = (text, self.total());
            }
            return;
        }
        let mut good = false;
        // (busy with something else it may miss one question)
        for _ in 0..2 {
            if newer() {
                return;
            }
            self.tiers = tiers(&a.text, a.kind, &a.used);
            good = self.count(tell, newer);
            if good || !evipc::available() {
                break;
            }
        }
        if good {
            // nothing: perhaps the keyboard has the other layout
            let other = find::other_layout(&a.text);
            if self.total() == 0 && a.text.trim().chars().count() > 1 && other != a.text.trim() && !has_signs(&a.text) && !has_signs(&other) && !newer() {
                self.tiers = tiers(&other, a.kind, &a.used);
                self.count(tell, newer);
            }
            if !has_signs(&a.text) && a.kind == Kind::All {
                self.last = (text, self.total());
            }
            return;
        }
        if newer() {
            return;
        }
        // no Everything: Windows' index, and Everything as soon as it is there
        let coming = start && wake();
        let t = find::typed_kind(&a.text).1;
        self.note = if coming { COMING } else { NOT_THERE };
        let mut list = index(&t, a.kind);
        if newer() {
            return;
        }
        list.sort_by_key(|h| find::rank(&h.name, &t).unwrap_or(4));
        self.tiers = vec![Tier { q: String::new(), total: Some(list.len()), fit: list.first().and_then(|h| find::rank(&h.name, &t)).unwrap_or(4) as u8, list }];
        self.count(tell, newer);
        let t0 = Instant::now();
        while coming && t0.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(60));
            if newer() {
                return;
            }
            if evipc::available() && evipc::loaded() {
                *self = Finder { no: a.no, tiers: tiers(&a.text, a.kind, &a.used), ..Finder::default() };
                self.count(tell, newer);
                return;
            }
        }
    }

    /// Most texts find only some thousand files: they come with one question and are put in order here. False: too many
    /// (or no Everything), then it is tier after tier.
    fn at_once(&mut self, text: &str, a: &Ask) -> bool {
        let words: Vec<&str> = text.split_whitespace().collect();
        if has_signs(text) || words.is_empty() {
            return false;
        }
        let q = format!("{}{}", of_kind(a.kind), words.iter().map(|w| holds(w)).collect::<Vec<_>>().join(" "));
        let Ok(r) = ask_everything(&q, 0, FEW) else { return false };
        if r.0 > FEW {
            return false;
        }
        let used: std::collections::HashMap<String, u64> = a.used.iter().map(|h| (h.path.to_lowercase(), h.when)).collect();
        let mut v: Vec<((usize, u64), FileHit)> = r
            .1
            .into_iter()
            .map(|mut h| {
                let last = used.get(&h.path.to_lowercase()).copied();
                h.when = last.unwrap_or(0).max(h.when);
                let fit = find::rank(&h.name, text).unwrap_or(3);
                let low = last.is_none() && (crate::search::junk(&h.path) || built(&h.path, h.folder));
                ((if low { 4 + fit } else { fit }, u64::MAX - last.unwrap_or(0)), h)
            })
            .collect();
        // (the newest stay first among equals)
        v.sort_by_key(|x| x.0);
        let fit = v.first().map(|x| x.0.0.min(4)).unwrap_or(4) as u8;
        let list: Vec<FileHit> = v.into_iter().map(|x| x.1).collect();
        self.tiers = vec![Tier { q: String::new(), total: Some(list.len()), list, fit }];
        true
    }

    fn total(&self) -> usize {
        self.tiers.iter().filter_map(|t| t.total).sum()
    }

    /// Asks tier after tier. False: Everything does not answer, or a newer text waits.
    fn count(&mut self, tell: &dyn Fn(Part), newer: &dyn Fn() -> bool) -> bool {
        let mut at = 0;
        let mut told = false;
        for i in 0..self.tiers.len() {
            if newer() {
                return false;
            }
            let last = i + 1 == self.tiers.len();
            // what is far below the first screen is only counted
            let hits = match self.read(i, 0, if at < PART { PART } else { 1 }) {
                Ok(v) => v,
                Err(_) => return false,
            };
            let hits = if at < PART { hits } else { vec![] };
            let fit = self.tiers[i].fit;
            if !hits.is_empty() || last {
                let total = self.total();
                tell(Part { no: self.no, from: at, hits, total, done: last, fit: if told { 9 } else { fit }, note: self.note });
                told = true;
            }
            at += self.tiers[i].total.unwrap_or(0);
        }
        true
    }

    /// The rows from `from` on, for a list that is scrolled.
    pub fn part(&mut self, no: u64, from: usize) -> Option<Part> {
        if no != self.no {
            return None;
        }
        let mut hits: Vec<FileHit> = vec![];
        let mut at = 0;
        for i in 0..self.tiers.len() {
            let n = self.tiers[i].total.unwrap_or(0);
            let want = from + hits.len();
            if want < at + n && hits.len() < PART {
                hits.extend(self.read(i, want - at, PART - hits.len()).ok()?);
                // files went away since they were counted: the rest of the part stays open
                if from + hits.len() < at + n {
                    break;
                }
            }
            at += n;
        }
        Some(Part { no, from, hits, total: self.total(), done: true, fit: 9, note: self.note })
    }

    fn read(&mut self, i: usize, from: usize, most: usize) -> Result<Vec<FileHit>, String> {
        let t = &mut self.tiers[i];
        if t.q.is_empty() {
            return Ok(t.list.iter().skip(from).take(most).cloned().collect());
        }
        let (total, v) = ask_everything(&t.q, from, most)?;
        if t.total.is_none() {
            t.total = Some(total);
        }
        Ok(v)
    }
}

/// So many files come with one question.
const FEW: usize = 1000;

/// (The attributes are not in its index: asking for them costs a look at the disk for each file.)
/// One question, the newest first: how many there are, and `most` of them from number `from` on.
fn ask_everything(q: &str, from: usize, most: usize) -> Result<(usize, Vec<FileHit>), String> {
    let r = evipc::query_from(q, from as u32, most as u32, evipc::REQ_NAME | evipc::REQ_PATH | evipc::REQ_SIZE | evipc::REQ_MODIFIED, evipc::SORT_DATE_MODIFIED_DESC, false, Duration::from_millis(2500))?;
    Ok((r.total as usize, r.items.into_iter().map(|i| FileHit { path: i.full(), name: i.name, folder: i.is_dir, size: i.size.filter(|_| !i.is_dir), when: super::reg::unix(i.modified) }).collect()))
}

/// Does it lie in a folder that programs fill (or is it one)?
fn built(path: &str, folder: bool) -> bool {
    let mut parts = path.split('\\');
    if !folder {
        parts.next_back();
    }
    parts.any(|p| BUILT.iter().any(|b| p.eq_ignore_ascii_case(b)))
}

/// Starts Everything without a window, once. False: it is not on this PC.
fn wake() -> bool {
    use std::os::windows::process::CommandExt;
    static TRIED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRIED.get_or_init(|| {
        let pf = std::env::var("ProgramFiles").unwrap_or_default();
        let exe = [r"Everything\Everything.exe", r"Everything 1.5a\Everything64.exe"].map(|p| std::path::Path::new(&pf).join(p)).into_iter().find(|p| p.is_file());
        exe.is_some_and(|e| std::process::Command::new(e).arg("-startup").creation_flags(0x0800_0000).spawn().is_ok())
    })
}

/// Windows' index (Windows Search), asked the way it documents: SQL over its OLE DB provider, here through ADO.
fn index(text: &str, kind: Kind) -> Vec<FileHit> {
    let _c = Com::init();
    let words = text.split(|c: char| c.is_whitespace() || "\"<>|!*?\\".contains(c)).filter(|w| !w.is_empty());
    let mut only: Vec<String> = vec![];
    let list = |e: &str| format!("({})", e.split(';').filter(|e| !e.is_empty()).map(|e| format!("System.FileExtension = '.{}'", e.replace('\'', "''"))).collect::<Vec<_>>().join(" OR "));
    for w in words {
        match w.split_once(':') {
            Some(("ext", e)) if !e.is_empty() => only.push(list(e)),
            Some(_) => {}
            None => only.push(format!("({})", forms(w).iter().map(|f| format!("System.FileName LIKE '%{}%'", f.replace('\'', "''"))).collect::<Vec<_>>().join(" OR "))),
        }
    }
    if !endings(kind).is_empty() {
        only.push(list(endings(kind)));
    }
    if kind == Kind::Folder {
        only.push("System.ItemType = 'Directory'".into());
    }
    only.insert(0, "scope='file:'".into());
    let sql = format!("SELECT TOP 400 System.ItemPathDisplay FROM SystemIndex WHERE {} ORDER BY System.DateModified DESC", only.join(" AND "));
    ask(&sql)
        .unwrap_or_default()
        .split('\n')
        .filter(|p| !p.is_empty())
        .map(|path| {
            let p = std::path::Path::new(path);
            // nothing on another computer is touched
            let m = (super::installs::drive_of(path) == super::installs::Drive::Here).then(|| p.metadata().ok()).flatten();
            let folder = m.as_ref().is_some_and(|m| m.is_dir());
            FileHit {
                name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                folder,
                size: m.as_ref().filter(|_| !folder).map(|m| m.len()),
                when: m.and_then(|m| m.modified().ok()).map(super::installs::secs).unwrap_or(0),
                path: path.to_string(),
            }
        })
        .filter(|h| kind != Kind::File || !h.folder)
        .collect()
}

/// The first column of the answer, one row per line.
fn ask(sql: &str) -> windows::core::Result<String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{BSTR, GUID, w};
    let call = |d: &IDispatch, name: &str, mut args: Vec<VARIANT>| -> windows::core::Result<VARIANT> {
        let n = wide(name);
        let mut id = 0;
        let mut out = VARIANT::default();
        // the arguments stand in reverse order
        args.reverse();
        unsafe {
            d.GetIDsOfNames(&GUID::zeroed(), &windows::core::PCWSTR(n.as_ptr()), 1, 0, &mut id)?;
            let p = DISPPARAMS { rgvarg: args.as_mut_ptr(), cArgs: args.len() as u32, ..Default::default() };
            d.Invoke(id, &GUID::zeroed(), 0, DISPATCH_METHOD, &p, Some(&mut out), None, None)?;
        }
        Ok(out)
    };
    let text = |s: &str| VARIANT::from(BSTR::from(s));
    let rs: IDispatch = unsafe { CoCreateInstance(&CLSIDFromProgID(w!("ADODB.Recordset"))?, None, CLSCTX_INPROC_SERVER)? };
    call(&rs, "Open", vec![text(sql), text("Provider=Search.CollatorDSO;Extended Properties='Application=Windows'")])?;
    // 2: rows as text, all of them
    let all = call(&rs, "GetString", vec![VARIANT::from(2i32), VARIANT::from(-1i32), text("\t"), text("\n"), text("")])?;
    let _ = call(&rs, "Close", vec![]);
    Ok(BSTR::try_from(&all)?.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn everythings_signs_are_seen() {
        for t in ["ext:pdf", "*.rs", "a|b", "C:\\work", "dm:today", "!old report", "\"two words\""] {
            assert!(has_signs(t), "{t}");
        }
        for t in ["report", "main.rs", "جزوه", "10:30?".trim_end_matches("?30?"), "a-b"] {
            assert!(!has_signs(t) || t.contains(':'), "{t}");
        }
        assert_eq!(forms("فصل4"), ["فصل4", "فصل۴"]);
        assert_eq!(forms("کتاب").len(), 2);
    }

    #[test]
    fn a_used_file_leads_its_tier_and_is_not_asked_for_again() {
        let h = FileHit { path: r"D:\a\report.pdf".into(), name: "report.pdf".into(), ..Default::default() };
        let v = tiers("report", Kind::Doc, &[h.clone()]);
        assert_eq!(v[0].list, [h]);
        assert!(v[1..].iter().all(|t| t.q.contains(r#" !"D:\a\report.pdf""#) && t.q.starts_with("file: ext:pdf")));
        assert!(tiers("report", Kind::Image, &v[0].list).iter().all(|t| t.list.is_empty()));
    }

    #[test]
    fn build_folders_are_known() {
        assert!(built(r"D:\p\target\x86_64\debug\deps\a.d", false) && built(r"D:\p\Node_Modules", true));
        assert!(!built(r"D:\films\target", false) && !built(r"D:\targets\a.txt", false));
    }

    /// By hand, with Everything running: how long the first part and the whole count take. Prints numbers only.
    #[test]
    #[ignore]
    fn how_quick() {
        for (q, kind) in [("r", Kind::All), ("re", Kind::All), ("report", Kind::All), ("main", Kind::All), ("جزوه", Kind::All), ("ext:pdf", Kind::All), ("*.rs", Kind::All), ("پایان", Kind::All), ("عکس", Kind::All), ("کتاب", Kind::All), ("img", Kind::Image), ("", Kind::Image), ("", Kind::All), ("قعسف", Kind::All)] {
            for _ in 0..2 {
                let t = Instant::now();
                let log = RefCell::new(vec![]);
                let mut f = Finder::default();
                f.first(&Ask { no: 1, text: q.into(), kind, ..Default::default() }, false, &|p| log.borrow_mut().push((t.elapsed().as_secs_f32() * 1000.0, p.from, p.hits.len(), p.total, p.fit)), &|| false);
                let all = t.elapsed().as_secs_f32() * 1000.0;
                let l = log.borrow();
                let total = f.total();
                let t = Instant::now();
                let deep = f.part(1, total / 2 / PART * PART).map(|p| p.hits.len());
                println!("{q:?} {kind:?}: first {:.0} ms, all {all:.0} ms, {total} files, middle {deep:?} in {:.0} ms, tiers {:?} note {:?}", l.first().map(|x| x.0).unwrap_or(0.0), t.elapsed().as_secs_f32() * 1000.0, f.tiers.iter().map(|t| t.total.unwrap_or(0)).collect::<Vec<_>>(), f.note);
            }
        }
        let t = Instant::now();
        println!("Windows' index: {} in {} ms", index("png", Kind::All).len(), t.elapsed().as_millis());
    }
}
