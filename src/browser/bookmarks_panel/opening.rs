use std::collections::HashMap;

use gpui_kit::{Context, Window};

use super::{BookmarkOpen, Browser, bookmarkable_url};
use crate::bookmarks::{BookmarkId, Bookmarks, Kind, OTHER, TabBookmark, TabBookmarkDetails};
use crate::browser::tab_menu::GROUP_URL;
use crate::browser_app::StartWindow;
use crate::containers::ContainerId;
use crate::engine::TabId;
use crate::tabs::{PanelId, Placement};

#[derive(Clone, Copy)]
pub(super) enum Click {
    Left,
    Middle,
}

struct ClickOpen {
    current: bool,
    foreground: bool,
    after: bool,
    remove: bool,
}

pub(super) struct OpenTabs {
    pub panel: PanelId,
    pub placement: Placement,
    pub activate: bool,
    pub container: Option<ContainerId>,
}

impl Browser {
    pub(in crate::browser) fn open_bookmark(
        &mut self,
        id: BookmarkId,
        target: BookmarkOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_bookmark_set(&[id], target, window, cx);
    }

    pub(in crate::browser) fn open_bookmark_set(
        &mut self,
        ids: &[BookmarkId],
        target: BookmarkOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.bookmark_tab_plan(ids);
        if tabs.is_empty() {
            return;
        }
        let opened = match target {
            BookmarkOpen::Window => {
                return self.open_bookmark_window(ids, tabs, StartWindow::Empty, cx);
            }
            BookmarkOpen::PrivateWindow => {
                return self.open_bookmark_window(ids, tabs, StartWindow::PrivateEmpty, cx);
            }
            BookmarkOpen::Foreground(panel) | BookmarkOpen::Background(panel) => {
                let activate = matches!(target, BookmarkOpen::Foreground(_));
                let container = self.panel_default_container(panel);
                self.open_bookmark_tabs(
                    &tabs,
                    OpenTabs {
                        panel,
                        placement: self.new_tab_placement_in(panel),
                        activate,
                        container,
                    },
                    window,
                    cx,
                )
                .is_some()
            }
            #[cfg(feature = "containers")]
            BookmarkOpen::Container(container) => self
                .open_bookmark_tabs(
                    &tabs,
                    OpenTabs {
                        panel: self.active_panel,
                        placement: self.new_tab_placement(),
                        activate: false,
                        container,
                    },
                    window,
                    cx,
                )
                .is_some(),
        };
        if opened {
            self.remove_opened_bookmarks(ids, false, window, cx);
        }
    }

    pub(super) fn bookmark_tab_plan(&self, ids: &[BookmarkId]) -> Vec<TabBookmark> {
        let preserve = self.prefs.borrow().bool("tabs.tabsTreeBookmarks");
        self.bookmarks.tree.restore_tabs(ids, preserve)
    }

    fn open_bookmark_window(
        &mut self,
        ids: &[BookmarkId],
        tabs: Vec<TabBookmark>,
        start: StartWindow,
        cx: &mut Context<Self>,
    ) {
        let ids = ids.to_vec();
        self.with_new_window(start, cx, move |source, opened, window, cx| {
            let opened = opened.update(cx, |browser, window, cx| {
                browser
                    .open_bookmark_tabs(
                        &tabs,
                        OpenTabs {
                            panel: browser.active_panel,
                            placement: Placement::PanelEnd,
                            activate: true,
                            container: None,
                        },
                        window,
                        cx,
                    )
                    .is_some()
            })?;
            if opened {
                source.remove_opened_bookmarks(&ids, false, window, cx);
            }
            Ok(())
        });
    }

    pub(super) fn open_bookmark_tabs(
        &mut self,
        tabs: &[TabBookmark],
        target: OpenTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let mut opened = HashMap::new();
        let mut next_root = target.placement;
        let mut first = None;
        for bookmark in tabs {
            let parent = bookmark.parent.and_then(|id| opened.get(&id).copied());
            let placement = parent.map_or(next_root, Placement::LastChildOf);
            let Some(tab) = self.create_web_tab_in(
                target.panel,
                placement,
                target.container.clone(),
                window,
                cx,
            ) else {
                break;
            };
            self.load_bookmark_tab(tab, bookmark, window, cx);
            first.get_or_insert(tab);
            opened.insert(bookmark.id, tab);
            if parent.is_none() {
                next_root = Placement::AfterOpenerBranch(tab);
            }
        }
        if let Some(tab) = first {
            self.scroll_to_new_tab(tab);
            if target.activate {
                self.select_tab(tab, window, cx);
            }
        }
        cx.notify();
        first
    }

    pub(super) fn load_bookmark_tab(
        &mut self,
        tab: TabId,
        bookmark: &TabBookmark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = bookmark.url.as_deref().unwrap_or(GROUP_URL);
        self.load_tab_url(tab, url, window, cx);
        if bookmark.url.is_none() {
            self.update_tab(tab, |state| {
                state.custom_title = Some(bookmark.title.clone().into())
            });
        }
    }

    pub(super) fn click_bookmark_link(
        &mut self,
        id: BookmarkId,
        click: Click,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(url) = self
            .bookmarks
            .tree
            .node(id)
            .and_then(|node| node.url.clone())
        else {
            return;
        };
        if matches!(click, Click::Left)
            && (self.open_after_auto_convert(id, window, cx)
                || self.activate_open_bookmark(&url, window, cx))
        {
            return;
        }
        let policy = self.bookmark_click_policy(click);
        let opened = self.open_clicked_bookmark(url, &policy, window, cx);
        if opened {
            self.remove_opened_bookmarks(&[id], policy.remove, window, cx);
        }
    }

    fn open_after_auto_convert(
        &mut self,
        id: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = self
            .current_bookmarks_auxiliary()
            .filter(|panel| panel.auto_convert)
            .filter(|panel| {
                panel
                    .root
                    .is_some_and(|root| self.bookmarks.tree.node(root).is_some())
            })
        else {
            return false;
        };
        match self.convert_bookmarks_panel_to_tabs(panel, false, window, cx) {
            Ok(panel) => self.open_bookmark(id, BookmarkOpen::Foreground(panel), window, cx),
            Err(error) => self.show_bookmark_error(error, window, cx),
        }
        true
    }

    fn open_clicked_bookmark(
        &mut self,
        url: String,
        policy: &ClickOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if policy.current && self.tabs.contains_key(&self.active) {
            self.load(url, window, cx);
            return true;
        }
        let placement = self.sidebar_link_placement(policy.after);
        let Some(tab) = self.create_web_tab(self.active_panel, placement, window, cx) else {
            return false;
        };
        self.scroll_to_new_tab(tab);
        self.load_tab_url(tab, &url, window, cx);
        if policy.foreground {
            self.select_tab(tab, window, cx);
        }
        cx.notify();
        true
    }

    fn activate_open_bookmark(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .prefs
            .borrow()
            .bool("bookmarks.activateOpenBookmarkTab")
        {
            return false;
        }
        let existing = self
            .tree
            .ordered_ids()
            .find(|id| self.tabs.get(id).is_some_and(|tab| tab.url == url));
        let Some(tab) = existing else { return false };
        self.select_tab(tab, window, cx);
        true
    }

    fn bookmark_click_policy(&self, click: Click) -> ClickOpen {
        let prefs = self.prefs.borrow();
        match click {
            Click::Left => ClickOpen {
                current: prefs.str("mouse.bookmarksLeftClickAction") == "open_in_act",
                foreground: prefs.bool("mouse.bookmarksLeftClickActivate"),
                after: prefs.str("mouse.bookmarksLeftClickPos") == "after",
                remove: false,
            },
            Click::Middle => ClickOpen {
                current: false,
                foreground: prefs.bool("mouse.bookmarksMidClickActivate"),
                after: prefs.str("mouse.bookmarksMidClickPos") == "after",
                remove: prefs.bool("mouse.bookmarksMidClickRemove"),
            },
        }
    }

    fn remove_opened_bookmarks(
        &mut self,
        ids: &[BookmarkId],
        remove_selected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let enabled = self.prefs.borrow().bool("bookmarks.autoRemoveOther");
        let remove =
            opened_bookmarks_to_remove(&self.bookmarks.tree, ids, enabled, remove_selected);
        if !remove.is_empty() {
            self.delete_bookmarks(&remove, !remove_selected, window, cx);
        }
    }

    pub(super) fn bookmarkable_tab(&self, id: TabId) -> Option<TabBookmark> {
        let tab = self.tabs.get(&id)?;
        let url = (bookmarkable_url(&tab.url) && tab.url != GROUP_URL).then(|| tab.url.clone());
        if url.is_none() && tab.url != GROUP_URL {
            return None;
        }
        Some(TabBookmark {
            id,
            parent: self.tree.parent_tab(id),
            title: tab.display_title().to_string(),
            url,
            details: Some(TabBookmarkDetails {
                pinned: self.tree.is_pinned(id),
                folded: self.tree.is_folded(id),
                color: tab.color,
                container: tab.container.clone(),
                custom_title: tab.custom_title.as_ref().map(ToString::to_string),
            }),
        })
    }
}

/// Bookmarks deleted after opening `ids`, in tree order: opened links that sit
/// directly in Other Bookmarks when auto-removal is on, and the explicitly
/// opened links themselves when the click asks to remove them.
fn opened_bookmarks_to_remove(
    tree: &Bookmarks,
    ids: &[BookmarkId],
    auto_remove_other: bool,
    remove_selected: bool,
) -> Vec<BookmarkId> {
    if !auto_remove_other && !remove_selected {
        return Vec::new();
    }
    tree.ordered_selection(ids, true)
        .into_iter()
        .filter(|node| node.kind == Kind::Bookmark)
        .filter(|node| {
            auto_remove_other && node.parent == Some(OTHER)
                || remove_selected && ids.contains(&node.id)
        })
        .map(|node| node.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::opened_bookmarks_to_remove;
    use crate::bookmarks::{Bookmarks, Kind, MENU, OTHER};

    #[test]
    fn opened_links_are_removed_from_other_bookmarks_or_when_the_click_asks() {
        let mut tree = Bookmarks::default();
        let link = |path: &str| Some(format!("https://example.test/{path}"));
        let mut add = |parent, kind, title: &str, url| {
            tree.insert(parent, kind, title.into(), url, 1).unwrap()
        };
        let loose = add(OTHER, Kind::Bookmark, "Loose", link("loose"));
        let folder = add(OTHER, Kind::Folder, "Reading", None);
        let nested = add(folder, Kind::Bookmark, "Nested", link("nested"));
        let menu = add(MENU, Kind::Bookmark, "Menu", link("menu"));
        let remove =
            |ids: &[_], auto, selected| opened_bookmarks_to_remove(&tree, ids, auto, selected);

        assert_eq!(remove(&[loose], true, false), [loose]);
        assert_eq!(remove(&[menu], true, false), [0; 0]);
        // Only direct children of Other Bookmarks are auto-removed.
        assert_eq!(remove(&[folder], true, false), [0; 0]);
        assert_eq!(remove(&[menu], false, true), [menu]);
        assert_eq!(remove(&[folder], false, true), [0; 0]);
        assert_eq!(remove(&[nested], false, true), [nested]);
        assert_eq!(remove(&[loose, menu], true, true), [menu, loose]);
        assert_eq!(remove(&[loose, menu], false, false), [0; 0]);
    }
}
