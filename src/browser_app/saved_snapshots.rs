//! Browser-wide snapshot capture and scheduling.

mod restore;
mod viewer;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result};
use chrono::Utc;
use gpui_kit::*;

use super::{BrowserApp, windows};
use crate::session::WindowSession;
use crate::snapshots::{self, Limit, Snapshot, Store, TabKey};

pub(super) struct ViewerWindow {
    handle: AnyWindowHandle,
    view: WeakEntity<viewer::Viewer>,
}

pub(crate) fn open_viewer(source: WindowId, cx: &mut App) -> Result<()> {
    if let Some(viewer) = cx.global::<BrowserApp>().snapshot_viewer.as_ref()
        && let Some(view) = viewer.view.upgrade()
    {
        let activated = viewer.handle.update(cx, |_, window, cx| {
            view.update(cx, |viewer, cx| viewer.reopen(source, cx));
            window.activate_window();
        });
        if activated.is_ok() {
            return Ok(());
        }
    }
    let mut options = crate::browser_window_options(cx);
    options.titlebar.as_mut().expect("browser titlebar").title = Some("Saved snapshots".into());
    let (handle, view) = gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| viewer::Viewer::new(source, window, cx))
    })
    .context("Open saved snapshots")?;
    cx.global_mut::<BrowserApp>().snapshot_viewer = Some(ViewerWindow {
        handle,
        view: view.downgrade(),
    });
    Ok(())
}

pub(super) fn store(cx: &App) -> Store {
    Store::beside_session(&cx.global::<BrowserApp>().profile.session_path)
}

pub(crate) fn capture(automatic: bool, cx: &mut App) -> Result<Option<PathBuf>> {
    let Some(snapshot) = collect_normal_windows(automatic, cx) else {
        return Ok(None);
    };
    let store = store(cx);
    if is_redundant(&snapshot, &store)? {
        return Ok(None);
    }
    let path = store.write_capture(&snapshot)?;
    log::info!("Saved snapshot (automatic={automatic}): {}", path.display());
    notify_viewer(path.clone(), cx);
    notify_sidebars(cx);
    finish_capture(&snapshot, &store, cx)?;
    Ok(Some(path))
}

fn finish_capture(snapshot: &Snapshot, store: &Store, cx: &App) -> Result<()> {
    let prefs = cx.global::<BrowserApp>().profile.prefs.borrow();
    let prune = store
        .prune(Limit::read(&prefs), snapshot.created)
        .context("Snapshot saved; retention failed");
    let export = if prefs.bool("snapshots.auto_export") {
        snapshots::export_auto(snapshot, &prefs).context("Snapshot saved; automatic export failed")
    } else {
        Ok(())
    };
    prune.and(export)
}

fn collect_normal_windows(automatic: bool, cx: &App) -> Option<Snapshot> {
    let normal = windows(cx)
        .into_iter()
        .filter(|window| !window.is_private());
    let saved: Vec<_> = normal
        .filter_map(|window| window.entity())
        .map(|browser| browser.read(cx).session_snapshot())
        .filter(|window| !window.tabs.is_empty())
        .collect();
    if saved.is_empty() {
        return None;
    }
    let profile = &cx.global::<BrowserApp>().profile;
    let prefs = profile.prefs.borrow();
    let panels = prefs.panel_layout().panels().to_vec();
    let containers = profile
        .containers
        .entries()
        .iter()
        .map(Into::into)
        .collect();
    let mut snapshot = Snapshot::new(Utc::now(), automatic, panels, containers, saved);
    if prefs.str("tabs.pinned_position") != "panel" {
        snapshot.global_pins = pinned_tab_keys(&snapshot.windows);
    }
    Some(snapshot)
}

fn pinned_tab_keys(windows: &[WindowSession]) -> BTreeSet<TabKey> {
    windows
        .iter()
        .enumerate()
        .flat_map(|(index, window)| {
            window
                .tabs
                .iter()
                .filter(|tab| tab.pinned)
                .map(move |tab| TabKey(index, tab.id))
        })
        .collect()
}

/// An automatic capture adds nothing when the newest stored snapshot is a local
/// capture with the same content. Manual captures are always kept.
fn is_redundant(snapshot: &Snapshot, store: &Store) -> Result<bool> {
    if !snapshot.automatic {
        return Ok(false);
    }
    let entries = store.list()?;
    let Some(entry) = entries.first() else {
        return Ok(false);
    };
    let previous = store.read(&entry.path)?;
    Ok(previous.is_local_capture() && snapshot.same_content(&previous))
}

fn notify_sidebars(cx: &mut App) {
    if !cx
        .global::<BrowserApp>()
        .profile
        .prefs
        .borrow()
        .bool("snapshots.notify")
    {
        return;
    }
    let normal = windows(cx)
        .into_iter()
        .filter(|window| !window.is_private());
    for browser in normal.filter_map(|window| window.entity()) {
        browser.update(cx, |browser, cx| browser.show_snapshot_notice(cx));
    }
}

fn notify_viewer(path: PathBuf, cx: &mut App) {
    cx.defer(move |cx| {
        let view = cx
            .global::<BrowserApp>()
            .snapshot_viewer
            .as_ref()
            .and_then(|viewer| viewer.view.upgrade());
        if let Some(view) = view {
            view.update(cx, |viewer, cx| viewer.refresh_after_capture(path, cx));
        }
    });
}

pub(crate) fn schedule(cx: &mut App) {
    cx.global_mut::<BrowserApp>().snapshot_timer.take();
    let interval = snapshots::interval(&cx.global::<BrowserApp>().profile.prefs.borrow());
    let Some(interval) = interval else { return };
    let mut delay = first_delay(interval, cx);
    let executor = cx.background_executor().clone();
    let task = cx.spawn(async move |cx| {
        loop {
            executor.timer(delay).await;
            cx.update(capture_automatically);
            delay = interval;
        }
    });
    cx.global_mut::<BrowserApp>().snapshot_timer = Some(task);
}

fn capture_automatically(cx: &mut App) {
    if let Err(error) = capture(true, cx) {
        log::error!("Automatic snapshot: {error:#}");
    }
}

fn first_capture_delay(interval: Duration, elapsed: Duration) -> Duration {
    const MIN_DELAY: Duration = Duration::from_secs(60);
    let startup = interval.saturating_sub(elapsed).max(MIN_DELAY);
    startup + interval
}

fn first_delay(interval: Duration, cx: &App) -> Duration {
    let entries = match store(cx).list() {
        Ok(entries) => entries,
        Err(error) => {
            log::error!("Schedule snapshots: {error:#}");
            return first_capture_delay(interval, Duration::ZERO);
        }
    };
    let elapsed = entries
        .first()
        .and_then(|last| (Utc::now() - last.created).to_std().ok());
    first_capture_delay(interval, elapsed.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::{Snapshot, Store, TabKey, first_capture_delay, is_redundant, pinned_tab_keys};
    use crate::session::{PanelSession, TabSession, WindowSession};
    use std::collections::BTreeSet;
    use std::time::Duration;

    #[test]
    fn global_pins_distinguish_windows_with_matching_tab_ids() {
        let first = WindowSession {
            active_panel: "tabs".into(),
            active_tab: Some(7),
            panels: vec![],
            tabs: vec![
                TabSession {
                    id: 7,
                    pinned: true,
                    ..TabSession::default()
                },
                TabSession {
                    id: 8,
                    pinned: false,
                    ..TabSession::default()
                },
            ],
        };
        let mut second = first.clone();
        second.tabs[1].pinned = true;

        assert_eq!(
            pinned_tab_keys(&[first, second]),
            BTreeSet::from([TabKey(0, 7), TabKey(1, 7), TabKey(1, 8)])
        );
    }

    #[test]
    fn automatic_capture_skips_only_an_unchanged_local_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        let store = Store::beside_session(&session);
        let created = "2026-07-15T16:58:48Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        let window = WindowSession {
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
                url: "https://example.test/atlas".into(),
                ..TabSession::default()
            }],
        };
        let saved = Snapshot::new(created, false, vec![], vec![], vec![window.clone()]);
        let next_time = created + chrono::TimeDelta::minutes(1);
        let mut next = Snapshot::new(next_time, true, vec![], vec![], vec![window]);

        assert!(!is_redundant(&next, &store).unwrap());
        store.write_capture(&saved).unwrap();
        assert!(is_redundant(&next, &store).unwrap());
        next.automatic = false;
        assert!(!is_redundant(&next, &store).unwrap());
        next.automatic = true;
        next.windows[0].tabs[0].title = "Atlas".into();
        assert!(!is_redundant(&next, &store).unwrap());
        next.windows[0].tabs[0].title.clear();

        std::fs::remove_file(session.with_file_name("snapshot-profile")).unwrap();
        assert!(!is_redundant(&next, &store).unwrap());
    }

    #[test]
    fn the_first_capture_follows_the_startup_wait_and_one_full_interval() {
        let interval = Duration::from_secs(300);
        let first = |elapsed| first_capture_delay(interval, Duration::from_secs(elapsed));
        assert_eq!(first(0), Duration::from_secs(600));
        assert_eq!(first(90), Duration::from_secs(510));
        assert_eq!(first(900), Duration::from_secs(360));
    }
}
