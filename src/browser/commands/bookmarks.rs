use gpui_kit::*;

use super::{Browser, Direction};
use crate::bookmarks::BookmarkId;

impl Browser {
    pub(super) fn step_bookmark_selection(
        &mut self,
        direction: Direction,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let rows = self.bookmark_keyboard_rows();
        let selected = self.selected_bookmark_ids();
        let current = self
            .commands
            .bookmark_cursor
            .filter(|id| selected.contains(id))
            .or_else(|| selected.first().copied());
        let current = rows.iter().position(|(_, id)| Some(*id) == current);
        let cyclic = self.prefs.borrow().bool("keybindings.selectCyclic");
        let next = match current {
            Some(index) => direction.adjacent(index, rows.len(), cyclic),
            None => direction.edge(rows.len()),
        };
        let Some((index, id)) = next.and_then(|index| rows.get(index)).copied() else {
            return;
        };
        self.clear_panel_selection();
        self.clear_search_cursor();
        if extend && !selected.is_empty() {
            self.select_bookmark_rows(id, true, cx);
        } else {
            self.replace_bookmark_selection(&[id], Some(id), cx);
        }
        self.commands.bookmark_cursor = Some(id);
        self.scroll_to_bookmark_row(index);
    }

    pub(in crate::browser) fn toggle_bookmark_search_results(&mut self, cx: &mut Context<Self>) {
        self.select_all_bookmark_rows(true, cx);
    }

    pub(in crate::browser) fn select_all_bookmark_rows(
        &mut self,
        toggle: bool,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<_> = self
            .bookmark_keyboard_rows()
            .into_iter()
            .map(|(_, id)| id)
            .collect();
        let selected = self.selected_bookmark_ids();
        let ids = if toggle && ids == selected {
            &[]
        } else {
            ids.as_slice()
        };
        self.clear_panel_selection();
        self.clear_search_cursor();
        self.replace_bookmark_selection(ids, ids.first().copied(), cx);
    }

    fn bookmark_keyboard_rows(&self) -> Vec<(usize, BookmarkId)> {
        match self.sidebar_search.needle() {
            Some(needle) => self
                .bookmarks
                .search_results(needle)
                .into_iter()
                .filter_map(|(ix, key)| match key {
                    crate::browser::sidebar_search::ResultKey::Bookmark(id) => Some((ix, id)),
                    _ => None,
                })
                .collect(),
            None => self.visible_bookmark_rows(),
        }
    }

    pub(super) fn activate_bookmark_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.selected_bookmark_ids();
        let Some(&id) = ids.first() else { return };
        let Some(kind) = self.bookmarks.tree.node(id).map(|node| node.kind) else {
            return;
        };
        self.replace_bookmark_selection(&[], None, cx);
        self.activate_bookmark_row(id, kind, window, cx);
    }

    pub(super) fn open_selected_bookmark_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.selected_bookmark_ids().first().copied() else {
            return;
        };
        let index = self
            .visible_bookmark_rows()
            .into_iter()
            .find_map(|(index, row)| (row == id).then_some(index));
        let anchor = self.bookmark_command_anchor(index);
        self.open_bookmark_menu(id, anchor, window, cx);
    }

    pub(super) fn delete_bookmark_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.selected_bookmark_ids();
        if ids.is_empty() {
            return;
        }
        let origin = self.bookmark_command_anchor(None);
        self.request_delete_bookmarks(ids, origin, window, cx);
    }

    fn bookmark_command_anchor(&self, index: Option<usize>) -> Point<Pixels> {
        index
            .and_then(|index| self.bookmark_scroll_handle().bounds_for_item(index))
            .map_or_else(super::selection::sidebar_menu_origin, |bounds| {
                bounds.bottom_left()
            })
    }
}
