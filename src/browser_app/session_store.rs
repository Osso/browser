//! One debounced session writer for the browser's open windows.

use std::time::Duration;

use gpui_kit::*;

use super::{BrowserApp, windows};
use crate::Profile;
use crate::session::{SessionFile, WindowSession};

const SAVE_DELAY: Duration = Duration::from_millis(1500);

pub(super) fn read_windows(profile: &Profile) -> Vec<WindowSession> {
    if !profile.prefs.borrow().bool("session.restore") {
        return Vec::new();
    }
    match SessionFile::read(&profile.session_path) {
        Ok(saved) => saved.map_or_else(Vec::new, |file| file.windows),
        Err(error) => {
            log::error!("read browser session: {error:#}");
            Vec::new()
        }
    }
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
    cx.global_mut::<BrowserApp>().session_save.take();
    if windows.is_empty() || !restore_enabled(cx) {
        return;
    }
    let path = &cx.global::<BrowserApp>().profile.session_path;
    if let Err(error) = (SessionFile { windows }).write(path) {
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
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::rc::Rc;
    use std::sync::Arc;

    use super::read_windows;
    use crate::Profile;
    use crate::containers::Containers;
    use crate::history::History;
    use crate::prefs::Prefs;
    use crate::session::{PanelSession, SessionFile, TabSession, WindowSession};

    #[test]
    fn truncated_session_restores_no_windows_and_preserves_file() {
        let dir = tempfile::tempdir().unwrap();
        let profile = Profile {
            _automation_profile: None,
            prefs: Rc::new(RefCell::new(
                Prefs::load(dir.path().join("prefs.toml")).unwrap(),
            )),
            history: Rc::new(RefCell::new(
                History::open(dir.path().join("history.jsonl")).unwrap(),
            )),
            containers: Arc::new(Containers::default()),
            session_path: dir.path().join("session.json"),
        };
        let saved = SessionFile {
            windows: vec![WindowSession {
                active_panel: "tabs".into(),
                active_tab: Some(1),
                panels: vec![PanelSession {
                    id: "tabs".into(),
                    active_tab: Some(1),
                    hidden: false,
                }],
                tabs: vec![TabSession {
                    id: 1,
                    panel: "tabs".into(),
                    url: "https://example.org/research".into(),
                    title: "Research".into(),
                    ..TabSession::default()
                }],
            }],
        };
        saved.write(&profile.session_path).unwrap();
        assert_eq!(read_windows(&profile), saved.windows);

        let mut truncated = fs::read(&profile.session_path).unwrap();
        assert_eq!(truncated.pop(), Some(b'}'));
        fs::write(&profile.session_path, &truncated).unwrap();

        assert!(read_windows(&profile).is_empty());
        assert_eq!(fs::read(&profile.session_path).unwrap(), truncated);
    }
}
