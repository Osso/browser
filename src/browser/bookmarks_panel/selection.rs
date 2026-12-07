use std::collections::HashSet;

use gpui_kit::{Context, ScrollHandle};

use super::{Browser, VisualRow};
use crate::bookmarks::{BookmarkId, Bookmarks, Kind, Node};
use crate::browser::copy_tabs::{CopyDepth, CopyValues, format_copy_rows};

#[derive(Default)]
pub(super) struct BookmarkSelection {
    pub(super) ids: HashSet<BookmarkId>,
    locked: HashSet<BookmarkId>,
    anchor: Option<BookmarkId>,
}

impl BookmarkSelection {
    pub(super) fn toggle(&mut self, id: BookmarkId) {
        if !self.ids.remove(&id) {
            self.ids.insert(id);
        }
        self.anchor = Some(id);
    }

    pub(super) fn contains(&self, id: BookmarkId) -> bool {
        self.ids.contains(&id) || self.locked.contains(&id)
    }

    fn toggle_locked(&mut self, first: BookmarkId) {
        if self.locked.contains(&first) {
            self.locked.retain(|id| !self.ids.contains(id));
        } else {
            self.locked.extend(self.ids.iter().copied());
        }
    }

    pub(super) fn retain_existing(&mut self, tree: &Bookmarks) {
        tree.retain_existing_ids(&mut self.ids);
        tree.retain_existing_ids(&mut self.locked);
    }

    fn replace_normal(&mut self, ids: &[BookmarkId], anchor: Option<BookmarkId>) {
        self.ids = ids.iter().copied().collect();
        self.anchor = anchor;
    }

    pub(super) fn extend(&mut self, id: BookmarkId, rows: &[(usize, BookmarkId)]) -> Option<usize> {
        let end = rows.iter().position(|(_, row)| *row == id)?;
        let start = rows
            .iter()
            .position(|(_, row)| Some(*row) == self.anchor)
            .unwrap_or(end);
        self.anchor = Some(rows[start].1);
        self.ids = rows[start.min(end)..=start.max(end)]
            .iter()
            .map(|(_, row)| *row)
            .collect();
        Some(rows[end].0)
    }
}

impl Browser {
    pub(in crate::browser) fn selected_bookmark_ids(&self) -> Vec<BookmarkId> {
        let selection = &self.bookmarks.selection;
        if selection.ids.is_empty() && selection.locked.is_empty() {
            return Vec::new();
        }
        self.all_bookmark_selection_rows()
            .into_iter()
            .filter(|&id| selection.contains(id))
            .collect()
    }

    pub(in crate::browser) fn all_bookmark_selection_rows(&self) -> Vec<BookmarkId> {
        if self.sidebar_search.needle().is_some() || self.bookmarks_recent_view() {
            return self
                .visible_bookmark_rows()
                .into_iter()
                .map(|(_, id)| id)
                .collect();
        }
        all_tree_selection_rows(&self.bookmarks.tree, self.bookmarks_view_root())
    }

    pub(in crate::browser) fn visible_bookmark_rows(&self) -> Vec<(usize, BookmarkId)> {
        let filtering = self.sidebar_search.needle().is_some();
        let entries = self.bookmark_rows_for_display();
        self.bookmark_visual_rows(&entries)
            .into_iter()
            .enumerate()
            .filter_map(|(index, row)| match row {
                VisualRow::Entry(node, _, matched)
                    if select_bookmark_row(node, filtering, matched) =>
                {
                    Some((index, node.id))
                }
                _ => None,
            })
            .collect()
    }

    pub(in crate::browser) fn format_bookmark_copy(
        &self,
        ids: &[BookmarkId],
        template: &str,
    ) -> String {
        let prefs = self.prefs.borrow();
        let format = BookmarkCopy {
            template,
            bullet: prefs.str("sidebar.copy_multi_bullet"),
            indent: prefs.str("sidebar.copy_tree_indent"),
        };
        format_bookmarks(&self.bookmarks.tree, ids, format)
    }

    pub(in crate::browser) fn replace_bookmark_selection(
        &mut self,
        ids: &[BookmarkId],
        anchor: Option<BookmarkId>,
        cx: &mut Context<Self>,
    ) {
        self.bookmarks.selection.replace_normal(ids, anchor);
        cx.notify();
    }

    pub(in crate::browser) fn clear_bookmark_selection(&mut self) {
        self.bookmarks.selection = BookmarkSelection::default();
    }

    pub(in crate::browser) fn toggle_bookmark_selection_lock(&mut self, cx: &mut Context<Self>) {
        let Some(first) = self
            .selected_bookmark_ids()
            .into_iter()
            .find(|id| self.bookmarks.selection.ids.contains(id))
        else {
            return;
        };
        self.bookmarks.selection.toggle_locked(first);
        cx.notify();
    }

    pub(in crate::browser) fn scroll_to_bookmark_row(&self, index: usize) {
        self.bookmark_scroll_handle().scroll_to_item(index);
    }

    pub(in crate::browser) fn bookmark_scroll_handle(&self) -> &ScrollHandle {
        if self.sidebar_search.needle().is_some() {
            &self.sidebar_search.scroll
        } else {
            &self.bookmarks.scroll
        }
    }

    pub(in crate::browser) fn select_bookmark_rows(
        &mut self,
        id: BookmarkId,
        range: bool,
        cx: &mut Context<Self>,
    ) {
        if range {
            let rows = self.visible_bookmark_rows();
            if let Some(index) = self.bookmarks.selection.extend(id, &rows) {
                self.scroll_to_bookmark_row(index);
            }
        } else if self
            .bookmarks
            .tree
            .node(id)
            .is_some_and(|node| node.parent.is_some())
        {
            self.bookmarks.selection.toggle(id);
        }
        cx.notify();
    }

    pub(in crate::browser) fn bookmark_menu_selection(&self, id: BookmarkId) -> Vec<BookmarkId> {
        if self.bookmarks.selection.contains(id) {
            return self.selected_bookmark_ids();
        }
        vec![id]
    }
}

pub(super) fn all_tree_selection_rows(
    tree: &Bookmarks,
    root: Option<BookmarkId>,
) -> Vec<BookmarkId> {
    let mut ids = Vec::new();
    tree.visit_rows(root, |node, _, has_children| {
        if select_bookmark_row(node, false, false) {
            ids.push(node.id);
        }
        has_children
    });
    ids
}

fn select_bookmark_row(node: &Node, filtering: bool, matched: bool) -> bool {
    let selectable = node.parent.is_some() && node.kind != Kind::Separator;
    selectable && (!filtering || matched)
}

struct BookmarkCopy<'a> {
    template: &'a str,
    bullet: &'a str,
    indent: &'a str,
}

fn format_bookmarks(tree: &Bookmarks, ids: &[BookmarkId], format: BookmarkCopy<'_>) -> String {
    let nodes = tree.ordered_selection(ids, true);
    let visible = bookmark_copy_rows(nodes, &format);
    let rows = visible.into_iter().map(|(depth, node)| {
        let values = CopyValues {
            url: node.url.as_deref().unwrap_or_default(),
            title: &node.title,
            custom_title: None,
        };
        (depth, values)
    });
    format_copy_rows(rows, format.template, format.indent, format.bullet)
}

fn bookmark_copy_rows<'a>(
    nodes: Vec<&'a Node>,
    format: &BookmarkCopy<'_>,
) -> Vec<(usize, &'a Node)> {
    let needs_url = format.template.contains("%U");
    let needs_title = format.template.contains("%T") || format.template.contains("%CT");
    let mut depths = CopyDepth::default();
    let mut rows = Vec::new();
    for node in nodes {
        let emitted = node.kind != Kind::Separator
            && (!needs_url || node.url.is_some())
            && (!needs_title || !node.title.is_empty());
        let depth = if format.indent.is_empty() {
            0
        } else {
            depths.visit(node.id, node.parent, emitted)
        };
        if emitted {
            rows.push((depth, node));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::{
        BookmarkCopy, BookmarkSelection, Bookmarks, HashSet, Kind, all_tree_selection_rows,
        format_bookmarks, select_bookmark_row,
    };
    use crate::bookmarks::{BookmarkFolds, BookmarkViewKey, MENU, OTHER};

    #[test]
    fn selecting_all_tree_rows_includes_folded_descendants_within_the_view() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Research".into(), None, 1)
            .unwrap();
        let nested = tree
            .insert(folder, Kind::Folder, "Sources".into(), None, 1)
            .unwrap();
        let link = tree
            .insert(
                nested,
                Kind::Bookmark,
                "Article".into(),
                Some("https://example.test/".into()),
                1,
            )
            .unwrap();
        tree.insert(folder, Kind::Separator, String::new(), None, 1)
            .unwrap();
        let outside = tree
            .insert(
                MENU,
                Kind::Bookmark,
                "Outside".into(),
                Some("https://example.test/other".into()),
                1,
            )
            .unwrap();
        let folds = BookmarkFolds {
            collapsed: true,
            exceptions: Default::default(),
        };
        assert!(folds.is_folded(folder));
        assert!(folds.is_folded(nested));
        tree.set_folds(BookmarkViewKey::All, folds);
        let ids = all_tree_selection_rows(&tree, Some(OTHER));
        assert_eq!(ids, [folder, nested, link]);
        assert_eq!(
            all_tree_selection_rows(&tree, None),
            [outside, folder, nested, link]
        );
        let mut selection = BookmarkSelection::default();
        selection.replace_normal(&ids, ids.first().copied());
        assert!(selection.contains(link));
        assert!(!selection.contains(outside));
    }

    #[test]
    fn a_search_selects_only_matching_rows_not_their_context_folders() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Research".into(), None, 1)
            .unwrap();
        let folder = tree.node(folder).unwrap();
        assert!(select_bookmark_row(folder, false, false));
        assert!(select_bookmark_row(folder, true, true));
        // A folder shown only as the path to a match is not selectable.
        assert!(!select_bookmark_row(folder, true, false));
    }

    #[test]
    fn locked_bookmarks_survive_replacing_and_clearing_the_normal_selection() {
        let mut selection = BookmarkSelection::default();
        selection.toggle(12);
        selection.toggle(16);
        selection.toggle_locked(12);
        selection.replace_normal(&[18], Some(18));
        assert!([12, 16, 18].into_iter().all(|id| selection.contains(id)));
        selection.replace_normal(&[], None);
        assert!(selection.contains(12));
        assert!(selection.contains(16));
        assert!(!selection.contains(18));
        selection.toggle(12);
        selection.toggle_locked(12);
        selection.replace_normal(&[], None);
        assert!(!selection.contains(12));
        assert!(selection.contains(16));
    }

    #[test]
    fn locking_mixed_selection_follows_the_first_normal_row() {
        let mut selection = BookmarkSelection::default();
        selection.replace_normal(&[12, 18], Some(12));
        selection.toggle_locked(12);
        selection.replace_normal(&[12, 16], Some(16));
        selection.toggle_locked(16);
        selection.replace_normal(&[], None);
        assert_eq!(selection.locked, HashSet::from([12, 16, 18]));

        selection.replace_normal(&[16, 20], Some(20));
        selection.toggle_locked(16);
        selection.replace_normal(&[], None);
        assert_eq!(selection.locked, HashSet::from([12, 18]));
        assert!(!selection.contains(16));
        assert!(!selection.contains(20));
    }

    #[test]
    fn syncing_selection_removes_missing_normal_and_locked_rows_independently() {
        let mut tree = Bookmarks::default();
        let [a, b, c] = ["First", "Second", "Third"]
            .map(|title| tree.insert(3, Kind::Folder, title.into(), None, 1).unwrap());
        let mut selection = BookmarkSelection::default();
        selection.replace_normal(&[a, b], Some(b));
        selection.toggle_locked(a);
        selection.replace_normal(&[b, c], Some(b));
        tree.delete(b).unwrap();
        selection.retain_existing(&tree);
        assert_eq!(selection.ids, HashSet::from([c]));
        assert_eq!(selection.locked, HashSet::from([a]));
        assert_eq!(selection.anchor, Some(b));
        assert_eq!(selection.extend(c, &[(0, a), (1, c)]), Some(1));
        assert_eq!(selection.anchor, Some(c));
    }

    #[test]
    fn range_spans_visible_selectable_rows_but_not_hidden_or_header_rows() {
        let mut selection = BookmarkSelection::default();
        selection.toggle(12);
        assert_eq!(selection.extend(18, &[(1, 12), (4, 16), (7, 18)]), Some(7));
        assert_eq!(selection.ids, HashSet::from([12, 16, 18]));
        assert_eq!(selection.extend(16, &[(1, 12), (4, 16), (7, 18)]), Some(4));
        assert_eq!(selection.ids, HashSet::from([12, 16]));
    }

    #[test]
    fn range_reverses_direction_around_the_original_anchor() {
        let rows = [(1, 18), (3, 12), (5, 30), (8, 16), (9, 20)];
        let mut selection = BookmarkSelection::default();
        selection.toggle(30);
        assert_eq!(selection.extend(18, &rows), Some(1));
        assert_eq!(selection.ids, HashSet::from([18, 12, 30]));
        assert_eq!(selection.extend(20, &rows), Some(9));
        assert_eq!(selection.ids, HashSet::from([30, 16, 20]));
    }

    #[test]
    fn copy_titles_includes_folder_labels_but_copy_urls_only_includes_links() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(3, Kind::Folder, "Sources".into(), None, 1)
            .unwrap();
        tree.insert(
            folder,
            Kind::Bookmark,
            "Chapter".into(),
            Some("https://example.test/chapter".into()),
            2,
        )
        .unwrap();
        let title = BookmarkCopy {
            template: "%B%CT",
            bullet: "- ",
            indent: "  ",
        };
        assert_eq!(
            format_bookmarks(&tree, &[folder], title),
            "- Sources\n  - Chapter"
        );
        let unindented = BookmarkCopy {
            template: "%B%CT",
            bullet: "- ",
            indent: "",
        };
        assert_eq!(
            format_bookmarks(&tree, &[folder], unindented),
            "- Sources\n- Chapter"
        );
        let url = BookmarkCopy {
            template: "%B%U",
            bullet: "- ",
            indent: "  ",
        };
        assert_eq!(
            format_bookmarks(&tree, &[folder], url),
            "https://example.test/chapter"
        );
    }

    #[test]
    fn copy_depth_ignores_omitted_folders_and_unselected_ancestors() {
        let mut tree = Bookmarks::default();
        let outer = tree
            .insert(3, Kind::Folder, "Outer".into(), None, 1)
            .unwrap();
        let nested = tree
            .insert(outer, Kind::Folder, "Nested".into(), None, 1)
            .unwrap();
        let deeper = tree
            .insert(nested, Kind::Folder, "Deeper".into(), None, 1)
            .unwrap();
        let [first, second] = ["First", "Second"].map(|name| {
            tree.insert(
                deeper,
                Kind::Bookmark,
                name.into(),
                Some(format!("https://example.test/{name}")),
                2,
            )
            .unwrap()
        });
        let url_format = BookmarkCopy {
            template: "%B%U",
            bullet: "- ",
            indent: "  ",
        };
        assert_eq!(
            format_bookmarks(&tree, &[nested], url_format),
            "- https://example.test/First\n- https://example.test/Second"
        );
        let title_format = BookmarkCopy {
            template: "%B%T",
            bullet: "- ",
            indent: "  ",
        };
        assert_eq!(
            format_bookmarks(&tree, &[second, deeper, first], title_format),
            "- Deeper\n  - First\n  - Second"
        );
    }

    #[test]
    fn copies_separate_bookmark_branches_and_filters_empty_titles_only_when_needed() {
        use crate::bookmarks::{MENU, OTHER};

        let mut tree = Bookmarks::default();
        let first = tree
            .insert(MENU, Kind::Folder, "First".into(), None, 1)
            .unwrap();
        let second = tree
            .insert(OTHER, Kind::Folder, "Second".into(), None, 1)
            .unwrap();
        for (parent, title, path) in [
            (first, "", "untitled"),
            (first, "Notes", "notes"),
            (second, "Index", "index"),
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
        let copy = |template| {
            format_bookmarks(
                &tree,
                &[second, first],
                BookmarkCopy {
                    template,
                    bullet: "- ",
                    indent: "  ",
                },
            )
        };
        for token in ["%B%T", "%B%CT"] {
            assert_eq!(copy(token), "- First\n  - Notes\n- Second\n  - Index");
        }
        assert_eq!(
            copy("%B%U"),
            "- https://example.test/untitled\n- https://example.test/notes\n- https://example.test/index"
        );
    }

    #[test]
    fn formats_values_literally_without_expanding_tokens_in_the_title() {
        let mut tree = Bookmarks::default();
        let bookmark = tree
            .insert(
                3,
                Kind::Bookmark,
                "Two %U".into(),
                Some("https://example.test/%20".into()),
                10,
            )
            .unwrap();
        assert_eq!(
            format_bookmarks(
                &tree,
                &[bookmark],
                BookmarkCopy {
                    template: "%B[%CT](%U) %X",
                    bullet: "- ",
                    indent: "  "
                }
            ),
            "[Two %U](https://example.test/%20) %X"
        );
    }
}
