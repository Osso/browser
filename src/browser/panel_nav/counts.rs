#[cfg(feature = "bookmarks")]
use std::{cell::OnceCell, collections::HashMap};

use gpui_kit::*;

use super::{Browser, style};
#[cfg(feature = "bookmarks")]
use crate::bookmarks::{BookmarkId, Bookmarks, Kind, ROOTS};
#[cfg(feature = "bookmarks")]
use crate::browser::bookmarks_panel::count_bookmark_search_results;
use crate::panel_layout::AuxiliaryPanel;
#[cfg(feature = "bookmarks")]
use crate::panel_layout::AuxiliaryPanelKind;
use crate::tabs::PanelId;

#[cfg(feature = "bookmarks")]
pub(super) struct BookmarkNavCounts<'a> {
    tree: &'a Bookmarks,
    totals: OnceCell<HashMap<BookmarkId, usize>>,
}

#[cfg(feature = "bookmarks")]
impl<'a> BookmarkNavCounts<'a> {
    pub(super) fn new(tree: &'a Bookmarks) -> Self {
        Self {
            tree,
            totals: OnceCell::new(),
        }
    }

    fn count(&self, root: Option<BookmarkId>, filter: Option<&str>, recent: bool) -> usize {
        if let Some(needle) = filter {
            let root = root.filter(|&id| {
                self.tree
                    .node(id)
                    .is_some_and(|node| node.kind == Kind::Folder)
            });
            return count_bookmark_search_results(self.tree, root, needle, recent);
        }
        let counts = self.totals.get_or_init(|| self.tree.folder_counts());
        match root {
            Some(root) => counts.get(&root).copied().unwrap_or_default(),
            None => ROOTS.iter().filter_map(|(id, _)| counts.get(id)).sum(),
        }
    }
}

impl Browser {
    pub(super) fn nav_panel_count(&self, panel: PanelId, active: bool) -> Option<String> {
        let prefs = self.prefs.borrow();
        if !prefs.bool("sidebar.nav_counts") {
            return None;
        }
        let filter = self.sidebar_search.needle().filter(|_| active);
        let count = match filter {
            Some(query) => self
                .tree
                .iter_panel_tab_ids(panel, false)
                .filter(|&id| self.tab_matches_search(id, query))
                .count(),
            None => {
                let local_pins = prefs.str("tabs.pinned_position") == "panel";
                self.tree.iter_panel_tab_ids(panel, local_pins).count()
            }
        };
        nav_count_label(count)
    }

    pub(super) fn nav_auxiliary_count(
        &self,
        panel: &AuxiliaryPanel,
        active: bool,
        #[cfg(feature = "bookmarks")] bookmark_counts: &BookmarkNavCounts<'_>,
    ) -> Option<String> {
        #[cfg(feature = "bookmarks")]
        if panel.kind == AuxiliaryPanelKind::Bookmarks
            && self.prefs.borrow().bool("sidebar.nav_counts")
        {
            let filter = self.sidebar_search.needle().filter(|_| active);
            return nav_count_label(bookmark_counts.count(panel.root, filter, panel.recent));
        }
        #[cfg(not(feature = "bookmarks"))]
        let _ = (panel, active);
        None
    }
}

fn nav_count_label(count: usize) -> Option<String> {
    (count != 0).then(|| count.to_string())
}

pub(super) fn count_badge(count: String, picker: bool, color: Rgba) -> Div {
    div()
        .absolute()
        .top_0()
        .right(style::scaled_px(if picker { style::MARGIN } else { 0. }))
        .text_size(style::scaled_px(style::NAV_COUNT_FONT))
        .line_height(style::scaled_px(style::NAV_COUNT_LINE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(count)
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "bookmarks"))]
    use super::nav_count_label;
    #[cfg(feature = "bookmarks")]
    use super::{BookmarkNavCounts, nav_count_label};
    #[cfg(feature = "bookmarks")]
    use crate::bookmarks::{Bookmarks, Drop, Kind, MENU, OTHER};

    #[cfg(feature = "bookmarks")]
    #[test]
    fn bookmark_badges_keep_unfiltered_totals_separate_from_search_counts() {
        let mut tree = Bookmarks::default();
        let atlas = tree
            .insert(MENU, Kind::Folder, "Atlas".into(), None, 1)
            .unwrap();
        for (parent, title, path) in [
            (atlas, "Atlas notes", "notes"),
            (atlas, "Atlas index", "index"),
            (OTHER, "Other", "other"),
        ] {
            tree.insert(
                parent,
                Kind::Bookmark,
                title.into(),
                Some(format!("https://example.test/{path}")),
                2,
            )
            .unwrap();
        }
        let counts = BookmarkNavCounts::new(&tree);

        assert_eq!(counts.count(Some(MENU), Some("atlas"), false), 1);
        assert_eq!(counts.count(Some(OTHER), None, false), 1);
        // A folder root bounds the search; no Atlas match lives under Other.
        assert_eq!(counts.count(Some(OTHER), Some("atlas"), false), 0);
        assert_eq!(counts.count(Some(MENU), Some("atlas"), true), 2);
        assert_eq!(counts.count(Some(MENU), None, false), 2);
        assert_eq!(counts.count(Some(MENU), None, true), 2);
        assert_eq!(counts.count(None, None, false), 3);
        assert_eq!(counts.count(Some(999), None, false), 0);
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn bookmark_badge_disappears_when_search_has_no_matches() {
        let mut tree = Bookmarks::default();
        tree.insert(
            MENU,
            Kind::Bookmark,
            "Atlas".into(),
            Some("https://example.test/atlas".into()),
            1,
        )
        .unwrap();
        let counts = BookmarkNavCounts::new(&tree);

        assert_eq!(
            nav_count_label(counts.count(Some(MENU), None, false)),
            Some("1".into())
        );
        assert_eq!(
            nav_count_label(counts.count(Some(MENU), Some("orchid"), false)),
            None
        );
        assert_eq!(
            nav_count_label(counts.count(Some(MENU), Some("atlas"), false)),
            Some("1".into())
        );
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn a_new_navigation_render_counts_moved_and_deleted_bookmarks() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(MENU, Kind::Folder, "Notes".into(), None, 1)
            .unwrap();
        let link = tree
            .insert(
                folder,
                Kind::Bookmark,
                "Atlas".into(),
                Some("https://example.test/atlas".into()),
                2,
            )
            .unwrap();
        let totals = |tree: &Bookmarks| {
            let counts = BookmarkNavCounts::new(tree);
            [
                counts.count(Some(MENU), None, false),
                counts.count(Some(OTHER), None, false),
                counts.count(None, None, false),
            ]
        };
        assert_eq!(totals(&tree), [1, 0, 1]);
        tree.move_to(folder, Drop::Inside(OTHER)).unwrap();
        assert_eq!(totals(&tree), [0, 1, 1]);
        tree.delete(link).unwrap();
        assert_eq!(totals(&tree), [0, 0, 0]);
    }
}
