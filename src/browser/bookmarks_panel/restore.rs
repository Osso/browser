use std::collections::{HashMap, VecDeque};

use gpui_kit::{Context, Window};

use super::Browser;
use crate::bookmarks::{BookmarkId, TabBookmark, TabBookmarkDetails};
use crate::browser::tab_menu::GROUP_URL;
use crate::containers::ContainerId;
use crate::engine::TabId;
use crate::tabs::{Drop, PanelId, Placement};

#[derive(Eq, Hash, PartialEq)]
struct MatchKey {
    url: String,
    title: String,
    pinned: bool,
    container: Option<ContainerId>,
}

struct RestoreEntry<'a> {
    bookmark: &'a TabBookmark,
    container: Option<ContainerId>,
    reuse: Option<TabId>,
}

impl Browser {
    pub(super) fn restore_linked_panel_tabs(
        &mut self,
        panel: PanelId,
        tabs: &[TabBookmark],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let entries = self.plan_restore_entries(panel, tabs);
        self.detach_reused_bookmark_tabs(panel, &entries);
        let mut restored = HashMap::new();
        let mut first = None;
        for entry in entries {
            let parent = entry
                .bookmark
                .parent
                .and_then(|id| restored.get(&id).copied());
            let Some(tab) = self.restore_bookmark_tab(panel, parent, &entry, window, cx) else {
                break;
            };
            restored.insert(entry.bookmark.id, tab);
            first.get_or_insert(tab);
        }
        self.restore_bookmark_tab_folds(tabs, &restored);
        if let Some(tab) = first {
            self.select_tab(tab, window, cx);
            self.scroll_to_new_tab(tab);
        }
        self.session_changed(cx);
        first
    }

    fn plan_restore_entries<'a>(
        &self,
        panel: PanelId,
        tabs: &'a [TabBookmark],
    ) -> Vec<RestoreEntry<'a>> {
        let mut existing = self.index_open_bookmark_tabs(panel);
        let panel_container = self.panel_default_container(panel);
        tabs.iter()
            .map(|bookmark| {
                let container = self.resolve_restore_container(bookmark, &panel_container);
                let key = MatchKey {
                    url: restore_url(bookmark).to_owned(),
                    title: bookmark.title.clone(),
                    pinned: bookmark
                        .details
                        .as_ref()
                        .is_some_and(|details| details.pinned),
                    container: container.clone(),
                };
                let reuse = existing.get_mut(&key).and_then(VecDeque::pop_front);
                RestoreEntry {
                    bookmark,
                    container,
                    reuse,
                }
            })
            .collect()
    }

    fn index_open_bookmark_tabs(&self, panel: PanelId) -> HashMap<MatchKey, VecDeque<TabId>> {
        let mut existing: HashMap<_, VecDeque<_>> = HashMap::new();
        for id in self.tree.panel_tab_ids(panel, true) {
            let Some(tab) = self.tabs.get(&id) else {
                continue;
            };
            let key = MatchKey {
                url: tab.url.clone(),
                title: tab.display_title().to_string(),
                pinned: self.tree.is_pinned(id),
                container: tab.container.clone(),
            };
            existing.entry(key).or_default().push_back(id);
        }
        existing
    }

    fn resolve_restore_container(
        &self,
        bookmark: &TabBookmark,
        panel_container: &Option<ContainerId>,
    ) -> Option<ContainerId> {
        if self.private {
            return None;
        }
        let Some(details) = &bookmark.details else {
            return panel_container.clone();
        };
        details
            .container
            .as_ref()
            .filter(|id| self.containers.find(id).is_some())
            .cloned()
    }

    fn detach_reused_bookmark_tabs(&mut self, panel: PanelId, entries: &[RestoreEntry<'_>]) {
        let destination = Drop {
            panel,
            parent: None,
            before: None,
        };
        let reused = entries.iter().filter_map(|entry| entry.reuse);
        for tab in reused {
            if self.tree.parent_tab(tab).is_some() {
                self.tree.move_branch(tab, destination);
            }
        }
    }

    fn restore_bookmark_tab(
        &mut self,
        panel: PanelId,
        parent: Option<TabId>,
        entry: &RestoreEntry<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        if let Some(tab) = entry.reuse {
            if !self.tree.is_pinned(tab) {
                self.tree.move_branch(
                    tab,
                    Drop {
                        panel,
                        parent,
                        before: None,
                    },
                );
            }
            self.apply_bookmark_tab_details(tab, entry.bookmark.details.as_ref());
            self.refresh_idle_sleep_tabs([tab], cx);
            return Some(tab);
        }
        let placement = parent.map_or(Placement::PanelEnd, Placement::LastChildOf);
        let tab = self.create_web_tab_in(panel, placement, entry.container.clone(), window, cx)?;
        self.apply_bookmark_tab_details(tab, entry.bookmark.details.as_ref());
        self.refresh_idle_sleep_tabs([tab], cx);
        self.load_bookmark_tab(tab, entry.bookmark, window, cx);
        Some(tab)
    }

    fn apply_bookmark_tab_details(&mut self, id: TabId, details: Option<&TabBookmarkDetails>) {
        let Some(details) = details else {
            return;
        };
        self.tree.set_pinned(id, details.pinned);
        self.update_tab(id, |tab| {
            tab.color = details.color;
            tab.custom_title = details.custom_title.clone().map(Into::into);
        });
    }

    fn restore_bookmark_tab_folds(
        &mut self,
        tabs: &[TabBookmark],
        restored: &HashMap<BookmarkId, TabId>,
    ) {
        for bookmark in tabs {
            let Some(&tab) = restored.get(&bookmark.id) else {
                continue;
            };
            if let Some(details) = &bookmark.details {
                self.tree.set_folded(tab, details.folded);
            }
        }
    }
}

fn restore_url(tab: &TabBookmark) -> &str {
    tab.url.as_deref().unwrap_or(GROUP_URL)
}

#[cfg(test)]
mod tests {
    use super::{GROUP_URL, TabBookmark, restore_url};

    #[test]
    fn bookmarks_without_a_url_restore_as_group_pages() {
        let bookmark = |url: Option<&str>| TabBookmark {
            id: 1,
            parent: None,
            title: "Research".into(),
            url: url.map(str::to_owned),
            details: None,
        };
        assert_eq!(restore_url(&bookmark(None)), GROUP_URL);
        assert_eq!(
            restore_url(&bookmark(Some("https://example.test/"))),
            "https://example.test/"
        );
    }
}
