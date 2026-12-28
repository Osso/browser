//! Reopens tabs with the experimental Osso engine, and with WebKit again.

use gpui_kit::{Context, Window};

use super::tab_lifecycle::ViewLifecycle;
use super::{Browser, TabState, is_internal_url};
use crate::engine::{Command, TabId, osso};

impl TabState {
    pub(super) fn is_osso(&self) -> bool {
        self.view == ViewLifecycle::Osso
    }

    fn can_use_osso(&self) -> bool {
        let is_web = self.url.starts_with("https://") || self.url.starts_with("http://");
        osso::is_available() && is_web && !is_internal_url(&self.url)
    }
}

impl Browser {
    /// Which engine the menu offers for these tabs. `None` if no tab can change.
    pub(super) fn offered_engine(&self, ids: &[TabId]) -> Option<bool> {
        let mut tabs = ids.iter().filter_map(|id| self.tabs.get(id));
        if tabs.clone().any(TabState::is_osso) {
            return Some(false);
        }
        tabs.any(TabState::can_use_osso).then_some(true)
    }

    pub(super) fn reopen_with_engine(
        &mut self,
        ids: &[TabId],
        osso: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for &id in ids {
            let Some(tab) = self.tabs.get(&id) else {
                continue;
            };
            if tab.is_osso() == osso || (osso && !tab.can_use_osso()) {
                continue;
            }
            if osso {
                self.reopen_with_osso(id, window, cx);
            } else {
                self.mark_tab_unloaded(id);
                self.wake_tab(id, window, cx);
            }
            if id == self.active {
                let covered = self.covers_page_surface(id);
                self.page
                    .update(cx, |page, cx| page.activate(id, covered, cx));
                self.focus_content(window, cx);
            }
        }
        cx.notify();
    }

    fn reopen_with_osso(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        // The engine keeps the WebKit session of a tab only from its view.
        self.wake_tab(id, window, cx);
        if id == self.active {
            self.close_find_bar(window, cx);
            self.close_logins(cx);
            self.script_dialog = None;
        }
        self.mark_tab_unloaded(id);
        self.finish_unload(id);
        self.update_tab(id, |tab| {
            tab.view = ViewLifecycle::Osso;
            tab.clear_media_playback();
        });
        let url = self.tabs[&id].url.clone();
        self.engine.send(Command::OpenOsso { tab: id, url });
    }
}
