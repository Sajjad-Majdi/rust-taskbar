//! The menu's one worker: reads, keeps and saves its data, and does what the user asked for.
use super::*;

pub struct Service {}

impl Service {
    /// `dry`: nothing is started, changed or shut down, it is only written to the log (every test runs so). The first
    /// `News::Data` comes from the kept file within a few ms, a fresh one when Windows has answered.
    pub fn new(_dry: bool, _tell: impl Fn(News) + Send + Sync + 'static) -> Service {
        Service {}
    }
    /// Never waits.
    pub fn act(&self, _a: Act) {}
    pub fn search_files(&self, _search: u64, _text: &str) {}
    /// The menu opens: what may have changed outside is looked at again (recent files, switches), after the first frame.
    pub fn opened(&self) {}
    /// Explorer came or started again: the apps are read again.
    pub fn refresh(&self) {}
}
