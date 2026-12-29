//! Visit rows, repeat disclosure, selection, and drag payloads.

use crate::browser::style::{SiteIcon, scaled_px, site_icon};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::super::sidebar::{DragPreview, SidebarTransfer};
use super::{
    Day, HistoryPanel, HistoryPanelEvent, HistoryRow, OpenMode, icon, panel_icon, panel_row,
    render_time, style, visit_host,
};
use crate::history::Visit;

impl HistoryPanel {
    pub(super) fn append_rows_for_day(&self, day: usize, group: &Day, rows: &mut Vec<HistoryRow>) {
        let expanded = self.folding.expanded(group, self.filtering());
        let typed_search = self.filtering() && self.domain.is_none();
        append_day_rows(day, group, expanded, typed_search, &self.revealed, rows);
    }

    pub(super) fn render_visit(&self, visit: &Visit, cx: &mut Context<Self>) -> Stateful<Div> {
        let tooltip = format!("{}\n{}", visit.title, visit.url);
        let selected = self.selection.contains(&visit.id);
        panel_row(
            ("history-visit", visit.id),
            displayed_title(visit).to_owned(),
        )
        .role(Role::Link)
        .aria_selected(selected)
        .pl(scaled_px(7.))
        .pr(scaled_px(5.))
        .gap(scaled_px(6.))
        .when(selected, |row| row.bg(style::active_bg()))
        .child(self.render_favicon(visit, cx))
        .child(visit_label(visit, self.configured_text_size(13.56)))
        .child(render_time(visit.timestamp_ms, &self.prefs.borrow()))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .map(|row| self.register_visit_interactions(row, visit, cx))
    }

    fn render_favicon(&self, visit: &Visit, cx: &mut Context<Self>) -> Stateful<Div> {
        let host = visit_host(&visit.url);
        let graphic = match self.icons.get(&visit.url) {
            Some(image) => {
                let icon = SiteIcon::Image(image.clone());
                site_icon(icon, scaled_px(style::FAVICON), style::frame_bg()).into_any_element()
            }
            None => panel_icon(icon::WEB)
                .text_color(style::dim_fg())
                .into_any_element(),
        };
        div()
            .id("history-favicon")
            .flex_none()
            .child(graphic)
            .tooltip(|window, cx| Tooltip::new("Filter by site").build(window, cx))
            .when_some(host, |button, host| {
                button
                    .role(Role::Button)
                    .aria_label(format!("Filter by {host}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.domain = Some(host.clone());
                        this.query = None;
                        this.set_visible_query(Some(&host), cx);
                        cx.emit(HistoryPanelEvent::FilterHost(host.clone()));
                    }))
            })
    }

    fn register_visit_interactions(
        &self,
        row: Stateful<Div>,
        visit: &Visit,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let left = visit.clone();
        let auxiliary = visit.clone();
        let transfer = SidebarTransfer::History(self.drag_urls(visit));
        let panel = cx.entity();
        let title = displayed_title(visit).into();
        row.on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            this.click_visit(&left, event.modifiers().control, cx);
        }))
        .on_aux_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            this.auxiliary_click(&auxiliary, event, cx);
        }))
        .on_drag(transfer, move |_, _, window, cx| {
            panel.update(cx, |this, cx| {
                this.dismiss_menu(cx);
                cx.emit(HistoryPanelEvent::BeginDrag(window.mouse_position().x));
            });
            cx.new(|_| DragPreview {
                title: SharedString::clone(&title),
            })
        })
    }

    fn click_visit(&mut self, visit: &Visit, control: bool, cx: &mut Context<Self>) {
        self.dismiss_menu(cx);
        if control {
            let id = visit.id;
            if !self.selection.remove(&id) {
                self.selection.insert(id);
            }
            cx.notify();
            return;
        }
        self.open_clicked_visit(visit, false, cx);
    }

    fn auxiliary_click(&mut self, visit: &Visit, event: &ClickEvent, cx: &mut Context<Self>) {
        if event.is_middle_click() {
            self.dismiss_menu(cx);
            self.open_clicked_visit(visit, true, cx);
            return;
        }
        let modifiers = event.modifiers();
        if event.is_right_click() && !modifiers.control && !modifiers.shift {
            self.show_menu(visit, event.position(), cx);
        }
    }

    fn open_clicked_visit(&mut self, visit: &Visit, middle: bool, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.selection.clear();
            cx.notify();
            return;
        }
        let mode = click_mode(&self.prefs.borrow(), middle);
        match mode {
            Some(mode) => cx.emit(HistoryPanelEvent::Open {
                urls: vec![visit.url.clone()],
                mode,
            }),
            None => self.delete_selection(std::slice::from_ref(visit), cx),
        }
    }

    /// The selected visits that the panel shows. Those of a folded day do not count.
    pub(super) fn selected_visits(&self) -> impl Iterator<Item = &Visit> {
        self.visit_rows
            .iter()
            .filter_map(|&row| self.visit_at_row(row))
            .filter(|visit| self.selection.contains(&visit.id))
    }

    fn drag_urls(&self, visit: &Visit) -> Vec<String> {
        if self.selection.contains(&visit.id) {
            self.selected_visits()
                .map(|visit| visit.url.clone())
                .collect()
        } else {
            vec![visit.url.clone()]
        }
    }
}

fn click_mode(prefs: &crate::prefs::Prefs, middle: bool) -> Option<OpenMode> {
    if middle {
        if prefs.str("history.middle_click_action") == "forget_visit" {
            return None;
        }
        return Some(OpenMode::New {
            activate: prefs.bool("history.middle_click_activate"),
            after_active: prefs.str("history.middle_click_position") == "after",
        });
    }
    if prefs.str("history.left_click_action") == "open_in_act" {
        return Some(OpenMode::Current);
    }
    Some(OpenMode::New {
        activate: prefs.bool("history.left_click_activate"),
        after_active: prefs.str("history.left_click_position") == "after",
    })
}

fn append_day_rows(
    day: usize,
    group: &Day,
    expanded: bool,
    typed_search: bool,
    revealed: &std::collections::HashSet<usize>,
    rows: &mut Vec<HistoryRow>,
) {
    rows.push(HistoryRow::Header { day, expanded });
    if !expanded {
        return;
    }
    // Every typed search match must stay reachable by keyboard.
    if typed_search {
        rows.extend((0..group.visits.len()).map(|visit| HistoryRow::Visit { day, visit }));
        return;
    }
    let mut first = 0;
    for visits in group.visits.chunk_by(same_title) {
        let end = first + visits.len();
        let id = visits[0].id;
        if visits.len() > 1 && !revealed.contains(&id) {
            rows.push(HistoryRow::Visit { day, visit: first });
            rows.push(HistoryRow::Repeat {
                id,
                count: visits.len() - 1,
            });
        } else {
            rows.extend((first..end).map(|visit| HistoryRow::Visit { day, visit }));
        }
        first = end;
    }
}

fn same_title(left: &Visit, right: &Visit) -> bool {
    !left.title.is_empty() && left.title == right.title
}

pub(super) fn repeat_button(
    count: usize,
    id: usize,
    cx: &mut Context<HistoryPanel>,
) -> Stateful<Div> {
    let label = format!("Show {count} more");
    panel_row(("history-repeat", id), label.clone())
        .pl(scaled_px(28.))
        .text_color(style::dim_fg())
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.revealed.insert(id);
            this.rebuild_rows();
            cx.notify();
        }))
}

fn displayed_title(visit: &Visit) -> &str {
    if visit.title.is_empty() {
        &visit.url
    } else {
        &visit.title
    }
}

fn visit_label(visit: &Visit, font_size: Pixels) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(font_size)
        .child(displayed_title(visit).to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Day, HistoryRow, OpenMode, append_day_rows, click_mode, displayed_title};
    use std::collections::HashSet;

    #[test]
    fn loading_more_merges_repeat_groups_and_updates_keyboard_rows() {
        use super::super::{append_days, update_visit_row_indices};
        use crate::history::History;
        use std::time::{Duration, UNIX_EPOCH};

        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path().join("history.jsonl")).unwrap();
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        for (seconds, title) in [(1, "Oldest"), (2, "Repeat"), (3, "Repeat"), (4, "Newest")] {
            history
                .record_visit(
                    &format!("https://example.test/{seconds}"),
                    title,
                    at(seconds),
                )
                .unwrap();
        }
        let (mut days, more) = history.page("", None, 0..2, at(5), |_| 0);
        assert!(more);
        let mut rows = Vec::new();
        let mut indices = Vec::new();
        let rebuild = |days: &[Day],
                       rows: &mut Vec<HistoryRow>,
                       indices: &mut Vec<usize>,
                       revealed: &HashSet<usize>,
                       more| {
            rows.clear();
            for (day, group) in days.iter().enumerate() {
                append_day_rows(day, group, true, false, revealed, rows);
            }
            if more {
                rows.push(HistoryRow::LoadMore);
            }
            update_visit_row_indices(rows, indices);
            indices
                .iter()
                .map(|&index| match rows[index] {
                    HistoryRow::Visit { day, visit } => days[day].visits[visit].id,
                    _ => panic!("keyboard row is not a visit"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rebuild(&days, &mut rows, &mut indices, &HashSet::new(), more),
            [3, 2]
        );
        assert_eq!(rows.last(), Some(&HistoryRow::LoadMore));
        let (incoming, more) = history.page("", None, 2..4, at(5), |_| 0);
        assert!(!more);
        append_days(&mut days, incoming);
        assert_eq!(days.len(), 1);
        assert_eq!(
            rebuild(&days, &mut rows, &mut indices, &HashSet::new(), more),
            [3, 2, 0]
        );
        assert_eq!(rows[3], HistoryRow::Repeat { id: 2, count: 1 });
        assert_eq!(indices, [1, 2, 4]);
        assert_eq!(
            rebuild(&days, &mut rows, &mut indices, &HashSet::from([2]), more),
            [3, 2, 1, 0]
        );
        assert_eq!(indices, [1, 2, 3, 4]);
    }

    #[test]
    fn revealing_one_repeat_group_keeps_other_runs_of_the_same_title_collapsed() {
        use HistoryRow::*;
        let group = Day {
            date_key: 0,
            total_visits: None,
            label: "Today".into(),
            visits: ["Repeated", "Repeated", "Different", "Repeated", "Repeated"]
                .into_iter()
                .enumerate()
                .map(|(id, title)| crate::history::Visit {
                    id,
                    title: title.into(),
                    timestamp_ms: 0,
                    t_us: None,
                    url: format!("https://example.test/{id}"),
                })
                .collect(),
        };
        let mut rows = Vec::new();
        append_day_rows(0, &group, true, false, &HashSet::from([0]), &mut rows);
        assert_eq!(
            rows,
            [
                Header {
                    day: 0,
                    expanded: true
                },
                Visit { day: 0, visit: 0 },
                Visit { day: 0, visit: 1 },
                Visit { day: 0, visit: 2 },
                Visit { day: 0, visit: 3 },
                Repeat { id: 3, count: 1 },
            ]
        );
        rows.clear();
        append_day_rows(0, &group, true, false, &HashSet::from([3]), &mut rows);
        assert_eq!(
            rows,
            [
                Header {
                    day: 0,
                    expanded: true
                },
                Visit { day: 0, visit: 0 },
                Repeat { id: 0, count: 1 },
                Visit { day: 0, visit: 2 },
                Visit { day: 0, visit: 3 },
                Visit { day: 0, visit: 4 },
            ]
        );
    }

    #[test]
    fn appending_day_rows_keeps_headers_and_repeat_visibility() {
        use HistoryRow::*;
        let group = Day {
            date_key: 0,
            total_visits: None,
            label: "Today".into(),
            visits: ["Same", "Same", "", ""]
                .into_iter()
                .enumerate()
                .map(|(id, title)| crate::history::Visit {
                    id,
                    title: title.into(),
                    timestamp_ms: 0,
                    t_us: None,
                    url: format!("https://example.test/{id}"),
                })
                .collect(),
        };
        let mut rows = Vec::new();
        append_day_rows(0, &group, false, false, &HashSet::new(), &mut rows);
        append_day_rows(1, &group, true, false, &HashSet::new(), &mut rows);
        assert_eq!(
            rows,
            [
                Header {
                    day: 0,
                    expanded: false
                },
                Header {
                    day: 1,
                    expanded: true
                },
                Visit { day: 1, visit: 0 },
                Repeat { id: 0, count: 1 },
                Visit { day: 1, visit: 2 },
                Visit { day: 1, visit: 3 }
            ]
        );
        for (typed, revealed) in [(true, HashSet::new()), (false, HashSet::from([0]))] {
            rows.clear();
            append_day_rows(2, &group, true, typed, &revealed, &mut rows);
            assert_eq!(
                rows,
                [
                    Header {
                        day: 2,
                        expanded: true
                    },
                    Visit { day: 2, visit: 0 },
                    Visit { day: 2, visit: 1 },
                    Visit { day: 2, visit: 2 },
                    Visit { day: 2, visit: 3 }
                ]
            );
        }
    }

    #[test]
    fn history_visit_label_uses_url_only_when_title_is_empty() {
        let mut visit = crate::history::Visit {
            id: 7,
            title: "Article title".into(),
            timestamp_ms: 0,
            t_us: None,
            url: "https://example.test/article".into(),
        };
        assert_eq!(displayed_title(&visit), "Article title");

        visit.title.clear();
        assert_eq!(displayed_title(&visit), "https://example.test/article");
        assert!(visit.title.is_empty());
    }

    use crate::prefs::{PrefValue, Prefs};

    #[test]
    fn history_mouse_defaults_and_overrides_choose_the_expected_action() {
        let profile = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(profile.path().join("prefs.toml")).unwrap();
        assert!(matches!(click_mode(&prefs, false), Some(OpenMode::Current)));
        assert!(matches!(
            click_mode(&prefs, true),
            Some(OpenMode::New {
                activate: false,
                after_active: false,
            })
        ));
        for (pref, value) in [
            (
                "history.left_click_action",
                PrefValue::Str("open_in_new".into()),
            ),
            ("history.left_click_activate", PrefValue::Bool(true)),
            (
                "history.left_click_position",
                PrefValue::Str("after".into()),
            ),
            (
                "history.middle_click_action",
                PrefValue::Str("forget_visit".into()),
            ),
        ] {
            prefs.set(pref, value).unwrap();
        }
        assert!(matches!(
            click_mode(&prefs, false),
            Some(OpenMode::New {
                activate: true,
                after_active: true,
            })
        ));
        assert!(click_mode(&prefs, true).is_none());
    }

    #[test]
    fn only_a_typed_search_without_a_domain_expands_repeated_titles() {
        use super::super::HistoryPanel;
        use crate::history::{History, Visit};
        use crate::prefs::Prefs;
        use std::cell::RefCell;
        use std::rc::Rc;

        let directory = tempfile::tempdir().unwrap();
        let history = History::open(directory.path().join("history.jsonl")).unwrap();
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let mut panel =
            HistoryPanel::new(Rc::new(RefCell::new(history)), Rc::new(RefCell::new(prefs)));
        panel.days = vec![Day {
            date_key: 0,
            label: "Today".into(),
            total_visits: None,
            visits: (0..3)
                .map(|id| Visit {
                    id,
                    timestamp_ms: 0,
                    t_us: None,
                    title: "Docs".into(),
                    url: format!("https://docs.test/{id}"),
                })
                .collect(),
        }];
        let mut rows_for = |query: Option<&str>, domain: Option<&str>| {
            panel.query = query.map(str::to_owned);
            panel.domain = domain.map(str::to_owned);
            panel.rebuild_rows();
            std::mem::take(&mut panel.rows)
        };
        let header = || HistoryRow::Header {
            day: 0,
            expanded: true,
        };
        let visit = |visit| HistoryRow::Visit { day: 0, visit };
        let collapsed = || [header(), visit(0), HistoryRow::Repeat { id: 0, count: 2 }];

        assert_eq!(rows_for(None, None), collapsed());
        assert_eq!(rows_for(Some(""), None), collapsed());
        assert_eq!(rows_for(Some("docs"), Some("docs.test")), collapsed());
        assert_eq!(
            rows_for(Some("docs"), None),
            [header(), visit(0), visit(1), visit(2)]
        );
    }

    #[test]
    fn dragging_a_selected_visit_carries_the_whole_selection_in_list_order() {
        use super::super::HistoryPanel;
        use crate::history::{History, Visit};
        use crate::prefs::Prefs;
        use std::cell::RefCell;
        use std::rc::Rc;

        let directory = tempfile::tempdir().unwrap();
        let history = History::open(directory.path().join("history.jsonl")).unwrap();
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let mut panel =
            HistoryPanel::new(Rc::new(RefCell::new(history)), Rc::new(RefCell::new(prefs)));
        let visit = |id: usize| Visit {
            id,
            timestamp_ms: 0,
            t_us: None,
            title: format!("Page {id}"),
            url: format!("https://example.test/{id}"),
        };
        panel.days = [(0, [5, 6]), (1, [7, 8])]
            .map(|(date_key, ids)| Day {
                date_key,
                label: format!("Day {date_key}"),
                total_visits: None,
                visits: ids.map(visit).to_vec(),
            })
            .to_vec();
        panel.query = Some("page".into());
        panel.rebuild_rows();
        panel.selection = HashSet::from([8, 5]);

        assert_eq!(
            panel.drag_urls(&visit(8)),
            ["https://example.test/5", "https://example.test/8"]
        );
        assert_eq!(panel.drag_urls(&visit(6)), ["https://example.test/6"]);
    }
}
