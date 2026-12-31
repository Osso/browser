//! Coordinates discarded rows with view retirement and restoration on the engine thread.

use std::collections::HashSet;
use std::time::{Duration, Instant};

#[cfg(feature = "containers")]
use gpui_kit::App;
use gpui_kit::{Context, Window};

use super::{Browser, TabState, is_internal_url};
#[cfg(feature = "containers")]
use crate::containers::ContainerId;
use crate::engine::{Command, Event, RestoredView, TabId};
#[cfg(feature = "panels")]
use crate::tabs::PanelId;

#[derive(Default, PartialEq, Eq)]
pub(super) enum ViewLifecycle {
    #[default]
    Live,
    Unloaded,
    /// The experimental Osso engine shows the page.
    Osso,
}

impl TabState {
    pub(super) fn can_unload(&self) -> bool {
        self.view == ViewLifecycle::Live && !self.keep_loaded && !self.page_stopped
    }
}

impl Browser {
    pub(super) fn set_keep_loaded(
        &mut self,
        ids: &[TabId],
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for &id in ids {
            self.update_tab(id, |tab| tab.keep_loaded = enabled);
            if enabled {
                self.wake_tab(id, window, cx);
            }
        }
        self.refresh_idle_sleep_tabs(ids.iter().copied(), cx);
        self.session_changed(cx);
        cx.notify();
    }

    pub(super) fn is_unloaded(&self, id: TabId) -> bool {
        self.tabs
            .get(&id)
            .is_some_and(|tab| tab.view == ViewLifecycle::Unloaded)
    }

    pub(super) fn can_unload(&self, ids: &[TabId]) -> bool {
        self.can_unload_targets(&self.unload_targets(ids, true))
    }

    #[cfg(feature = "panels")]
    pub(super) fn can_unload_in_bulk(&self, ids: &[TabId]) -> bool {
        self.can_unload_targets(&self.unload_targets(ids, false))
    }

    fn can_unload_targets(&self, ids: &[TabId]) -> bool {
        ids.iter().any(|&id| id != self.active)
            || (ids.contains(&self.active) && self.unload_successor(ids).is_some())
    }

    fn unload_targets(&self, ids: &[TabId], explicit: bool) -> Vec<TabId> {
        let prefs = self.prefs.borrow();
        let protect_pins = protect_pinned(
            prefs.bool("tabs.pinned_no_unload"),
            prefs.bool("tabs.pinned_no_unload_explicit"),
            explicit,
        );
        ids.iter()
            .copied()
            .filter(|id| self.tabs.get(id).is_some_and(TabState::can_unload))
            .filter(|&id| !(protect_pins && self.tree.is_pinned(id)))
            .collect()
    }

    pub(super) fn unload_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.unload_targets(ids, true);
        self.run_unload(&targets, window, cx);
    }

    pub(super) fn unload_tabs_in_bulk(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.unload_targets(ids, false);
        self.run_unload(&targets, window, cx);
    }

    fn run_unload(&mut self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        if ids.contains(&self.active)
            && let Some(next) = self.unload_successor(ids)
        {
            self.select_tab(next, window, cx);
        }
        self.unload_inactive_tabs(ids, cx);
    }

    fn unload_inactive_tabs(&mut self, ids: &[TabId], cx: &mut Context<Self>) {
        for &id in ids {
            let can_unload = self.tabs.get(&id).is_some_and(TabState::can_unload);
            if id == self.active || !can_unload {
                continue;
            }
            self.mark_tab_unloaded(id);
            self.engine.send(Command::Unload(id));
        }
        self.schedule_idle_sleep(cx);
    }

    pub(super) fn mark_tab_unloaded(&mut self, id: TabId) {
        self.cancel_passkey_chooser_for(id);
        self.suspend_idle_sleep_tab(id);
        self.update_tab(id, |tab| {
            tab.view = ViewLifecycle::Unloaded;
            tab.page_stopped = false;
            tab.media_permission = None;
            tab.site_connection = Default::default();
        });
    }

    pub(super) fn schedule_fold_unload(&mut self, root: TabId, cx: &mut Context<Self>) {
        let Some(delay) = self.fold_unload_delay() else {
            return;
        };
        let timer = cx.background_executor().timer(delay);
        let task = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| this.unload_folded_descendants(root, cx));
        });
        self.fold_unloads.insert(root, task);
    }

    fn fold_unload_delay(&self) -> Option<Duration> {
        let prefs = self.prefs.borrow();
        prefs.bool("tabs.discard_folded").then(|| {
            fold_delay(
                prefs.int("tabs.discard_folded_delay") as u64,
                prefs.str("tabs.discard_folded_delay_unit"),
            )
        })
    }

    fn unload_folded_descendants(&mut self, root: TabId, cx: &mut Context<Self>) {
        self.fold_unloads.remove(&root);
        if self.fold_unload_delay().is_none() || !self.tree.is_folded(root) {
            return;
        }
        let descendants = self.tree.branch(root);
        let Some(children) = descendants.get(1..) else {
            return;
        };
        let targets = self.unload_targets(children, false);
        self.unload_inactive_tabs(&targets, cx);
        cx.notify();
    }

    pub(super) fn folded_before_policy_change(&self) -> Option<HashSet<TabId>> {
        self.fold_unload_delay()
            .map(|_| self.tree.folded_parents().collect())
    }

    pub(super) fn schedule_changed_folds(
        &mut self,
        previous: Option<HashSet<TabId>>,
        cx: &mut Context<Self>,
    ) {
        let Some(previous) = previous else { return };
        self.fold_unloads.retain(|&id, _| self.tree.is_folded(id));
        let new_folds: Vec<_> = self
            .tree
            .folded_parents()
            .filter(|id| !previous.contains(id))
            .collect();
        for id in new_folds {
            self.schedule_fold_unload(id, cx);
        }
    }

    #[cfg(feature = "panels")]
    pub(super) fn collapse_tab_branches(&mut self, panel: PanelId, cx: &mut Context<Self>) {
        let previous = self.folded_before_policy_change();
        self.tree.collapse_inactive(panel, self.active);
        self.schedule_changed_folds(previous, cx);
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
        if id != self.active {
            tab.background_since = Some(Instant::now());
        }
        let has_document = !tab.url.is_empty() && !is_internal_url(&tab.url);
        let url = has_document.then(|| tab.url.clone());
        tab.retain_favicon_for = url.clone();
        self.engine.send(Command::Wake {
            tab: id,
            url,
            muted: tab.muted,
            restored,
        });
        if tab.cli_owner.is_some() {
            self.engine.send(Command::EnableAgentDialogs(id));
        }
        self.refresh_idle_sleep_tabs([id], cx);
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
            #[cfg(feature = "containers")]
            container: tab.container.clone(),
            history: tab.session_history.clone(),
            session_storage: tab.session_storage.clone(),
        }))
    }

    #[cfg(feature = "containers")]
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
        let container = self.containers.route(Some(&tab.url), container);
        let container = container.filter(|_| !self.private);
        if tab.container != container {
            tab.container = container;
            tab.session_history = None;
            tab.session_storage = None;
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
            tab.capturing = false;
            tab.login_eligible = false;
        });
    }

    pub(super) fn is_retired_view_event(&self, event: &Event) -> bool {
        match *event {
            Event::Title { tab, .. }
            | Event::Uri { tab, .. }
            | Event::Loading { tab, .. }
            | Event::SiteConnection { tab, .. }
            | Event::PageStopped { tab }
            | Event::PageStarted { tab }
            | Event::Audio { tab, .. }
            | Event::MediaCapture { tab, .. }
            | Event::Favicon { tab, .. }
            | Event::Navigation { tab, .. }
            | Event::SessionHistory { tab, .. }
            | Event::SessionStorage { tab, .. }
            | Event::PageContextMenu { tab, .. }
            | Event::OssoContextMenu { tab }
            | Event::ScriptDialog { tab, .. }
            | Event::MediaPermission { tab, .. }
            | Event::PasskeyChooser { tab, .. }
            | Event::PasskeyMissing { tab, .. }
            | Event::PageCopiedText { tab, .. }
            | Event::Cursor { tab, .. }
            | Event::OpenInlineLogins { tab, .. }
            | Event::LoginEligibility { tab, .. } => self.is_unloaded(tab),
            _ => false,
        }
    }
}

fn protect_pinned(protect: bool, explicit_protection: bool, explicit: bool) -> bool {
    protect && (!explicit || explicit_protection)
}

fn fold_delay(value: u64, unit: &str) -> Duration {
    match unit {
        "min" => Duration::from_secs(value * 60),
        "sec" => Duration::from_secs(value),
        _ => Duration::from_millis(value),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{TabState, ViewLifecycle, fold_delay, protect_pinned};

    #[test]
    fn keep_loaded_prevents_unloading_until_cleared() {
        let mut tab = TabState::default();
        assert!(tab.can_unload());
        tab.keep_loaded = true;
        assert!(!tab.can_unload());
        tab.keep_loaded = false;
        assert!(tab.can_unload());
        tab.view = ViewLifecycle::Unloaded;
        assert!(!tab.can_unload());
    }

    #[test]
    fn pin_protection_distinguishes_explicit_and_bulk_unload() {
        assert!(!protect_pinned(false, true, true));
        assert!(protect_pinned(true, false, false));
        assert!(!protect_pinned(true, false, true));
        assert!(protect_pinned(true, true, true));
    }

    #[test]
    fn fold_unload_timers_interpret_the_configured_unit() {
        assert_eq!(fold_delay(0, "sec"), Duration::ZERO);
        assert_eq!(fold_delay(350, "ms"), Duration::from_millis(350));
        assert_eq!(fold_delay(4, "sec"), Duration::from_secs(4));
        assert_eq!(fold_delay(2, "min"), Duration::from_secs(120));
    }
}
