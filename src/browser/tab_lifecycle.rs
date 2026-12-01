//! Coordinates discarded rows with view retirement and restoration on the engine thread.

use std::collections::HashSet;

use gpui_kit::{App, Context, Window};

use super::{Browser, is_internal_url};
use crate::containers::ContainerId;
use crate::engine::{Command, Event, RestoredView, TabId};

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
    pub(super) fn wake_tab(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_unloaded(id) {
            return false;
        }
        let restored = match self.prepare_restored_view(id, window, cx) {
            Ok(restored) => restored,
            Err(error) => {
                self.engine_error = Some(format!("restore tab {id} surface: {error:#}"));
                cx.notify();
                return true;
            }
        };
        let tab = self.tabs.get_mut(&id).expect("unloaded tab exists");
        tab.view = ViewLifecycle::Live;
        let has_document = !tab.url.is_empty() && !is_internal_url(&tab.url);
        let url = has_document.then(|| tab.url.clone());
        tab.retain_favicon_for = url.clone();
        self.engine.send(Command::Wake {
            tab: id,
            url,
            muted: tab.muted,
            restored,
        });
        true
    }

    fn prepare_restored_view(
        &self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Option<RestoredView>> {
        if self.page.read(cx).has_tab_surface(id) {
            return Ok(None);
        }
        let tab = &self.tabs[&id];
        let surface = self.page.update(cx, |page, _| page.add_tab(id, window))?;
        Ok(Some(RestoredView {
            window: self.window_controls.id,
            surface,
            container: tab.container.clone(),
            history: tab.session_history.clone(),
        }))
    }

    pub(super) fn set_unopened_container(
        &mut self,
        id: TabId,
        container: Option<ContainerId>,
        cx: &App,
    ) -> bool {
        if self.page.read(cx).has_tab_surface(id) {
            return false;
        }
        let Some(tab) = self.tabs.get_mut(&id) else {
            return false;
        };
        let container = self.containers.assigned(&tab.url).cloned().or(container);
        if tab.container != container {
            tab.container = container;
            tab.session_history = None;
        }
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
            | Event::SessionHistory { tab, .. }
            | Event::Cursor { tab, .. }
            | Event::LoginEligibility { tab, .. } => self.is_unloaded(tab),
            _ => false,
        }
    }
}
