//! Window lifecycle, live tab transfers and per-window session snapshots.

use std::collections::{HashMap, HashSet};

use anyhow::{Context as _, Result};
use gpui_kit::*;

use super::window_picker::WindowPicker;
use super::{Browser, NewWindow, SidebarView, TabState, is_internal_url};
use crate::browser_app::{self, BrowserWindow, StartWindow};
use crate::containers::ContainerId;
use crate::engine::{Command, Event, TabId};
use crate::presenter::WaylandObject;
use crate::session::WindowSession;
use crate::tabs::{Drop, Placement, TabTree};

pub(super) struct WindowControls {
    pub(super) id: WindowId,
    pub(super) picker: WindowPicker,
    title: String,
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
    target: Option<Drop>,
}

impl Transfer {
    fn plan(browser: &Browser, ids: &[TabId]) -> Option<Self> {
        let ids = browser.tree.window_move_ids(ids);
        if ids.is_empty() {
            return None;
        }
        let active = ids.contains(&browser.active).then_some(browser.active);
        let mut remaining = browser.tree.clone();
        let incoming = remaining.detach_tabs(&ids);
        let successor = active.and_then(|tab| find_successor(browser, &ids, tab));
        let successor = successor.or_else(|| remaining.ids().next());
        Some(Self {
            remaining,
            incoming,
            ids,
            active,
            successor,
            target: None,
        })
    }
}

fn find_successor(browser: &Browser, ids: &[TabId], active: TabId) -> Option<TabId> {
    let selected: HashSet<_> = ids.iter().copied().collect();
    browser
        .tree
        .successor(active, browser.active_panel, |id| !selected.contains(&id))
}

impl Browser {
    pub(super) fn queue_view_open(
        &self,
        tab: TabId,
        container: Option<ContainerId>,
        surface: WaylandObject,
    ) {
        self.engine.send(Command::Open {
            window: self.window_controls.id,
            tab,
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
        if let Err(error) = browser_app::open_browser_window(StartWindow::Blank, cx) {
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn window_title(&self) -> String {
        let panel = self.active_auxiliary_panel().map_or_else(
            || match self.sidebar_view {
                SidebarView::Tabs => self.panel(self.active_panel).name.clone(),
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

    pub(crate) fn refresh_visible_history(&self, cx: &mut Context<Self>) {
        self.history_panel
            .update(cx, |panel, cx| panel.refresh_if_visible(cx));
    }

    pub(crate) fn refresh_preferences(&mut self, cx: &mut Context<Self>) {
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
            Event::CloseRequested(tab)
            | Event::Unloaded(tab)
            | Event::Title { tab, .. }
            | Event::Uri { tab, .. }
            | Event::Loading { tab, .. }
            | Event::Audio { tab, .. }
            | Event::MediaPlayback { tab, .. }
            | Event::Favicon { tab, .. }
            | Event::ContainerChanged { tab, .. }
            | Event::SessionHistory { tab, .. }
            | Event::Navigation { tab, .. }
            | Event::Cursor { tab, .. }
            | Event::LoginEligibility { tab, .. }
            | Event::TabSnapshot { tab, .. }
            | Event::Logins { tab, .. }
            | Event::LoginFillFinished { tab, .. } => self.tabs.contains_key(tab),
            Event::Failed(_) | Event::BookmarkIcon { .. } => false,
        }
    }

    pub(super) fn active_web_tab(&self) -> Option<TabId> {
        let tab = self.tabs.get(&self.active)?;
        (!tab.url.is_empty() && !is_internal_url(&tab.url)).then_some(self.active)
    }

    pub(super) fn move_tabs_to_new_window(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.private {
            self.reopen_tabs_in_new_window(ids, StartWindow::PrivateEmpty, window, cx);
            return;
        }
        let Some(transfer) = Transfer::plan(self, ids) else {
            return;
        };
        match browser_app::open_browser_window(StartWindow::Empty, cx) {
            Ok(target) => self.move_to_empty_window(transfer, &target, window, cx),
            Err(error) => self.report_window_error(error, cx),
        }
    }

    fn move_to_empty_window(
        &mut self,
        transfer: Transfer,
        target: &BrowserWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.move_tabs(transfer, target, window, cx) {
            let _ = target.update(cx, |target, window, cx| {
                target.close_browser_window(window, cx)
            });
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn move_tabs_to_window(
        &mut self,
        ids: &[TabId],
        target: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(transfer) = Transfer::plan(self, ids) else {
            return;
        };
        if target == self.window_controls.id {
            return;
        }
        let target = browser_app::windows(cx)
            .into_iter()
            .find(|entry| entry.id() == target && !entry.is_private());
        let result = target
            .context("destination window closed")
            .and_then(|target| self.move_tabs(transfer, &target, window, cx));
        if let Err(error) = result {
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn drop_tabs_in_window(
        &mut self,
        ids: &[TabId],
        destination: &BrowserWindow,
        target: Drop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut transfer) = Transfer::plan(self, ids) else {
            return;
        };
        transfer.target = Some(target);
        let move_tabs = self.prefs.borrow().bool("tabs.dnd_move_tabs");
        let result = match (move_tabs, self.private) {
            (true, false) => self.move_tabs(transfer, destination, window, cx),
            _ => self
                .copy_dropped_tabs(&transfer.incoming, destination, target, cx)
                .map(|()| {
                    if move_tabs {
                        self.remove_reopened_originals(
                            &transfer.ids,
                            transfer.remaining,
                            window,
                            cx,
                        );
                    }
                }),
        };
        if let Err(error) = result {
            self.report_window_error(error, cx);
        }
    }

    fn move_tabs(
        &mut self,
        transfer: Transfer,
        destination: &BrowserWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Transfer {
            remaining,
            incoming,
            ids,
            active,
            successor,
            target,
        } = transfer;
        let surface_ids = self.window_surface_ids(&ids, cx);
        destination.update(cx, |browser, window, cx| -> Result<()> {
            self.move_window_surfaces(browser, &surface_ids, window, cx)?;
            let states = self.take_tab_states(&ids, cx);
            browser.receive_moved_tabs(incoming, states, active, target, window, cx);
            Ok(())
        })??;
        self.finish_window_move(remaining, &ids, active.and(successor), window, cx);
        Ok(())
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
        }
        ids.iter()
            .filter_map(|id| self.tabs.remove(id).map(|state| (*id, state)))
            .collect()
    }

    fn receive_moved_tabs(
        &mut self,
        incoming: TabTree,
        states: HashMap<TabId, TabState>,
        active: Option<TabId>,
        target: Option<Drop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let empty = self.tabs.is_empty();
        let select = if empty {
            active.or_else(|| incoming.ids().next())
        } else {
            active.filter(|id| target.is_some() || incoming.panel(*id) == Some(self.active_panel))
        };
        self.append_window_tabs(incoming, target);
        self.tabs.extend(states);
        if let Some(id) = select {
            self.select_tab(id, window, cx);
        }
        if empty {
            self.focus_content(window, cx);
        }
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    pub(super) fn append_window_tabs(&mut self, incoming: TabTree, target: Option<Drop>) {
        let roots: Vec<_> = incoming
            .session_nodes()
            .filter_map(|node| node.parent.is_none().then_some(node.id))
            .collect();
        self.tree.append_tabs(incoming);
        if let Some(target) = target {
            self.tree.move_branch_set(&roots, target);
        }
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

    pub(super) fn close_browser_window(&self, window: &mut Window, cx: &mut Context<Self>) {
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
