//! One debounced session writer for the browser's open windows.

use std::time::Duration;

use gpui_kit::*;

use super::{BrowserApp, windows};
use crate::Profile;
use crate::session::{SessionDb, WindowSession};

/// Coalesces bursts of tab changes into one database transaction.
const SAVE_DELAY: Duration = Duration::from_millis(250);

/// Opens the session database when restore is on. A failure is logged and leaves the session
/// unsaved; it never replaces the stored session.
pub(super) fn open_session(profile: &Profile) -> Option<SessionDb> {
    if !profile.prefs.borrow().bool("session.restore") {
        return None;
    }
    SessionDb::open(&profile.session_path)
        .inspect_err(|error| log::error!("open browser session: {error:#}"))
        .ok()
}

pub(crate) fn schedule_session_write(cx: &mut App) {
    let task = restore_enabled(cx).then(|| {
        let timer = cx.background_executor().timer(SAVE_DELAY);
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(write_open_windows);
        })
    });
    cx.global_mut::<BrowserApp>().session_save = task;
}

pub(super) fn write_open_windows(cx: &mut App) {
    if !restore_enabled(cx) {
        return;
    }
    let open = windows(cx)
        .into_iter()
        .filter(|window| !window.is_private())
        .filter_map(|window| window.entity());
    let snapshots = open
        .map(|browser| browser.read(cx).session_snapshot())
        .filter(|snapshot| !snapshot.tabs.is_empty())
        .collect();
    write_windows(snapshots, cx);
}

pub(super) fn write_windows(windows: Vec<WindowSession>, cx: &mut App) {
    if !windows.is_empty() {
        replace_windows(windows, cx);
    }
}

/// The user has moved every tab out of the windows that a restart restores.
pub(crate) fn forget_windows(cx: &mut App) {
    replace_windows(Vec::new(), cx);
}

fn replace_windows(windows: Vec<WindowSession>, cx: &mut App) {
    cx.global_mut::<BrowserApp>().session_save.take();
    if !restore_enabled(cx) {
        return;
    }
    let app = cx.global_mut::<BrowserApp>();
    if app.session_db.is_none() {
        // Restore was turned on after startup.
        app.session_db = open_session(&app.profile);
    }
    let Some(database) = app.session_db.as_mut() else {
        return;
    };
    if let Err(error) = database.write(windows) {
        log::error!("save browser session: {error:#}");
    }
}

pub(super) fn restore_enabled(cx: &App) -> bool {
    cx.global::<BrowserApp>()
        .profile
        .prefs
        .borrow()
        .bool("session.restore")
}

#[cfg(test)]
#[cfg(feature = "history")]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use super::open_session;
    use crate::Profile;
    use crate::containers::Containers;
    #[cfg(feature = "history")]
    use crate::history::History;
    use crate::prefs::{PrefValue, Prefs};

    fn profile(dir: &std::path::Path) -> Profile {
        Profile {
            _automation_profile: None,
            prefs: Rc::new(RefCell::new(Prefs::load(dir.join("prefs.toml")).unwrap())),
            #[cfg(feature = "history")]
            history: Rc::new(RefCell::new(
                History::open(dir.join("history.jsonl")).unwrap(),
            )),
            containers: Arc::new(Containers::default()),
            session_path: dir.join("session.sqlite"),
        }
    }

    #[test]
    fn disabled_restore_neither_reads_nor_creates_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let profile = profile(dir.path());
        let json = dir.path().join("session.json");
        std::fs::write(&json, br#"{"windows":[]}"#).unwrap();
        profile
            .prefs
            .borrow_mut()
            .set("session.restore", PrefValue::Bool(false))
            .unwrap();

        assert!(open_session(&profile).is_none());
        assert!(!profile.session_path.exists());
        assert!(json.exists());

        profile
            .prefs
            .borrow_mut()
            .set("session.restore", PrefValue::Bool(true))
            .unwrap();
        assert!(open_session(&profile).unwrap().windows().is_empty());
        assert!(profile.session_path.exists());
        assert!(!json.exists());
    }
}
