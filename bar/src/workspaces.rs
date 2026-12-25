//! Workspaces (far left of the bar): a workspace is a set of windows. Switching hides the other workspaces'
//! windows and shows this one's (komorebi-style). New windows join the current workspace; deleting a workspace
//! never closes windows (they move to the current one).
//!
//! Crash safety: every hidden window is written to the data folder (`taskbar::save_hidden_windows`), and the
//! guard / `rtb restore-taskbar` / a clean quit show them all again.

#[derive(Clone, Debug, PartialEq)]
pub struct Ws {
    pub name: String,
    pub wins: Vec<isize>,
}

#[derive(Clone, Debug)]
pub struct Workspaces {
    pub list: Vec<Ws>,
    pub cur: usize,
    /// the windows the bar itself hid, and whether each was seen gone since: only these are shown again
    hid: Vec<(isize, bool)>,
}

impl Workspaces {
    pub fn new(names: &[String]) -> Workspaces {
        let mut list: Vec<Ws> = names.iter().filter(|n| !n.trim().is_empty()).map(|n| Ws { name: n.clone(), wins: vec![] }).collect();
        if list.is_empty() {
            list.push(Ws { name: "Main".into(), wins: vec![] });
        }
        Workspaces { list, cur: 0, hid: vec![] }
    }

    pub fn names(&self) -> Vec<String> {
        self.list.iter().map(|w| w.name.clone()).collect()
    }

    fn owner(&self, h: isize) -> Option<usize> {
        self.list.iter().position(|w| w.wins.contains(&h))
    }

    /// Bring the lists up to date: windows that no longer exist leave; visible windows that belong to no
    /// workspace join the current one. Hidden windows (other workspaces) are kept while they exist.
    /// True when the list of hidden windows changed (it is kept on disk).
    pub fn sync(&mut self, visible: &[isize], exists: impl Fn(isize) -> bool) -> bool {
        for w in &mut self.list {
            w.wins.retain(|&h| exists(h));
        }
        // a window we hid that has since shown itself is its own again: closed to the tray, it stays closed
        let n = self.hid.len();
        self.hid.retain_mut(|(h, gone)| {
            let seen = visible.contains(h);
            *gone |= !seen;
            exists(*h) && !(seen && *gone)
        });
        for &h in visible {
            if self.owner(h).is_none() {
                let c = self.cur;
                self.list[c].wins.push(h);
            }
        }
        self.hid.len() != n
    }

    /// Those of `wins` the bar hid; they count as shown from now on.
    fn take_hidden(&mut self, wins: &[isize]) -> Vec<isize> {
        let show: Vec<isize> = wins.iter().copied().filter(|w| self.hid.iter().any(|x| x.0 == *w)).collect();
        self.hid.retain(|x| !show.contains(&x.0));
        show
    }

    /// Switch to `to`: (windows to hide, windows to show). Only visible windows are hidden.
    pub fn switch(&mut self, to: usize, visible: impl Fn(isize) -> bool) -> (Vec<isize>, Vec<isize>) {
        if to >= self.list.len() || to == self.cur {
            return (vec![], vec![]);
        }
        let hide: Vec<isize> = self.list[self.cur].wins.iter().copied().filter(|&h| visible(h)).collect();
        let back = self.list[to].wins.clone();
        let show = self.take_hidden(&back);
        self.hid.extend(hide.iter().map(|&h| (h, false)));
        self.cur = to;
        (hide, show)
    }

    /// A new, empty workspace ("Workspace N"); returns its index.
    pub fn add(&mut self) -> usize {
        let mut n = self.list.len() + 1;
        while self.list.iter().any(|w| w.name == format!("Workspace {n}")) {
            n += 1;
        }
        self.list.push(Ws { name: format!("Workspace {n}"), wins: vec![] });
        self.list.len() - 1
    }

    /// Delete workspace `i` (not the last one): its windows move to the current workspace (or the first one
    /// left when `i` is current). Returns the windows that must be shown now.
    pub fn remove(&mut self, i: usize) -> Vec<isize> {
        if self.list.len() <= 1 || i >= self.list.len() {
            return vec![];
        }
        let was_cur = i == self.cur;
        let gone = self.list.remove(i);
        if self.cur > i || self.cur >= self.list.len() {
            self.cur = self.cur.saturating_sub(1);
        }
        let c = self.cur;
        // deleting the current one makes another current: its own (hidden) windows come back too
        let mut show = gone.wins.clone();
        if was_cur {
            show.extend(self.list[c].wins.iter().copied());
        }
        self.list[c].wins.extend(gone.wins.iter().copied());
        self.take_hidden(&show)
    }

    /// Every window joins the current workspace (leaving workspaces for Windows' desktops or nothing).
    pub fn merge_all(&mut self) {
        let all: Vec<isize> = self.list.iter().flat_map(|w| w.wins.iter().copied()).collect();
        for w in &mut self.list {
            w.wins.clear();
        }
        let c = self.cur;
        self.list[c].wins = all;
        self.hid.clear();
    }

    /// Every window the bar hid.
    pub fn hidden(&self) -> Vec<isize> {
        self.hid.iter().map(|x| x.0).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delete_current_shows_the_new_current() {
        let mut w = Workspaces::new(&["Main".into()]);
        w.sync(&[1, 2], |_| true);
        let b = w.add();
        let _ = w.switch(b, |_| true);
        w.sync(&[3, 4], |_| true);
        let show = w.remove(b);
        assert_eq!(w.cur, 0);
        let mut show = show;
        show.sort();
        assert_eq!(show, vec![1, 2]);
        assert!(w.hidden().is_empty());
    }
    #[test]
    fn switch_hides_and_shows() {
        let mut w = Workspaces::new(&["Main".into()]);
        w.sync(&[1, 2], |_| true);
        let b = w.add();
        assert_eq!(w.switch(b, |_| true), (vec![1, 2], vec![]));
        // a new window opened while "Workspace 2" is current joins it
        w.sync(&[3], |_| true);
        assert_eq!(w.list[1].wins, vec![3]);
        assert_eq!(w.hidden(), vec![1, 2]);
        assert_eq!(w.switch(0, |_| true), (vec![3], vec![1, 2]));
        assert_eq!(w.switch(0, |_| true), (vec![], vec![]));
    }
    #[test]
    fn closed_windows_leave_hidden_ones_stay() {
        let mut w = Workspaces::new(&[]);
        assert_eq!(w.names(), vec!["Main".to_string()]);
        w.sync(&[1, 2], |_| true);
        let b = w.add();
        w.switch(b, |_| true);
        // 1 and 2 are hidden (not in the visible list) but still exist: they stay in Main
        w.sync(&[], |h| h != 2);
        assert_eq!(w.list[0].wins, vec![1]);
    }
    #[test]
    fn a_window_closed_to_the_tray_stays_closed() {
        let mut w = Workspaces::new(&["Main".into(), "B".into()]);
        w.sync(&[1, 2], |_| true);
        // 2 is in the tray: it exists but is not on screen
        assert_eq!(w.switch(1, |h| h != 2), (vec![1], vec![]));
        assert_eq!(w.hidden(), vec![1]);
        assert_eq!(w.switch(0, |_| true), (vec![], vec![1]));
        // a hidden window that showed itself is no longer ours to show
        w.switch(1, |_| true);
        assert!(!w.sync(&[], |_| true));
        assert!(w.sync(&[1], |_| true));
        assert_eq!(w.hidden(), vec![2]);
    }
    #[test]
    fn delete_never_closes_windows() {
        let mut w = Workspaces::new(&["Main".into(), "AIVA".into()]);
        w.sync(&[1], |_| true);
        w.switch(1, |_| true);
        w.sync(&[5], |_| true);
        w.switch(0, |_| true);
        let show = w.remove(1);
        assert_eq!(show, vec![5]);
        assert_eq!(w.list.len(), 1);
        assert_eq!(w.list[0].wins, vec![1, 5]);
        assert!(w.remove(0).is_empty()); // the last one stays
    }
}
