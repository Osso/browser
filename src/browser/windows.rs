//! Window lifecycle, live tab transfers and per-window session snapshots.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use anyhow::{Context as _, Result};
use gpui_kit::*;

use super::window_picker::WindowPicker;
use super::{Browser, NewWindow, SidebarView, TabState, ViewLifecycle, is_internal_url};
use crate::browser_app::{self, BrowserWindow, StartWindow};
use crate::containers::ContainerId;
use crate::engine::{Command, Event, TabId, downloads::Progress};
use crate::presenter::WaylandObject;
use crate::session::WindowSession;
use crate::tabs::{Drop, PanelId, Placement, TabTree};

pub(super) struct WindowControls {
    pub(super) id: WindowId,
    pub(super) picker: WindowPicker,
    /// The last title set on the native window.
    pub(super) title: String,
}

impl WindowControls {
    pub(super) fn new(window: &Window, cx: &mut Context<Browser>) -> Self {
        Self {
            id: window.window_handle().window_id(),
            picker: WindowPicker::new(cx),
            title: String::new(),
        }
    }
}

struct Transfer {
    remaining: TabTree,
    incoming: TabTree,
    ids: Vec<TabId>,
    active: Option<TabId>,
    successor: Option<TabId>,
}

impl Transfer {
    /// Splits the moved tabs from `tree`. When the active tab leaves, the
    /// successor is the next remaining tab in the shown panel, else the first one left.
    fn plan(tree: &TabTree, active: TabId, shown: PanelId, ids: &[TabId]) -> Option<Self> {
        let ids = tree.window_move_ids(ids);
        if ids.is_empty() {
            return None;
        }
        let active = ids.contains(&active).then_some(active);
        let mut remaining = tree.clone();
        let incoming = remaining.detach_tabs(&ids);
        let moved: HashSet<_> = ids.iter().copied().collect();
        let successor = active
            .and_then(|tab| tree.successor(tab, shown, |id| !moved.contains(&id)))
            .or_else(|| remaining.ids().next());
        Some(Self {
            remaining,
            incoming,
            ids,
            active,
            successor,
        })
    }
}

impl Browser {
    pub(super) fn queue_view_open(
        &self,
        tab: TabId,
        #[cfg(feature = "containers")] container: Option<ContainerId>,
        #[cfg(not(feature = "containers"))] _container: Option<ContainerId>,
        surface: WaylandObject,
    ) {
        self.engine.send(Command::Open {
            window: self.window_controls.id,
            tab,
            #[cfg(feature = "containers")]
            container,
            surface,
        });
    }

    pub(super) fn start_window(
        &mut self,
        start: StartWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.subscribe_controls(window, cx);
        self.subscribe_native_close(window, cx);
        match start {
            StartWindow::Blank | StartWindow::PrivateBlank => {
                self.open_tab(self.active_panel, Placement::PanelStart, None, window, cx)
            }
            StartWindow::Empty | StartWindow::PrivateEmpty => return,
            StartWindow::Restore(saved) => self.restore_window(saved, window, cx),
        }
        self.fill_empty_panels(window, cx);
    }

    fn subscribe_native_close(&self, window: &Window, cx: &Context<Self>) {
        let browser = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            if let Some(browser) = browser.upgrade() {
                let snapshot = browser.read(cx).snapshot_for_close(cx);
                browser_app::prepare_close(window.window_handle().window_id(), snapshot, cx);
            }
            true
        });
    }

    pub(super) fn new_window_action(
        &mut self,
        _: &NewWindow,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_new_window(StartWindow::Blank, cx, |_, _, _, _| Ok(()));
    }

    pub(super) fn with_new_window(
        &self,
        start: StartWindow,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, &BrowserWindow, &mut Window, &mut Context<Self>) -> Result<()>
        + 'static,
    ) {
        let source_id = self.window_controls.id;
        cx.spawn(async move |this, cx| {
            let result = Self::open_destination(source_id, start, apply, cx).await;
            if let Err(error) = result
                && let Err(closed) =
                    this.update(cx, |browser, cx| browser.report_window_error(error, cx))
            {
                log::error!("window request lost its source: {closed:#}");
            }
        })
        .detach();
    }

    async fn open_destination(
        source_id: WindowId,
        start: StartWindow,
        apply: impl FnOnce(&mut Self, &BrowserWindow, &mut Window, &mut Context<Self>) -> Result<()>,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        let target = browser_app::open_browser_window(start, cx).await?;
        cx.update(|cx| {
            let result = browser_app::window_by_id(source_id, cx).and_then(|source| {
                source.update(cx, |browser, window, cx| {
                    apply(browser, &target, window, cx)
                })?
            });
            if result.is_err() {
                target.update(cx, |browser, window, cx| {
                    browser.close_browser_window(window, cx)
                })?;
            }
            result
        })
    }

    pub(super) fn window_title(&self) -> String {
        let panel = self.active_auxiliary_panel().map_or_else(
            || match self.sidebar_view {
                SidebarView::Tabs => self.panel(self.active_panel).name.clone(),
                #[cfg(feature = "bookmarks")]
                SidebarView::Bookmarks => "Bookmarks".into(),
                SidebarView::History => "History".into(),
            },
            |panel| panel.name,
        );
        let page = self
            .tabs
            .get(&self.active)
            .map_or("", |tab| tab.display_title().as_ref());
        let title = crate::settings::window_title(&self.prefs.borrow(), &panel, page);
        if self.private {
            format!("Private window — {title}")
        } else {
            title
        }
    }

    pub(super) fn sync_window(&mut self, window: &mut Window) {
        let title = self.window_title();
        if title != self.window_controls.title {
            window.set_window_title(&title);
            self.window_controls.title = title;
        }
    }

    #[cfg(feature = "history")]
    pub(crate) fn refresh_visible_history(&self, cx: &mut Context<Self>) {
        self.history_panel
            .update(cx, |panel, cx| panel.refresh_if_visible(cx));
    }

    pub(crate) fn refresh_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "panels")]
        self.leave_missing_panels(window, cx);
        #[cfg(not(feature = "panels"))]
        let _ = window;
        self.refresh_idle_sleep_pref(cx);
        if self.apply_tree_limit() {
            self.session_changed(cx);
        }
        self.config_page.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub(crate) fn owns_event(&self, event: &Event, cx: &App) -> bool {
        match event {
            Event::Opened { opener, .. } => self.tabs.contains_key(opener),
            Event::Closed(tab) => self.page.read(cx).has_tab_surface(*tab),
            // The window that shows the running download also gets its result.
            Event::Download { id, .. } if self.running_downloads.contains(id) => true,
            Event::Download { tab, progress, .. } => {
                *progress == Progress::Running && self.tabs.contains_key(tab)
            }
            Event::CloseRequested(tab)
            | Event::BlankTabDownloaded(tab)
            | Event::PrintRequested(tab)
            | Event::PrintFailed { tab, .. }
            | Event::Found { tab, .. }
            | Event::ControlledViewClosing(tab)
            | Event::Unloaded(tab)
            | Event::CliClicked { tab, .. }
            | Event::Title { tab, .. }
            | Event::Uri { tab, .. }
            | Event::Loading { tab, .. }
            | Event::SiteConnection { tab, .. }
            | Event::PageStopped { tab }
            | Event::PageStarted { tab }
            | Event::Audio { tab, .. }
            | Event::MediaCapture { tab, .. }
            | Event::MediaPlayback { tab, .. }
            | Event::Favicon { tab, .. }
            | Event::SessionHistory { tab, .. }
            | Event::SessionStorage { tab, .. }
            | Event::Navigation { tab, .. }
            | Event::PageContextMenu { tab, .. }
            | Event::OssoContextMenu { tab }
            | Event::ScriptDialog { tab, .. }
            | Event::MediaPermission { tab, .. }
            | Event::PasskeyChooser { tab, .. }
            | Event::PasskeyMissing { tab, .. }
            | Event::PageCopiedText { tab, .. }
            | Event::Cursor { tab, .. }
            | Event::OpenInlineLogins { tab, .. }
            | Event::LoginEligibility { tab, .. }
            | Event::TabSnapshot { tab, .. }
            | Event::Logins { tab, .. }
            | Event::LoginFillFinished { tab, .. } => self.tabs.contains_key(tab),
            #[cfg(feature = "containers")]
            Event::ContainerChanged { tab, .. } => self.tabs.contains_key(tab),
            Event::Failed(_) => false,
            #[cfg(any(feature = "bookmarks", feature = "history"))]
            Event::BookmarkIcon { .. } => false,
        }
    }

    pub(super) fn active_web_tab(&self) -> Option<TabId> {
        let tab = self.tabs.get(&self.active)?;
        (!tab.url.is_empty() && !is_internal_url(&tab.url)).then_some(self.active)
    }

    pub(super) fn move_tabs_to_new_window(&mut self, ids: &[TabId], cx: &mut Context<Self>) {
        if self.private {
            self.reopen_tabs_in_new_window(ids, StartWindow::PrivateEmpty, cx);
            return;
        }
        let ids = ids.to_vec();
        self.with_new_window(StartWindow::Empty, cx, move |source, target, window, cx| {
            let transfer = Transfer::plan(&source.tree, source.active, source.active_panel, &ids)
                .context("tabs closed before transfer")?;
            source.move_tabs(transfer, target, None, window, cx)
        });
    }

    pub(super) fn move_tabs_to_window(
        &mut self,
        ids: &[TabId],
        target: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(transfer) = Transfer::plan(&self.tree, self.active, self.active_panel, ids) else {
            return;
        };
        if target == self.window_controls.id {
            return;
        }
        let target = self
            .normal_window_targets(cx)
            .find(|entry| entry.id() == target);
        let result = target
            .context("destination window closed")
            .and_then(|target| self.move_tabs(transfer, &target, None, window, cx));
        if let Err(error) = result {
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn move_active_to_window_group(
        &mut self,
        group: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(destination) = self.find_window_with_group(group, cx) else {
            return;
        };
        let root = self.active;
        let branch = self.tree.branch(root);
        let Some(transfer) = Transfer::plan(&self.tree, self.active, self.active_panel, &branch)
        else {
            return;
        };
        if let Err(error) = self.move_tabs(transfer, &destination, Some((root, group)), window, cx)
        {
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn normal_window_targets(
        &self,
        cx: &App,
    ) -> impl Iterator<Item = BrowserWindow> + use<> {
        let source = self.window_controls.id;
        let normal = !self.private;
        browser_app::windows(cx)
            .into_iter()
            .filter(move |window| normal && window.id() != source && !window.is_private())
    }

    fn find_window_with_group(&self, group: TabId, cx: &App) -> Option<BrowserWindow> {
        self.normal_window_targets(cx).find(|entry| {
            entry
                .entity()
                .is_some_and(|entity| entity.read(cx).address_group_target(group).is_some())
        })
    }

    fn move_tabs(
        &mut self,
        transfer: Transfer,
        destination: &BrowserWindow,
        attach_to_group: Option<(TabId, TabId)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Transfer {
            remaining,
            incoming,
            ids,
            active,
            successor,
        } = transfer;
        let surface_ids = self.window_surface_ids(&ids, cx);
        destination.update(cx, |target, window, cx| -> Result<()> {
            self.move_window_surfaces(target, &surface_ids, window, cx)?;
            let states = self.take_tab_states(&ids, cx);
            let active_at_destination = active.filter(|_| attach_to_group.is_none());
            target.receive_moved_tabs(incoming, states, active_at_destination, window, cx);
            if let Some((root, group)) = attach_to_group {
                target.attach_transferred_branch(root, group, window, cx);
            }
            Ok(())
        })??;
        self.finish_window_move(remaining, &ids, active.and(successor), window, cx);
        Ok(())
    }

    fn attach_transferred_branch(
        &mut self,
        root: TabId,
        group: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.tree.panel(group) else {
            return;
        };
        if self.tree.is_pinned(root) {
            self.tree.set_pinned(root, false);
        }
        let target = Drop {
            panel,
            parent: Some(group),
            before: None,
        };
        if self.tree.move_branch(root, target) {
            self.select_panel(panel, window, cx);
            self.tree.reveal(root);
            self.select_tab(root, window, cx);
            self.focus_content(window, cx);
            window.activate_window();
            self.session_changed(cx);
        }
    }

    fn window_surface_ids(&self, ids: &[TabId], cx: &App) -> Vec<TabId> {
        let page = self.page.read(cx);
        ids.iter()
            .copied()
            .filter(|&id| page.has_tab_surface(id))
            .collect()
    }

    fn move_window_surfaces(
        &self,
        target: &Self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let surfaces = target.add_window_surfaces(ids, window, cx)?;
        if let Err(error) = self.engine.move_tabs(target.window_controls.id, surfaces) {
            target.remove_window_surfaces(ids, window, cx);
            return Err(anyhow::Error::msg(error));
        }
        Ok(())
    }

    fn add_window_surfaces(
        &self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Vec<(TabId, WaylandObject)>> {
        let result = self.page.update(cx, |page, _| {
            ids.iter()
                .map(|&id| page.add_tab(id, window).map(|surface| (id, surface)))
                .collect::<Result<Vec<_>>>()
        });
        if result.is_err() {
            self.remove_window_surfaces(ids, window, cx);
        }
        result.context("create window tab surfaces")
    }

    fn remove_window_surfaces(&self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        self.page.update(cx, |page, _| {
            for &id in ids {
                page.forget_tab(id, window);
            }
        });
    }

    fn take_tab_states(
        &mut self,
        ids: &[TabId],
        cx: &mut Context<Self>,
    ) -> HashMap<TabId, TabState> {
        if ids.contains(&self.active) {
            self.close_logins(cx);
            self.cancel_passkey_chooser_for(self.active);
        }
        let states = ids
            .iter()
            .filter_map(|&id| {
                #[cfg(feature = "panels")]
                {
                    self.panel_settings.remove(&id);
                }
                let mut state = self.tabs.remove(&id)?;
                self.remove_idle_sleep_candidate(id, state.background_since);
                // A moved background tab keeps its age; a moved foreground tab starts now.
                if state.view == ViewLifecycle::Live && state.background_since.is_none() {
                    state.background_since = Some(Instant::now());
                }
                Some((id, state))
            })
            .collect();
        self.schedule_idle_sleep(cx);
        states
    }

    fn receive_moved_tabs(
        &mut self,
        incoming: TabTree,
        states: HashMap<TabId, TabState>,
        active: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let empty = self.tabs.is_empty();
        let select = if empty {
            active.or_else(|| incoming.ids().next())
        } else {
            active.filter(|id| incoming.panel(*id) == Some(self.active_panel))
        };
        let incoming_ids: Vec<_> = incoming.ids().collect();
        self.tree.append_tabs(incoming);
        self.tabs.extend(states);
        if let Some(id) = select {
            self.select_tab(id, window, cx);
        }
        self.refresh_idle_sleep_tabs(incoming_ids, cx);
        if empty {
            self.focus_content(window, cx);
        }
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    fn finish_window_move(
        &mut self,
        remaining: TabTree,
        ids: &[TabId],
        successor: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove_window_surfaces(ids, window, cx);
        self.tree = remaining;
        self.selection.clear();
        self.panel_tabs.retain(|_, tab| self.tabs.contains_key(tab));
        if self.tabs.is_empty() {
            self.close_browser_window(window, cx);
            return;
        }
        for &id in ids {
            self.skip_retired_reload(id, window, cx);
        }
        if let Some(successor) = successor {
            self.select_tab(successor, window, cx);
        }
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    fn snapshot_for_close(&self, cx: &App) -> Option<WindowSession> {
        let has_tabs = !self.private && !self.tabs.is_empty();
        (has_tabs && browser_app::snapshot_on_close(cx)).then(|| self.session_snapshot())
    }

    pub(super) fn close_browser_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.passkey_chooser = None;
        let snapshot = self.snapshot_for_close(cx);
        browser_app::prepare_close(self.window_controls.id, snapshot, cx);
        window.remove_window();
    }

    pub(super) fn report_window_error(&mut self, error: anyhow::Error, cx: &mut Context<Self>) {
        log::error!("browser window: {error:#}");
        self.engine_error = Some(format!("window: {error:#}"));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Placement, TabTree, Transfer};

    fn tree() -> TabTree {
        let mut tree = TabTree::new();
        for id in [1, 2, 3, 4] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(9, 1, Placement::PanelEnd);
        tree
    }

    #[test]
    fn moving_the_active_tab_selects_the_next_tab_left_in_its_panel() {
        let transfer = Transfer::plan(&tree(), 2, 0, &[2, 3]).unwrap();
        assert_eq!(transfer.ids, [2, 3]);
        assert_eq!(transfer.active, Some(2));
        assert_eq!(transfer.successor, Some(4));
        assert_eq!(transfer.incoming.ordered_ids().collect::<Vec<_>>(), [2, 3]);
        assert_eq!(
            transfer.remaining.ordered_ids().collect::<Vec<_>>(),
            [1, 4, 9]
        );

        // With no later tab left, the successor is the previous one.
        let transfer = Transfer::plan(&tree(), 4, 0, &[3, 4]).unwrap();
        assert_eq!(transfer.successor, Some(2));
    }

    #[test]
    fn moving_inactive_tabs_keeps_the_active_tab_and_empty_moves_are_refused() {
        let transfer = Transfer::plan(&tree(), 1, 0, &[3]).unwrap();
        assert_eq!(transfer.active, None);
        assert_eq!(
            transfer.remaining.ordered_ids().collect::<Vec<_>>(),
            [1, 2, 4, 9]
        );
        assert!(Transfer::plan(&tree(), 1, 0, &[]).is_none());
    }
}
