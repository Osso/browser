//! Connects history panel actions and WebKit events to browser tabs.

use std::sync::Arc;

use gpui_kit::*;

use super::Browser;
use super::history_panel::{HistoryPanel, HistoryPanelEvent, OpenMode};
use crate::engine::{Command, TabId};
use crate::tabs::Placement;

impl Browser {
    pub(super) fn on_history_event(
        &mut self,
        _: &Entity<HistoryPanel>,
        event: &HistoryPanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            HistoryPanelEvent::Open { urls, mode } => {
                self.open_history_urls(urls, *mode, window, cx)
            }
            HistoryPanelEvent::BeginDrag(x) => self.start_sidebar_transfer(*x, window, cx),
            HistoryPanelEvent::FilterHost(host) => self.show_host_query(host, window, cx),
            HistoryPanelEvent::MenuAction => {
                self.finish_search_menu_action(super::SidebarView::History, window, cx);
            }
            HistoryPanelEvent::Changed => super::browser_app::refresh_history(cx),
            // Both history and bookmarks read the same WebKit favicon databases.
            HistoryPanelEvent::QueryIcons(urls) => {
                self.engine.send(Command::BookmarkIcons(urls.clone()))
            }
        }
    }

    fn open_history_urls(
        &mut self,
        urls: &[String],
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match mode {
            OpenMode::Current => {
                if let Some(url) = urls.first() {
                    self.load(url.clone(), window, cx);
                }
            }
            OpenMode::New {
                activate,
                after_active,
            } => {
                self.open_history_tabs(urls, activate, after_active, window, cx);
            }
        }
    }

    fn open_history_tabs(
        &mut self,
        urls: &[String],
        activate: bool,
        after_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut placement = self.history_placement(after_active);
        let mut first = None;
        for url in urls {
            let Some(id) = self.create_web_tab(self.active_panel, placement, window, cx) else {
                break;
            };
            first.get_or_insert(id);
            placement = Placement::AfterOpenerBranch(id);
            self.navigate_inactive_tab(id, url.clone());
        }
        if activate && let Some(id) = first {
            self.select_tab(id, window, cx);
        }
        cx.notify();
    }

    fn history_placement(&self, after_active: bool) -> Placement {
        let active_in_panel = self.tree.panel(self.active) == Some(self.active_panel);
        if after_active && active_in_panel && !self.tree.is_pinned(self.active) {
            Placement::AfterOpenerBranch(self.active)
        } else {
            self.new_tab_placement()
        }
    }

    pub(super) fn dismiss_history_menu(&mut self, cx: &mut Context<Self>) -> bool {
        self.history_panel
            .update(cx, |panel, cx| panel.dismiss_menu(cx))
    }

    pub(super) fn record_history_title(&mut self, tab: TabId, title: &str, cx: &mut Context<Self>) {
        let Some(state) = self.tabs.get(&tab) else {
            return;
        };
        if state.loading {
            return;
        }
        let saved =
            self.write_history(|history| history.update_title(&state.url, title, state.loading));
        if saved {
            super::browser_app::schedule_history_title_refresh(cx);
        }
    }

    pub(crate) fn schedule_history_title_refresh(&self, cx: &mut Context<Self>) {
        self.history_panel
            .update(cx, |panel, cx| panel.schedule_title_refresh(cx));
    }

    pub(super) fn remember_tab_history_icon(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(state) = self.tabs.get(&tab) else {
            return;
        };
        let Some(image) = &state.favicon else {
            return;
        };
        self.history_panel.update(cx, |panel, cx| {
            panel.remember_icon(&state.url, image.clone(), cx)
        });
    }

    pub(super) fn receive_cached_favicon(
        &mut self,
        url: String,
        png: Arc<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec()));
        self.history_panel
            .update(cx, |panel, cx| panel.remember_icon(&url, image, cx));
        self.receive_bookmark_icon(url, png);
    }
}
