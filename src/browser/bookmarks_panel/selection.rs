use std::collections::{HashMap, HashSet};

use gpui_kit::{Context, ScrollHandle};

use super::{Browser, VisualRow};
use crate::bookmarks::{BookmarkId, Bookmarks, Kind, Node};
use crate::browser::copy_tabs::{CopyValues, substitute};

#[derive(Default)]
pub(super) struct BookmarkSelection {
    pub(super) ids: HashSet<BookmarkId>,
    anchor: Option<BookmarkId>,
}

impl BookmarkSelection {
    fn toggle(&mut self, id: BookmarkId) {
        if !self.ids.remove(&id) {
            self.ids.insert(id);
        }
        self.anchor = Some(id);
    }

    fn extend(&mut self, id: BookmarkId, rows: &[(usize, BookmarkId)]) -> Option<usize> {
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
        if self.bookmarks.selection.ids.is_empty() {
            return Vec::new();
        }
        self.visible_bookmark_rows()
            .into_iter()
            .map(|(_, id)| id)
            .filter(|id| self.bookmarks.selection.ids.contains(id))
            .collect()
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
        self.bookmarks.selection = BookmarkSelection {
            ids: ids.iter().copied().collect(),
            anchor,
        };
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
        if self.bookmarks.selection.ids.contains(&id) {
            return self.selected_bookmark_ids();
        }
        vec![id]
    }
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
    let needs_url = format.template.contains("%U");
    let needs_title = format.template.contains("%T") || format.template.contains("%CT");
    let nodes = tree.ordered_selection(ids, true);
    let visible: Vec<_> = nodes
        .into_iter()
        .filter(|node| {
            node.kind != Kind::Separator
                && (!needs_url || node.url.is_some())
                && (!needs_title || !node.title.is_empty())
        })
        .collect();
    let bullet = if visible.len() > 1 { format.bullet } else { "" };
    let mut depths = HashMap::new();
    visible
        .into_iter()
        .map(|node| {
            let depth = copied_bookmark_depth(tree, node.parent, &depths);
            depths.insert(node.id, depth);
            format.indent.repeat(depth) + &format_bookmark_line(format.template, node, bullet)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn copied_bookmark_depth(
    tree: &Bookmarks,
    mut parent: Option<BookmarkId>,
    depths: &HashMap<BookmarkId, usize>,
) -> usize {
    while let Some(id) = parent {
        if let Some(depth) = depths.get(&id) {
            return depth + 1;
        }
        parent = tree.node(id).and_then(|node| node.parent);
    }
    0
}

fn format_bookmark_line(template: &str, node: &Node, bullet: &str) -> String {
    let values = CopyValues {
        url: node.url.as_deref().unwrap_or_default(),
        title: &node.title,
        custom_title: None,
    };
    substitute(template, bullet, values)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn formats_values_literally_without_expanding_tokens_in_the_title() {
        let node = Node {
            id: 4,
            kind: Kind::Bookmark,
            parent: Some(3),
            title: "Two %U".into(),
            url: Some("https://example.test/%20".into()),
            index: 0,
            added: 10,
        };
        assert_eq!(
            format_bookmark_line("%B[%CT](%U) %X", &node, "- "),
            "- [Two %U](https://example.test/%20) %X"
        );
    }
}
