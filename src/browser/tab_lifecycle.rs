//! Coordinates discarded rows with view retirement and restoration on the engine thread.

use std::collections::HashSet;

use gpui_kit::{Context, Window};

use super::{Browser, is_internal_url};
use crate::engine::{Command, Event, TabId};

#[derive(Default, PartialEq, Eq)]
pub(super) enum ViewLifecycle {
    #[default]
    Live,
    Unloaded,
}

impl Browser {
    pub(super) fn is_unloaded(&self, id: TabId) -> bool {
        self.tabs
            .get(&id)
            .is_some_and(|tab| tab.view == ViewLifecycle::Unloaded)
    }

    pub(super) fn can_unload(&self, ids: &[TabId]) -> bool {
        ids.iter()
            .any(|&id| id != self.active && !self.is_unloaded(id))
            || (ids.contains(&self.active) && self.unload_successor(ids).is_some())
    }

    pub(super) fn unload_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.contains(&self.active)
            && let Some(next) = self.unload_successor(ids)
        {
            self.select_tab(next, window, cx);
        }
        for &id in ids {
            if id == self.active || self.is_unloaded(id) {
                continue;
            }
            self.update_tab(id, |tab| tab.view = ViewLifecycle::Unloaded);
            self.engine.send(Command::Unload(id));
        }
    }

    fn unload_successor(&self, ids: &[TabId]) -> Option<TabId> {
        let targets: HashSet<_> = ids.iter().copied().collect();
        let eligible = |id| !targets.contains(&id);
        self.tree
            .successor(self.active, self.active_panel, |id| {
                eligible(id) && !self.is_unloaded(id)
            })
            .or_else(|| {
                self.tree
                    .successor(self.active, self.active_panel, eligible)
            })
    }

    /// Queues view creation before activation or an explicit reload.
    pub(super) fn wake_tab(&mut self, id: TabId) -> bool {
        let Some(tab) = self
            .tabs
            .get_mut(&id)
            .filter(|tab| tab.view == ViewLifecycle::Unloaded)
        else {
            return false;
        };
        tab.view = ViewLifecycle::Live;
        let has_document = !tab.url.is_empty() && !is_internal_url(&tab.url);
        let url = has_document.then(|| tab.url.clone());
        tab.retain_favicon_for = url.clone();
        self.engine.send(Command::Wake {
            tab: id,
            url,
            muted: tab.muted,
        });
        true
    }

    pub(super) fn finish_unload(&mut self, id: TabId) {
        if !self.is_unloaded(id) {
            return;
        }
        self.update_tab(id, |tab| {
            tab.playing = false;
            tab.loading = false;
            tab.login_eligible = false;
        });
    }

    pub(super) fn is_retired_view_event(&self, event: &Event) -> bool {
        match *event {
            Event::Title { tab, .. }
            | Event::Uri { tab, .. }
            | Event::Loading { tab, .. }
            | Event::Audio { tab, .. }
            | Event::Favicon { tab, .. }
            | Event::Navigation { tab, .. }
            | Event::Cursor { tab, .. }
            | Event::LoginEligibility { tab, .. } => self.is_unloaded(tab),
            _ => false,
        }
    }
}
