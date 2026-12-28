//! What programs have told the user through the notifications of Windows.
//!
//! Windows keeps them although Explorer, which shows them, is not there. It takes a moment to answer, so none of this is
//! for the thread of a window. It only tells programs of the Store when there is a new one, but it writes down the time
//! of the last one of each program, and that can be waited for.

use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus as Access};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use crate::reg;
use std::collections::HashSet;
use std::time::Duration;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::core::Result;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notice {
    pub id: u32,
    /// The name of the program, and how Windows knows it.
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub text: String,
    /// In tenths of a microsecond since 1601, as Windows counts.
    pub time: i64,
}

pub const MINUTE: i64 = 60 * 10_000_000;

pub fn now() -> i64 {
    let t = unsafe { GetSystemTimeAsFileTime() };
    (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64
}

fn listener() -> Result<Option<UserNotificationListener>> {
    let listener = UserNotificationListener::Current()?;
    let allowed = match listener.GetAccessStatus()? {
        Access::Unspecified => listener.RequestAccessAsync()?.join()? == Access::Allowed,
        status => status == Access::Allowed,
    };
    Ok(allowed.then_some(listener))
}

fn notice(from: &UserNotification) -> Result<Notice> {
    let app = from.AppInfo()?;
    let visual = from.Notification()?.Visual()?;
    // Older programs use other shapes.
    let binding = visual.GetBinding(&KnownNotificationBindings::ToastGeneric()?).or_else(|_| visual.Bindings()?.GetAt(0))?;
    let texts = binding.GetTextElements()?;
    let mut lines = (0..texts.Size()?).filter_map(|i| Some(texts.GetAt(i).ok()?.Text().ok()?.to_string_lossy().trim().to_owned())).filter(|t| !t.is_empty());
    Ok(Notice {
        id: from.Id()?,
        app: app.DisplayInfo().and_then(|d| d.DisplayName()).map(|n| n.to_string_lossy()).unwrap_or_default(),
        aumid: app.AppUserModelId().map(|n| n.to_string_lossy()).unwrap_or_default(),
        title: lines.next().unwrap_or_default(),
        text: lines.collect::<Vec<_>>().join("\n"),
        time: from.CreationTime()?.universal_time,
    })
}

/// Those there are now, the last one first. `None` when Windows does not let them be seen.
pub fn read() -> Result<Option<Vec<Notice>>> {
    // To see how they look without anybody's: one in each line, with its program, title, text, age in
    // minutes and, if it has one, the identifier of the program.
    if cfg!(debug_assertions)
        && let Ok(text) = std::fs::read_to_string(crate::log::data_dir().join("notices.txt"))
    {
        return Ok(Some(made_up(&text)));
    }
    let Some(listener) = listener()? else { return Ok(None) };
    let all = listener.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    // One that cannot be read does not hide the others.
    let mut found: Vec<Notice> = (0..all.Size()?).filter_map(|i| notice(&all.GetAt(i).ok()?).ok()).filter(|n| !n.title.is_empty() || !n.text.is_empty()).collect();
    found.sort_by_key(|n| std::cmp::Reverse(n.time));
    Ok(Some(found))
}

fn made_up(text: &str) -> Vec<Notice> {
    let one = |(i, line): (usize, &str)| {
        let mut parts = line.split('|').map(str::to_owned);
        let (app, title, text) = (parts.next()?, parts.next()?, parts.next()?);
        let age: i64 = parts.next()?.trim().parse().ok()?;
        let aumid = parts.next().unwrap_or_else(|| app.clone());
        Some(Notice { id: i as u32, aumid, app, title, text, time: now() - age * MINUTE })
    };
    text.lines().enumerate().filter_map(one).collect()
}

/// Where Windows writes down what each program may do, and when it told something for the last time.
const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";

/// Whether the user lets a program show what it tells over the others, in the settings of Windows.
fn may_be_seen(aumid: &str) -> bool {
    let allowed = |name: &str| reg::dword(reg::HKCU, &format!(r"{SETTINGS}\{aumid}"), name) != Some(0);
    allowed("ShowBanner") && allowed("Enabled")
}

/// Waits for new ones, for as long as the program runs, and gives those that may be seen, the last one at the end.
pub fn watch(mut told: impl FnMut(Vec<Notice>)) {
    let all = || read().inspect_err(|e| crate::log!("notices: {e}")).ok().flatten();
    let mut known: Option<HashSet<u32>> = None;
    loop {
        // It begins to listen before reading, so that nothing is lost in between.
        let Some(change) = reg::Change::of(reg::HKCU, SETTINGS) else {
            crate::log!("notices: Windows does not tell when there are new ones");
            return;
        };
        // Windows writes it down a little before giving it.
        for pause in [0, 120, 500] {
            std::thread::sleep(Duration::from_millis(if known.is_some() { pause } else { 0 }));
            let Some(now) = all() else { continue };
            let fresh: Vec<Notice> = match &known {
                Some(known) => now.iter().rev().filter(|n| !known.contains(&n.id)).cloned().collect(),
                None => Vec::new(),
            };
            known = Some(now.iter().map(|n| n.id).collect());
            if !fresh.is_empty() {
                told(fresh.into_iter().filter(|n| may_be_seen(&n.aumid)).collect());
            }
        }
        change.wait();
    }
}

pub fn remove(id: u32) -> Result<()> {
    listener()?.map_or(Ok(()), |l| l.RemoveNotification(id))
}

pub fn clear() -> Result<()> {
    listener()?.map_or(Ok(()), |l| l.ClearNotifications())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_make_notices() {
        let all = made_up("Mail|Ana|See you at 6|5\nbroken\nCalendar|Dentist||90");
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].app.as_str(), all[0].title.as_str(), all[1].text.as_str()), ("Mail", "Ana", ""));
        assert_eq!((all[0].time - all[1].time + MINUTE / 2) / MINUTE, 85);
    }
}
