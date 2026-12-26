//! How many notifications wait unread in Windows' own notification centre (G1, small form), the words of new ones for
//! login codes, and Snipping Tool's own one that the bar's picture makes useless; the centre itself is Windows' own. Takes some ms: call it on a
//! worker.
use crate::util::data_dir;
use std::sync::Mutex;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::NotificationKinds;

fn seen_path() -> std::path::PathBuf {
    data_dir().join("notifications-seen.json")
}

/// 100 ns ticks since 1601, like the notifications' own times.
fn now_ticks() -> i64 {
    let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64
}

static SEEN: Mutex<Option<i64>> = Mutex::new(None);

fn seen() -> i64 {
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    *g.get_or_insert_with(|| std::fs::read_to_string(seen_path()).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0))
}

/// The user opened the notification centre: what is there now is read.
pub fn mark_seen() {
    let t = now_ticks();
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
    std::thread::spawn(move || {
        let _ = crate::util::write_atomic(&seen_path(), t.to_string().as_bytes());
    });
}

/// The number of unread notifications. None: Windows does not let this app count them (Settings > Privacy >
/// Notifications), or not on this Windows.
pub fn unread() -> Option<u32> {
    let l = UserNotificationListener::Current().ok()?;
    if l.GetAccessStatus().ok()? != UserNotificationListenerAccessStatus::Allowed {
        return None;
    }
    let list = l.GetNotificationsAsync(NotificationKinds::Toast).ok()?.get().ok()?;
    let since = seen();
    Some(list.into_iter().filter(|n| n.CreationTime().is_ok_and(|t| t.UniversalTime > since)).count() as u32)
}

/// Ask Windows for the right to count (the user turned the mark on). Windows may show its own question.
pub fn ask() -> bool {
    UserNotificationListener::Current().and_then(|l| l.RequestAccessAsync()).and_then(|op| op.get()).is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed)
}

/// One notification in Windows' centre, as the bar shows it: who sent it and its words.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u32,
    pub app: String,
    /// the lines of its text (the first is its title)
    pub lines: Vec<String>,
    /// 100 ns ticks since 1601
    pub time: i64,
}

/// The notifications that came after `since` (ticks), oldest first. None: Windows does not let this app read them.
/// Takes some ms: call it on a worker, with COM.
pub fn since(since: i64) -> Option<Vec<Toast>> {
    use windows::UI::Notifications::KnownNotificationBindings;
    let l = UserNotificationListener::Current().ok()?;
    if l.GetAccessStatus().ok()? != UserNotificationListenerAccessStatus::Allowed {
        return None;
    }
    let list = l.GetNotificationsAsync(NotificationKinds::Toast).ok()?.get().ok()?;
    let generic = KnownNotificationBindings::ToastGeneric().ok()?;
    let mut out = vec![];
    for n in list {
        let Ok(t) = n.CreationTime().map(|t| t.UniversalTime) else { continue };
        if t <= since {
            continue;
        }
        let app = n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_default();
        let lines: Vec<String> = n
            .Notification()
            .and_then(|x| x.Visual())
            .and_then(|v| v.GetBinding(&generic))
            .and_then(|b| b.GetTextElements())
            .map(|els| els.into_iter().filter_map(|e| e.Text().ok().map(|s| s.to_string())).filter(|s| !s.trim().is_empty()).collect())
            .unwrap_or_default();
        out.push(Toast { id: n.Id().unwrap_or(0), app, lines, time: t });
    }
    out.sort_by_key(|x| x.time);
    Some(out)
}

/// Snipping Tool's own "Screenshot copied" goes away, for the ones that came after `since` (ticks): the bar shows the
/// picture itself (Sajjad 2026-12-26). True: there was one. No other app's notification is ever touched.
pub fn drop_snip(since: i64) -> bool {
    let Ok(l) = UserNotificationListener::Current() else { return false };
    if l.GetAccessStatus().ok() != Some(UserNotificationListenerAccessStatus::Allowed) {
        return false;
    }
    let Ok(list) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|op| op.get()) else { return false };
    let mut gone = false;
    for n in list {
        let snip = n.AppInfo().and_then(|a| a.AppUserModelId()).is_ok_and(|id| id.to_string().starts_with("Microsoft.ScreenSketch_"));
        if snip && n.CreationTime().is_ok_and(|t| t.UniversalTime > since) {
            gone |= n.Id().and_then(|id| l.RemoveNotification(id)).is_ok();
        }
    }
    gone
}

/// Now, in the notifications' own ticks.
pub fn ticks_now() -> i64 {
    now_ticks()
}
