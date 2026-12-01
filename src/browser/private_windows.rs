//! Reopen tabs across window sessions without copying browsing data.

use std::collections::HashMap;

use anyhow::{Context as _, Result};
use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::{Browser, NewPrivateWindow, TabState, ViewLifecycle, style};
use crate::browser_app::{self, BrowserWindow, StartWindow};
use crate::engine::TabId;
use crate::tabs::{SessionNode, TabTree};

const PRIVATE_BADGE_BG: u32 = 0x432766;
const PRIVATE_BADGE_FG: u32 = 0xffffff;

pub(super) fn private_badge() -> Div {
    h_flex()
        .px_3()
        .py_1()
        .flex_none()
        .bg(rgb(PRIVATE_BADGE_BG))
        .text_color(rgb(PRIVATE_BADGE_FG))
        .text_size(style::tab_font())
        .font_weight(FontWeight::SEMIBOLD)
        .child("Private browsing")
}

impl Browser {
    pub(super) fn new_private_window_action(
        &mut self,
        _: &NewPrivateWindow,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = browser_app::open_browser_window(StartWindow::PrivateBlank, cx) {
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn opposite_window_start(&self) -> StartWindow {
        if self.private {
            StartWindow::Empty
        } else {
            StartWindow::PrivateEmpty
        }
    }

    pub(super) fn reopen_tabs_in_new_window(
        &mut self,
        ids: &[TabId],
        start: StartWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = browser_app::open_browser_window(start, cx)
            .and_then(|destination| self.reopen_tabs(ids, &destination, window, cx));
        if let Err(error) = result {
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn reopen_tabs_in_opposite_window(
        &mut self,
        ids: &[TabId],
        destination: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = browser_app::windows(cx)
            .into_iter()
            .find(|target| target.id() == destination && target.is_private() != self.private);
        let result = target
            .context("destination window closed")
            .and_then(|target| self.reopen_tabs(ids, &target, window, cx));
        if let Err(error) = result {
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn copy_tabs_to_normal_window(
        &mut self,
        ids: &[TabId],
        destination: WindowId,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .normal_window_targets(cx)
            .find(|target| target.id() == destination);
        let result = target
            .context("normal destination window closed")
            .and_then(|target| self.copy_tabs_to_window(ids, &target, cx));
        if let Err(error) = result {
            self.report_window_error(error, cx);
        }
    }

    pub(super) fn copy_tabs_to_new_window(&mut self, ids: &[TabId], cx: &mut Context<Self>) {
        let start = if self.private {
            StartWindow::PrivateEmpty
        } else {
            StartWindow::Empty
        };
        let result = browser_app::open_browser_window(start, cx)
            .and_then(|target| self.copy_tabs_to_window(ids, &target, cx));
        if let Err(error) = result {
            self.report_window_error(error, cx);
        }
    }

    fn copy_tabs_to_window(
        &self,
        ids: &[TabId],
        target: &BrowserWindow,
        cx: &mut App,
    ) -> Result<()> {
        let ids = self.tree.window_move_ids(ids);
        let incoming = self.tree.clone().detach_tabs(&ids);
        let tabs = incoming
            .session_nodes()
            .map(|node| self.copy_normal_tab(node));
        target.update(cx, |target, window, cx| {
            target.receive_reopened_tabs(tabs, self.active, window, cx)
        })
    }

    fn copy_normal_tab(&self, node: SessionNode) -> (SessionNode, TabState) {
        let source = &self.tabs[&node.id];
        let (node, mut state) = self.reopen_tab(node);
        state.container = source.container.clone();
        state.session_history = source.session_history.clone();
        (node, state)
    }

    fn reopen_tabs(
        &mut self,
        ids: &[TabId],
        destination: &BrowserWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let ids = self.tree.window_move_ids(ids);
        let mut remaining = self.tree.clone();
        let incoming = remaining.detach_tabs(&ids);
        let tabs = incoming.session_nodes().map(|node| self.reopen_tab(node));
        let active = self.active;
        destination.update(cx, |target, window, cx| {
            target.receive_reopened_tabs(tabs, active, window, cx)
        })?;
        self.remove_reopened_originals(&ids, remaining, window, cx);
        Ok(())
    }

    fn reopen_tab(&self, node: SessionNode) -> (SessionNode, TabState) {
        let source = &self.tabs[&node.id];
        let state = TabState {
            title: source.title.clone(),
            custom_title: source.custom_title.clone(),
            color: source.color,
            url: source.url.clone(),
            view: ViewLifecycle::Unloaded,
            ..TabState::default()
        };
        (node, state)
    }

    fn receive_reopened_tabs(
        &mut self,
        tabs: impl Iterator<Item = (SessionNode, TabState)>,
        source_active: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut ids = HashMap::new();
        let nodes: Vec<_> = tabs
            .map(|(mut node, state)| {
                let id = self.engine.allocate_tab_id();
                ids.insert(node.id, id);
                node.id = id;
                node.parent = node.parent.and_then(|parent| ids.get(&parent).copied());
                self.tabs.insert(id, state);
                node
            })
            .collect();
        let active = ids.get(&source_active).copied();
        let active = active.or_else(|| nodes.first().map(|node| node.id));
        self.tree.append_tabs(TabTree::from_session(nodes));
        if let Some(id) = active {
            self.select_tab(id, window, cx);
            self.scroll_to_new_tab(id);
        }
        window.activate_window();
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    fn remove_reopened_originals(
        &mut self,
        ids: &[TabId],
        remaining: TabTree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if remaining.ids().next().is_none() {
            for &id in ids {
                self.remove_tab_surface(id, cx);
            }
            self.close_browser_window(window, cx);
            return;
        }
        let successor = ids
            .contains(&self.active)
            .then(|| {
                self.tree
                    .successor(self.active, self.active_panel, |id| !ids.contains(&id))
                    .or_else(|| remaining.ids().next())
            })
            .flatten();
        self.tree = remaining;
        for &id in ids {
            self.remove_tab_surface(id, cx);
        }
        if let Some(id) = successor {
            self.select_tab(id, window, cx);
        }
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }
}
