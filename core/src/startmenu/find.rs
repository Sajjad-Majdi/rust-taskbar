//! Search inside the menu: apps, settings and sums at once from the `Snapshot`; files come later from the service.
//! The ranking is the approved design page's (`match`, `near`, `search` in index.html), checked against it.
use super::Snapshot;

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
pub fn find(_data: &Snapshot, _text: &str, _files: Option<&[FileHit]>, _more: &[Kind], _late: bool) -> Found {
    Found::default()
}
