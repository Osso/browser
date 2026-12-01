use std::collections::{HashMap, HashSet};

use gpui_kit::component::h_flex;
use gpui_kit::*;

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
        let mut visual = Vec::new();
        for (index, month) in self.bookmark_months().into_iter().enumerate() {
            let open = self.bookmark_month_open(month.id, index);
            visual.push(VisualRow::Month {
                id: month.id,
                title: month.title,
                count: month.entries.len(),
                open,
            });
            if open {
                visual.extend(
                    month
                        .entries
                        .into_iter()
                        .map(|node| VisualRow::Entry(node, 0, false)),
                );
            }
        }
        visual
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
    ) -> Option<Stateful<Div>> {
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
        let (index, node) = sticky_ancestor(rows, top)?;
        Some(
            h_flex()
                .id("sticky-bookmark-folder")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bg(style::frame_bg())
                .shadow_md()
                .occlude()
                .gap_1()
                .h(scaled_px(style::TAB_HEIGHT))
                .px(scaled_px(style::TAB_PADDING))
                .child(self.render_bookmark_icon(node))
                .child(div().truncate().child(node.title.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.scroll_to_bookmark_row(index);
                    cx.notify();
                })),
        )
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

fn sticky_ancestor<'a>(
    rows: &[(&'a Node, usize, bool)],
    first_visible: usize,
) -> Option<(usize, &'a Node)> {
    let &(first, _, _) = rows.get(first_visible)?;
    let parent = first.parent?;
    rows[..first_visible]
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, (node, _, _))| (node.id == parent).then_some((index, *node)))
}

#[cfg(test)]
mod tests {
    use super::sticky_ancestor;
    use crate::bookmarks::{Bookmarks, Kind, OTHER};

    #[test]
    fn sticky_folder_is_the_first_visible_rows_scrolled_out_parent() {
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
        assert!(sticky_ancestor(&rows, 0).is_none());
        assert_eq!(
            sticky_ancestor(&rows, 2).map(|(index, node)| (index, node.id)),
            Some((1, folder))
        );
    }
}
