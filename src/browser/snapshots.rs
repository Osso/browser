use gpui_kit::{Context, WindowId};

use super::Browser;
use crate::browser_app::{self, saved_snapshots};

impl Browser {
    pub(super) fn create_saved_snapshot(&self, cx: &mut Context<Self>) {
        let source = self.window_controls.id;
        cx.defer(move |cx| {
            if let Err(error) = saved_snapshots::capture(false, cx) {
                Self::report_snapshot_error(source, error, cx);
            }
        });
    }

    pub(super) fn open_saved_snapshots(&self, cx: &mut Context<Self>) {
        let source = self.window_controls.id;
        cx.defer(move |cx| {
            if let Err(error) = saved_snapshots::open_viewer(source, cx) {
                Self::report_snapshot_error(source, error, cx);
            }
        });
    }

    fn report_snapshot_error(source: WindowId, error: anyhow::Error, cx: &mut gpui_kit::App) {
        let message = format!("Saved snapshots: {error:#}");
        log::error!("{message}");
        if let Some(browser) = browser_app::windows(cx)
            .into_iter()
            .find(|entry| entry.id() == source)
            .and_then(|entry| entry.entity())
        {
            browser.update(cx, |browser, cx| {
                browser.engine_error = Some(message);
                cx.notify();
            });
        }
    }
}
