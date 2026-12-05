//! Keyboard operations use History's visible visit order and context menu.

use gpui_kit::*;

use super::{Direction, HistoryPanel, HistoryRow, next_result};
use crate::history::Visit;

impl HistoryPanel {
    pub(in crate::browser) fn step_visit(
        &mut self,
        direction: Direction,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let current = self.keyboard_index();
        let Some(index) = self.adjacent_visit(current, direction) else {
            return;
        };
        let anchor = if extend {
            self.keyboard_anchor.or(current).unwrap_or(index)
        } else {
            index
        };
        self.keyboard_anchor = Some(anchor);
        self.selected = Some(index);
        self.selection = self.visit_rows[anchor.min(index)..=anchor.max(index)]
            .iter()
            .filter_map(|&row| self.visit_at_row(row).map(|visit| visit.id))
            .collect();
        self.scroll
            .scroll_to_item(self.visit_rows[index], ScrollStrategy::Nearest);
        cx.notify();
    }

    fn adjacent_visit(&self, current: Option<usize>, direction: Direction) -> Option<usize> {
        let count = self.result_count();
        if self.filtering() {
            return next_result(current, count, direction);
        }
        let cyclic = self.prefs.borrow().bool("keybindings.selectCyclic");
        match current {
            Some(index) => direction.adjacent(index, count, cyclic),
            None => direction.edge(count),
        }
    }

    pub(in crate::browser) fn selected_visit_count(&self) -> usize {
        if self.selection.is_empty() {
            return 0;
        }
        self.visit_rows
            .iter()
            .filter_map(|&row| self.visit_at_row(row))
            .filter(|visit| self.selection.contains(&visit.id))
            .count()
    }

    fn keyboard_index(&self) -> Option<usize> {
        self.selected.or_else(|| {
            self.visit_rows.iter().position(|&row| {
                self.visit_at_row(row)
                    .is_some_and(|visit| self.selection.contains(&visit.id))
            })
        })
    }

    pub(in crate::browser) fn selected_url(&self) -> Option<String> {
        let index = self.menu_visit_index()?;
        let row = *self.visit_rows.get(index)?;
        Some(self.visit_at_row(row)?.url.clone())
    }

    pub(in crate::browser) fn open_selected_visit_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.menu_visit_index() else {
            return false;
        };
        let Some(&row) = self.visit_rows.get(index) else {
            return false;
        };
        let Some(visit) = self.visit_at_row(row).cloned() else {
            return false;
        };
        let anchor = self.visit_menu_anchor(row);
        self.show_menu(&visit, anchor, cx);
        true
    }

    fn menu_visit_index(&self) -> Option<usize> {
        self.keyboard_index()
            .or_else(|| self.filtering().then_some(0))
    }

    fn visit_at_row(&self, row: usize) -> Option<&Visit> {
        let HistoryRow::Visit { day, visit } = *self.rows.get(row)? else {
            return None;
        };
        self.days.get(day)?.visits.get(visit)
    }

    fn visit_menu_anchor(&self, row: usize) -> Point<Pixels> {
        let scroll = self.scroll.0.borrow();
        let viewport = scroll.base_handle.bounds();
        let row_height = super::scaled_px(super::style::TAB_HEIGHT + super::style::MARGIN);
        let row_bottom = viewport.top() + scroll.base_handle.offset().y + row_height * (row + 1);
        point(
            viewport.left(),
            row_bottom.clamp(viewport.top(), viewport.bottom()),
        )
    }

    pub(in crate::browser) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        let changed = self.selected.take().is_some() || !self.selection.is_empty();
        self.keyboard_anchor = None;
        self.selection.clear();
        self.dismiss_menu(cx);
        if changed {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction, HistoryPanel};
    use crate::history::{Day, History, Visit};
    use crate::prefs::{PrefValue, Prefs};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn filtered_history_navigation_does_not_wrap_with_cyclic_selection_enabled() {
        let directory = tempfile::tempdir().unwrap();
        let history = History::open(directory.path().join("history.jsonl")).unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        prefs
            .set("keybindings.selectCyclic", PrefValue::Bool(true))
            .unwrap();
        let mut panel =
            HistoryPanel::new(Rc::new(RefCell::new(history)), Rc::new(RefCell::new(prefs)));
        panel.days = vec![Day {
            date_key: 0,
            label: "Today".into(),
            total_visits: None,
            visits: ["Example article", "Example guide"]
                .into_iter()
                .enumerate()
                .map(|(id, title)| Visit {
                    id,
                    timestamp_ms: 0,
                    t_us: None,
                    title: title.into(),
                    url: format!("https://example.test/{id}"),
                })
                .collect(),
        }];
        panel.query = Some(String::new());
        panel.rebuild_rows();
        assert_eq!(panel.adjacent_visit(Some(1), Direction::Next), Some(0));
        assert_eq!(panel.adjacent_visit(Some(0), Direction::Previous), Some(1));

        panel.query = Some("example".into());
        panel.rebuild_rows();
        assert_eq!(panel.adjacent_visit(None, Direction::Next), Some(0));
        assert_eq!(panel.adjacent_visit(None, Direction::Previous), Some(1));
        assert_eq!(panel.adjacent_visit(Some(0), Direction::Next), Some(1));
        assert_eq!(panel.adjacent_visit(Some(1), Direction::Previous), Some(0));
        assert_eq!(panel.adjacent_visit(Some(1), Direction::Next), None);
        assert_eq!(panel.adjacent_visit(Some(0), Direction::Previous), None);
    }
}
