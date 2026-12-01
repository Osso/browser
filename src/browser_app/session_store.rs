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
