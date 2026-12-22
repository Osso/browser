use std::collections::{HashMap, HashSet};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::scope::bookmark_months;
use super::{Browser, Click};
use crate::bookmarks::{BookmarkId, Kind, Node};
use crate::browser::style::{self, scaled_px};

pub(super) enum VisualRow<'a> {
    Entry(&'a Node, usize, bool),
    Month {
        id: i32,
        title: String,
        count: usize,
        open: bool,
    },
}

pub(super) struct BookmarkRowFlags {
    pub open: bool,
    pub count: Option<usize>,
}

pub(super) struct BookmarkRowMeta {
    open: HashSet<BookmarkId>,
    counts: Option<HashMap<BookmarkId, usize>>,
}

impl BookmarkRowMeta {
    pub(super) fn flags(&self, node: &Node) -> BookmarkRowFlags {
        let count = self
            .counts
            .as_ref()
            .filter(|_| node.kind == Kind::Folder)
            .map(|counts| counts.get(&node.id).copied().unwrap_or_default());
        BookmarkRowFlags {
            open: self.open.contains(&node.id),
            count,
        }
    }
}

pub(super) fn recent_visual_rows<'a>(
    rows: &[(&'a Node, usize, bool)],
    month_open: impl Fn(i32, usize) -> bool,
) -> Vec<VisualRow<'a>> {
    let mut visual = Vec::new();
    let bookmarks = rows.iter().map(|&(node, _, _)| node);
    for (index, month) in bookmark_months(bookmarks).into_iter().enumerate() {
        let open = month_open(month.id, index);
        visual.push(VisualRow::Month {
            id: month.id,
            title: month.title,
            count: month.entries.len(),
            open,
        });
        if open {
            visual.extend(
                rows[month.entries]
                    .iter()
                    .map(|&(node, _, _)| VisualRow::Entry(node, 0, false)),
            );
        }
    }
    visual
}

impl Browser {
    pub(super) fn bookmark_row_meta(&self) -> BookmarkRowMeta {
        let prefs = self.prefs.borrow();
        let open = if prefs.bool("bookmarks.highlightOpenBookmarks") {
            let urls = self.tabs.values().map(|tab| tab.url.as_str()).collect();
            self.bookmarks.tree.open_rows(&urls)
        } else {
            HashSet::new()
        };
        let counts = prefs
            .bool("bookmarks.showBookmarkLen")
            .then(|| self.bookmarks.tree.folder_counts());
        BookmarkRowMeta { open, counts }
    }

    pub(super) fn bookmark_visual_rows<'a>(
        &'a self,
        rows: &[(&'a Node, usize, bool)],
    ) -> Vec<VisualRow<'a>> {
        if !self.bookmarks_recent_view() || self.sidebar_search.needle().is_some() {
            return rows
                .iter()
                .map(|&(node, depth, matched)| VisualRow::Entry(node, depth, matched))
                .collect();
        }
        recent_visual_rows(rows, |id, index| self.bookmark_month_open(id, index))
    }

    pub(super) fn render_bookmark_month(
        &self,
        id: i32,
        title: String,
        count: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let icon = if open { "▾" } else { "▸" };
        h_flex()
            .id(("bookmarks-month", id as usize))
            .role(Role::Button)
            .aria_label(title.clone())
            .aria_expanded(open)
            .h(scaled_px(style::TAB_HEIGHT))
            .flex_none()
            .gap_1()
            .rounded(scaled_px(style::RADIUS))
            .px(scaled_px(style::TAB_PADDING))
            .cursor_pointer()
            .hover(|row| row.bg(style::hover_overlay()))
            .child(div().child(icon))
            .child(div().flex_1().truncate().child(title))
            .child(div().child(count.to_string()))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_bookmark_month(id, cx)))
    }

    pub(super) fn render_sticky_bookmark(
        &self,
        rows: &[(&Node, usize, bool)],
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.bookmarks_recent_view()
            || self.sidebar_search.needle().is_some()
            || !self
                .prefs
                .borrow()
                .bool("bookmarks.pinOpenedBookmarksFolder")
        {
            return None;
        }
        let (top, _) = self.bookmarks.scroll.logical_scroll_top();
        let ancestors = sticky_ancestors(rows, top);
        (!ancestors.is_empty()).then(|| {
            v_flex()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bg(style::frame_bg())
                .shadow_md()
                .occlude()
                .children(ancestors.into_iter().map(|(index, node, depth)| {
                    self.render_sticky_bookmark_row(index, node, depth, cx)
                }))
        })
    }

    fn render_sticky_bookmark_row(
        &self,
        index: usize,
        node: &Node,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        h_flex()
            .id(("sticky-bookmark-folder", node.id as usize))
            .role(Role::Button)
            .aria_label(format!("Go to {}", node.title))
            .gap_1()
            .h(scaled_px(style::TAB_HEIGHT))
            .pl(scaled_px(style::TAB_PADDING + depth as f32 * style::INDENT))
            .child(self.render_bookmark_icon(node))
            .child(div().truncate().child(node.title.clone()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.scroll_to_bookmark_row(index);
                cx.notify();
            }))
    }

    pub(super) fn middle_click_bookmark(
        &mut self,
        id: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.bookmarks.selection.ids.is_empty() {
            self.replace_bookmark_selection(&[], None, cx);
            return;
        }
        let kind = self.bookmarks.tree.node(id).map(|node| node.kind);
        if kind == Some(Kind::Folder) {
            self.open_bookmark(
                id,
                super::BookmarkOpen::Foreground(self.active_panel),
                window,
                cx,
            );
            return;
        }
        if kind != Some(Kind::Bookmark) {
            return;
        }
        let action = self
            .prefs
            .borrow()
            .str("mouse.bookmarksMidClickAction")
            .to_owned();
        match action.as_str() {
            "edit" => self.edit_bookmark_row(id, window, cx),
            "delete" => {
                self.request_delete_bookmarks(vec![id], window.mouse_position(), window, cx)
            }
            _ => self.click_bookmark_link(id, Click::Middle, window, cx),
        }
    }
}

fn sticky_ancestors<'a>(
    rows: &[(&'a Node, usize, bool)],
    first_visible: usize,
) -> Vec<(usize, &'a Node, usize)> {
    let Some((first, _, _)) = rows.get(first_visible) else {
        return Vec::new();
    };
    let mut parent = first.parent;
    let mut ancestors = Vec::new();
    for (index, &(node, depth, _)) in rows[..first_visible].iter().enumerate().rev() {
        if parent == Some(node.id) {
            ancestors.push((index, node, depth));
            parent = node.parent;
        }
        if parent.is_none() {
            break;
        }
    }
    ancestors.reverse();
    ancestors
}

#[cfg(test)]
mod tests {
    use super::{BookmarkRowMeta, VisualRow, recent_visual_rows, sticky_ancestors};
    use crate::bookmarks::{Bookmarks, Kind, OTHER};
    use chrono::TimeZone as _;

    #[test]
    fn row_counts_apply_to_folders_only() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Folder".into(), None, 0)
            .unwrap();
        let link = tree
            .insert(
                OTHER,
                Kind::Bookmark,
                "Link".into(),
                Some("https://example.test/".into()),
                0,
            )
            .unwrap();
        let meta = BookmarkRowMeta {
            open: [link].into(),
            counts: Some([(link, 4)].into()),
        };
        let folder_flags = meta.flags(tree.node(folder).unwrap());
        assert_eq!((folder_flags.open, folder_flags.count), (false, Some(0)));
        let link_flags = meta.flags(tree.node(link).unwrap());
        assert_eq!((link_flags.open, link_flags.count), (true, None));
    }

    #[test]
    fn recent_visual_rows_keep_counts_and_hide_entries_of_collapsed_months() {
        let mut tree = Bookmarks::default();
        for (month, title) in [
            (1, "January"),
            (3, "First March"),
            (3, "Second March"),
            (2, "February"),
        ] {
            let added = chrono::Utc
                .with_ymd_and_hms(2025, month, 15, 12, 0, 0)
                .unwrap()
                .timestamp_micros();
            tree.insert(
                OTHER,
                Kind::Bookmark,
                title.into(),
                Some(format!("https://example.test/{month}")),
                added,
            )
            .unwrap();
        }
        let rows: Vec<_> = tree
            .recent(Some(OTHER))
            .into_iter()
            .map(|node| (node, 0, false))
            .collect();
        let visits = std::cell::RefCell::new(Vec::new());
        let visual = recent_visual_rows(&rows, |id, index| {
            visits.borrow_mut().push((id, index));
            index != 1
        });
        let labels: Vec<_> = visual
            .iter()
            .map(|row| match row {
                VisualRow::Month {
                    title, count, open, ..
                } => format!("{title}: {count}, {open}"),
                VisualRow::Entry(node, depth, matched) => {
                    assert_eq!((*depth, *matched), (0, false));
                    node.title.clone()
                }
            })
            .collect();
        assert_eq!(
            labels,
            [
                "March, 2025: 2, true",
                "First March",
                "Second March",
                "February, 2025: 1, false",
                "January, 2025: 1, true",
                "January"
            ]
        );
        assert_eq!(
            visits.into_inner(),
            [(2025 * 12 + 2, 0), (2025 * 12 + 1, 1), (2025 * 12, 2)]
        );
    }

    #[test]
    fn recent_visual_rows_distinguish_the_same_month_in_different_years() {
        let mut tree = Bookmarks::default();
        for year in [2024, 2025] {
            let added = chrono::Utc
                .with_ymd_and_hms(year, 1, 15, 12, 0, 0)
                .unwrap()
                .timestamp_micros();
            tree.insert(
                OTHER,
                Kind::Bookmark,
                format!("Article from {year}"),
                Some(format!("https://example.test/{year}")),
                added,
            )
            .unwrap();
        }
        let rows: Vec<_> = tree
            .recent(Some(OTHER))
            .into_iter()
            .map(|node| (node, 0, false))
            .collect();
        let visual = recent_visual_rows(&rows, |_, _| true);
        assert_eq!(visual.len(), 4);
        for (pair, year) in visual.as_chunks::<2>().0.iter().zip([2025, 2024]) {
            let [
                VisualRow::Month {
                    id,
                    title,
                    count,
                    open,
                },
                VisualRow::Entry(node, _, _),
            ] = pair
            else {
                panic!("Expected a month header followed by its bookmark");
            };
            assert_eq!(*id, year * 12);
            assert_eq!(title, &format!("January, {year}"));
            assert_eq!(*count, 1);
            assert!(*open);
            assert_eq!(node.title, format!("Article from {year}"));
        }
    }

    #[test]
    fn sticky_stack_lists_only_scrolled_out_ancestors_from_root_to_leaf() {
        let mut bookmarks = Bookmarks::default();
        let folder = bookmarks
            .insert(OTHER, Kind::Folder, "Reading".into(), None, 1)
            .unwrap();
        let page = bookmarks
            .insert(
                folder,
                Kind::Bookmark,
                "Chapter".into(),
                Some("https://example.test/chapter".into()),
                2,
            )
            .unwrap();
        let rows = [
            (bookmarks.node(OTHER).unwrap(), 0, false),
            (bookmarks.node(folder).unwrap(), 1, false),
            (bookmarks.node(page).unwrap(), 2, false),
        ];
        assert!(sticky_ancestors(&rows, 0).is_empty());
        let stack = sticky_ancestors(&rows, 2)
            .into_iter()
            .map(|(index, node, depth)| (index, node.id, depth))
            .collect::<Vec<_>>();
        assert_eq!(stack, [(0, OTHER, 0), (1, folder, 1)]);
    }
}
