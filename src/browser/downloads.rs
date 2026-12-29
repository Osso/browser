//! Tells the user about downloads from ordinary tabs.

use gpui_kit::{Context, Window};

use super::Browser;
use crate::engine::{TabId, downloads::Progress};

impl Browser {
    pub(super) fn update_download(
        &mut self,
        id: u64,
        name: String,
        progress: Progress,
        cx: &mut Context<Self>,
    ) {
        if progress != Progress::Running {
            self.running_downloads.remove(&id);
            self.replace_download_notice(id, name, progress, cx);
        } else if self.running_downloads.insert(id) {
            self.show_download_notice(id, name, progress, cx);
        } else {
            self.rename_download_notice(id, name, cx);
        }
    }

    /// Closes a tab that only started a download. The last tab stays open.
    pub(super) fn close_download_tab(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tree.is_pinned(tab) {
            self.close_tab_only(tab, window, cx);
        }
    }
}
