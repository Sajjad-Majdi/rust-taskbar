//! Files for the search: from Everything, else from Windows' own index.
use super::find::{self, FileHit};
use crate::evipc;
use crate::util::{Com, wide};
use std::time::Duration;

const MOST: usize = 100;

/// Files and folders whose names hold the words, the last changed first. Runs on its own thread; may take a second.
pub fn search(text: &str) -> Vec<FileHit> {
    let (typed, other) = words(text);
    if typed.iter().map(|w| w.chars().count()).sum::<usize>() < 2 {
        return vec![];
    }
    let mut v = match everything(&typed, other.as_deref()) {
        Ok(v) => v,
        Err(_) => index(&typed),
    };
    // both sources match in the middle of a word too: what the menu would not show is not sent
    v.retain(|h| find::shows(&h.name, text) && !built(&h.path, h.folder));
    v.truncate(MOST);
    v
}

/// Folders that programs fill by themselves: build output, packages, version control.
const BUILT: [&str; 8] = ["target", "deps", "obj", "node_modules", ".git", "__pycache__", ".venv", "venv"];

/// Does it lie in such a folder (or is it one)?
fn built(path: &str, folder: bool) -> bool {
    let mut parts = path.split('\\');
    if !folder {
        parts.next_back();
    }
    parts.any(|p| BUILT.iter().any(|b| p.eq_ignore_ascii_case(b)))
}

/// The words as typed, and as the same keys give them on the other layout.
fn words(text: &str) -> (Vec<String>, Option<Vec<String>>) {
    let split = |s: &str| -> Vec<String> { s.to_lowercase().split(|c: char| c.is_whitespace() || "\"<>|!:*?/\\_-.\u{200c}".contains(c)).filter(|w| !w.is_empty()).map(String::from).collect() };
    let typed = split(text);
    // the other layout turns "." and "," into letters: before the words are parted
    let other = split(&find::other_layout(text));
    let same = typed == other || other.iter().map(|w| w.chars().count()).sum::<usize>() < 2;
    (typed, (!same).then_some(other))
}

/// The ways one word can be written in a file name: the two forms of ی and ک, and of the digits.
fn forms(w: &str) -> Vec<String> {
    let fa: String = w.chars().map(|c| match c { 'ي' => 'ی', 'ك' => 'ک', c => c }).collect();
    let ar: String = fa.chars().map(|c| match c { 'ی' => 'ي', 'ک' => 'ك', c => c }).collect();
    let latin = crate::util::to_ascii_digits(&fa);
    let mut v = vec![latin.clone(), crate::util::to_persian_digits(&latin), crate::util::to_ascii_digits(&ar)];
    v.dedup();
    v.sort();
    v.dedup();
    v
}

fn query(words: &[String]) -> String {
    let one = |w: &String| format!("<{}>", forms(w).iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join("|"));
    words.iter().map(one).collect::<Vec<_>>().join(" ")
}

fn everything(typed: &[String], other: Option<&[String]>) -> Result<Vec<FileHit>, String> {
    let q = match other {
        Some(o) => format!("<<{}>|<{}>>", query(typed), query(o)),
        None => format!("<{}>", query(typed)),
    };
    // left out by Everything itself, or thousands of them would fill the answer
    let out = BUILT.map(|b| format!("!\\{b}\\")).join(" ");
    let r = evipc::query(&format!("{q} {} {out}", crate::search::JUNK_TERMS), 400, evipc::REQ_NAME | evipc::REQ_PATH | evipc::REQ_MODIFIED | evipc::REQ_ATTRS, evipc::SORT_DATE_MODIFIED_DESC, false, Duration::from_millis(1500))?;
    Ok(r.items
        .into_iter()
        .filter(|i| !crate::search::junk(&i.full()))
        .map(|i| {
            let path = i.full();
            FileHit { place: super::recent::place(std::path::Path::new(&path)), name: i.name, path, folder: i.is_dir, when: super::reg::unix(i.modified) }
        })
        .collect())
}

/// Windows' index (Windows Search), asked the way it documents: SQL over its OLE DB provider, here through ADO.
fn index(words: &[String]) -> Vec<FileHit> {
    let _c = Com::init();
    let like = |w: &String| format!("({})", forms(w).iter().map(|f| format!("System.FileName LIKE '%{}%'", f.replace('\'', "''"))).collect::<Vec<_>>().join(" OR "));
    let sql = format!("SELECT TOP {} System.ItemPathDisplay FROM SystemIndex WHERE scope='file:' AND {} ORDER BY System.DateModified DESC", MOST * 2, words.iter().map(like).collect::<Vec<_>>().join(" AND "));
    ask(&sql)
        .unwrap_or_default()
        .split('\n')
        .filter(|p| !p.is_empty() && !crate::search::junk(p))
        .map(|path| {
            let p = std::path::Path::new(path);
            // nothing on another computer is touched
            let m = (super::installs::drive_of(path) == super::installs::Drive::Here).then(|| p.metadata().ok()).flatten();
            FileHit {
                name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                place: super::recent::place(p),
                folder: m.as_ref().is_some_and(|m| m.is_dir()),
                when: m.and_then(|m| m.modified().ok()).map(super::installs::secs).unwrap_or(0),
                path: path.to_string(),
            }
        })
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

    #[test]
    fn the_query_knows_both_forms_of_letters_and_digits() {
        assert_eq!(query(&words("Main.rs").0), "<\"main\"> <\"rs\">");
        assert_eq!(forms("فصل4"), ["فصل4", "فصل۴"]);
        assert_eq!(forms("کتاب").len(), 2);
        // Everything's own signs never get through
        assert_eq!(query(&words("a\"|!<b>").0), "<\"a\"> <\"b\">");
        assert_eq!(words("قعسف").1, Some(vec!["rust".to_string()]));
        assert_eq!(words("12 34").1, None);
        assert_eq!(search("a"), vec![]);
    }

    #[test]
    fn build_output_is_left_out() {
        assert!(built(r"D:\p\target\x86_64\debug\deps\a.d", false) && built(r"D:\p\Node_Modules", true));
        assert!(!built(r"D:\films\target", false) && !built(r"D:\targets\a.txt", false));
    }

    /// By hand: how long both sources take on this PC. Prints numbers only.
    #[test]
    #[ignore]
    fn both_sources_answer() {
        for (name, f) in [("Everything", Box::new(|| everything(&["png".into()], None).map(|v| v.len()).unwrap_or(9999)) as Box<dyn Fn() -> usize>), ("index", Box::new(|| index(&["png".into()]).len()))] {
            let t = std::time::Instant::now();
            println!("{name}: {} in {} ms", f(), t.elapsed().as_millis());
        }
    }
}
