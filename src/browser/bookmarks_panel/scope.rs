use chrono::{Datelike, Local, TimeZone as _};
use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::Browser;
use crate::bookmarks::{BookmarkFolds, BookmarkId, BookmarkViewKey, Kind, Node, ROOTS};
use crate::browser::SidebarView;
use crate::browser::commands::PanelShortcutTarget;
use crate::browser::sidebar_search::Destination;
use crate::browser::style::{self, scaled_px};
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind};
use crate::tabs::PanelId;

pub(super) struct BookmarkSubpanel {
    host: PanelId,
    path: Vec<Option<BookmarkId>>,
    depth: usize,
}

pub(super) struct BookmarkMonth<'a> {
    pub id: i32,
    pub title: String,
    pub entries: Vec<&'a Node>,
}

impl Browser {
    pub(in crate::browser) fn bookmark_folder_folded(&self, id: BookmarkId) -> bool {
        let key = self.bookmarks_view_key();
        self.bookmarks.tree.folds(key).map_or_else(
            || self.default_bookmark_folds(),
            |state| state.is_folded(id),
        )
    }

    fn default_bookmark_folds(&self) -> bool {
        self.bookmarks_view_root().is_some()
    }

    pub(in crate::browser) fn bookmark_folds(&self) -> BookmarkFolds {
        let key = self.bookmarks_view_key();
        self.bookmarks
            .tree
            .folds(key)
            .cloned()
            .unwrap_or_else(|| BookmarkFolds {
                collapsed: self.default_bookmark_folds(),
                exceptions: Default::default(),
            })
    }

    pub(super) fn persist_bookmark_folds(&mut self, folds: BookmarkFolds, cx: &mut Context<Self>) {
        let key = self.bookmarks_view_key();
        if let Err(error) = self.save_bookmark_change(
            |tree| {
                tree.set_folds(key, folds);
                Ok(())
            },
            cx,
        ) {
            log::error!("save bookmark folder state: {error:#}");
        }
    }

    pub(in crate::browser) fn current_bookmarks_auxiliary(&self) -> Option<AuxiliaryPanel> {
        if let Some(preview) = self.sidebar_search.preview {
            return match preview {
                PanelShortcutTarget::Auxiliary(id, AuxiliaryPanelKind::Bookmarks) => {
                    self.auxiliary_panel(id)
                }
                _ => None,
            };
        }
        if self.sidebar_view != SidebarView::Bookmarks || self.bookmarks.subpanel.is_some() {
            return None;
        }
        self.active_auxiliary_panel()
            .filter(|panel| panel.kind == AuxiliaryPanelKind::Bookmarks)
    }

    pub(super) fn bookmarks_view_key(&self) -> BookmarkViewKey {
        if let Some(subpanel) = &self.bookmarks.subpanel {
            return BookmarkViewKey::Subpanel(subpanel.host);
        }
        self.current_bookmarks_auxiliary()
            .map_or(BookmarkViewKey::All, |panel| {
                BookmarkViewKey::Panel(panel.id)
            })
    }

    pub(in crate::browser) fn bookmarks_view_root(&self) -> Option<BookmarkId> {
        let configured = self.configured_bookmarks_root()?;
        self.bookmarks
            .tree
            .node(configured)
            .filter(|node| node.kind == Kind::Folder)
            .map(|node| node.id)
    }

    fn configured_bookmarks_root(&self) -> Option<BookmarkId> {
        let preview = self.sidebar_search.preview;
        if preview == Some(PanelShortcutTarget::View(Destination::Bookmarks))
            && self.sidebar_view == SidebarView::Tabs
        {
            return self.panel(self.active_panel).linked_bookmark_folder;
        }
        if preview.is_none()
            && let Some(subpanel) = &self.bookmarks.subpanel
        {
            return subpanel.path[subpanel.depth];
        }
        self.current_bookmarks_auxiliary()
            .and_then(|panel| panel.root)
    }

    pub(in crate::browser) fn bookmark_nav_count(
        &self,
        root: Option<BookmarkId>,
        filter: Option<&str>,
        recent: bool,
    ) -> usize {
        if let Some(needle) = filter {
            let tree = &self.bookmarks.tree;
            let root =
                root.filter(|&id| tree.node(id).is_some_and(|node| node.kind == Kind::Folder));
            return super::count_bookmark_search_results(tree, root, needle, recent);
        }
        let counts = self.bookmarks.tree.folder_counts();
        match root {
            Some(root) => counts.get(&root).copied().unwrap_or_default(),
            None => ROOTS.iter().filter_map(|(id, _)| counts.get(id)).sum(),
        }
    }

    pub(super) fn bookmarks_recent_view(&self) -> bool {
        self.current_bookmarks_auxiliary()
            .is_some_and(|panel| panel.recent)
    }

    pub(super) fn bookmark_month_open(&self, month: i32, index: usize) -> bool {
        let default = index < 2;
        default
            != self
                .bookmarks
                .month_overrides
                .contains(&(self.bookmarks_view_key(), month))
    }

    pub(super) fn toggle_bookmark_month(&mut self, month: i32, cx: &mut Context<Self>) {
        let key = (self.bookmarks_view_key(), month);
        if !self.bookmarks.month_overrides.remove(&key) {
            self.bookmarks.month_overrides.insert(key);
        }
        self.replace_bookmark_selection(&[], None, cx);
        self.request_bookmark_icons();
    }

    pub(super) fn bookmark_months(&self) -> Vec<BookmarkMonth<'_>> {
        let bookmarks = self.bookmarks.tree.recent(self.bookmarks_view_root());
        let mut months: Vec<BookmarkMonth<'_>> = Vec::new();
        for node in bookmarks {
            let date = Local.timestamp_micros(node.added).single();
            let id = date.map_or(0, |date| date.year() * 12 + date.month0() as i32);
            if let Some(last) = months.last_mut().filter(|month| month.id == id) {
                last.entries.push(node);
            } else {
                let title = date.map_or_else(
                    || "Unknown date".into(),
                    |date| date.format("%B, %Y").to_string(),
                );
                months.push(BookmarkMonth {
                    id,
                    title,
                    entries: vec![node],
                });
            }
        }
        months
    }

    pub(in crate::browser) fn open_bookmarks_subpanel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prefs.borrow().bool("sidebar.subpanel_bookmarks") {
            return;
        }
        if self.sidebar_view == SidebarView::Bookmarks
            && let Some(subpanel) = &self.bookmarks.subpanel
        {
            if subpanel.depth + 1 < subpanel.path.len() {
                self.browse_linked_bookmark_path(1, cx);
            } else {
                self.show_sidebar_view(SidebarView::Tabs, window, cx);
            }
            return;
        }
        self.show_linked_bookmarks(window, cx);
    }

    pub(in crate::browser) fn show_linked_bookmarks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_bookmarks_loaded(cx);
        let host = self.active_panel;
        let linked = self.panel(host).linked_bookmark_folder;
        let linked_path = linked
            .map(|id| self.bookmarks.tree.folder_path(id))
            .unwrap_or_default();
        let mut path: Vec<_> = linked_path.into_iter().map(Some).collect();
        path.push(None);
        self.active_auxiliary = None;
        self.show_sidebar_view(SidebarView::Bookmarks, window, cx);
        self.bookmarks.subpanel = Some(BookmarkSubpanel {
            host,
            path,
            depth: 0,
        });
        self.request_bookmark_icons();
        cx.notify();
    }

    pub(in crate::browser) fn dismiss_bookmark_subpanel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bookmarks.subpanel.is_some() {
            self.show_sidebar_view(SidebarView::Tabs, window, cx);
        }
    }

    pub(in crate::browser) fn clear_bookmark_subpanel(&mut self) {
        self.bookmarks.subpanel = None;
    }

    pub(in crate::browser) fn unload_bookmark_view(&mut self) {
        self.bookmarks.month_overrides.clear();
        self.bookmarks.search_expanded.clear();
        self.bookmarks.icons.clear();
        self.bookmarks.queried.clear();
        self.clear_bookmark_selection();
    }

    pub(super) fn render_bookmark_subpanel_header(&self, cx: &mut Context<Self>) -> Option<Div> {
        let subpanel = self.bookmarks.subpanel.as_ref()?;
        let root = subpanel.path[subpanel.depth];
        let name = root
            .and_then(|root| self.bookmarks.tree.node(root))
            .map_or("Bookmarks", |node| &node.title);
        if subpanel.path.len() == 1 {
            return None;
        }
        Some(
            h_flex()
                .h(scaled_px(style::TAB_HEIGHT))
                .flex_none()
                .gap_1()
                .px_1()
                .children(
                    (subpanel.depth + 1 < subpanel.path.len()).then(|| subpanel_button("↑", 1, cx)),
                )
                .child(div().truncate().flex_1().child(name.to_owned()))
                .children((subpanel.depth > 0).then(|| subpanel_button("↓", -1, cx))),
        )
    }

    fn browse_linked_bookmark_path(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(subpanel) = &mut self.bookmarks.subpanel else {
            return;
        };
        let depth = subpanel.depth.saturating_add_signed(step);
        subpanel.depth = depth.min(subpanel.path.len() - 1);
        self.bookmarks.scroll.set_offset(point(px(0.), px(0.)));
        self.replace_bookmark_selection(&[], None, cx);
        self.request_bookmark_icons();
    }
}

fn subpanel_button(label: &'static str, step: isize, cx: &mut Context<Browser>) -> Stateful<Div> {
    div()
        .id(label)
        .rounded(scaled_px(style::RADIUS))
        .px_2()
        .cursor_pointer()
        .hover(|div| div.bg(style::hover_overlay()))
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.browse_linked_bookmark_path(step, cx);
        }))
}
