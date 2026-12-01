//! Sidebery-style history panel: visits grouped by day.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::SystemTime;

use chrono::{Local, TimeZone};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::sidebar_search::{ResultKey, result_style};
use super::style::{self, icon, scaled_px};
use crate::history::{Day, History, Visit};

const SECONDS_PER_DAY: i64 = 86_400;
const VISIT_ICON_COLOR: u32 = 0xaaaaaa;
const CLEAR_CONFIRM_COLOR: u32 = 0xdf6464;
const VISIT_TIME_COLOR: u32 = 0xa3a3a3;

pub enum HistoryPanelEvent {
    Open { url: String, new_tab: bool },
}

impl HistoryPanelEvent {
    fn open_visit(url: &str, new_tab: bool) -> Self {
        Self::Open {
            url: url.to_owned(),
            new_tab,
        }
    }
}

pub struct HistoryPanel {
    history: Rc<RefCell<History>>,
    query: String,
    scroll: ScrollHandle,
    selected: Option<ResultKey>,
    days: Vec<Day>,
    folding: GroupFolding,
    confirm_clear: bool,
    clear_error: Option<String>,
}

impl EventEmitter<HistoryPanelEvent> for HistoryPanel {}

enum HistoryRow<'a> {
    Header(&'a Day, bool),
    Visit(&'a Visit),
}

fn visit_key(visit: &Visit) -> ResultKey {
    ResultKey::Visit {
        url: visit.url.clone(),
        timestamp_ms: visit.timestamp_ms,
    }
}

#[derive(Default)]
struct GroupFolding {
    // Keep filtered and unfiltered choices independent, and identify days by
    // date rather than a relative label that changes at midnight.
    overrides: HashMap<(i64, bool), bool>,
}

impl GroupFolding {
    fn expanded(&self, day: &Day, filtering: bool) -> bool {
        let key = (day.date_key, filtering);
        self.overrides
            .get(&key)
            .copied()
            .unwrap_or(filtering || day.label == "Today")
    }

    fn toggle(&mut self, key: i64, filtering: bool, expanded: bool) {
        self.overrides.insert((key, filtering), !expanded);
    }

    fn reset_filtered(&mut self) {
        self.overrides.retain(|(_, filtering), _| !filtering);
    }
}

fn local_offset_at(timestamp_ms: i64) -> i32 {
    Local
        .timestamp_millis_opt(timestamp_ms)
        .single()
        .expect("history timestamp out of range")
        .offset()
        .local_minus_utc()
}

fn format_time(timestamp_ms: i64, offset_seconds: i32) -> String {
    let seconds = timestamp_ms.div_euclid(1000) + i64::from(offset_seconds);
    let seconds_in_day = seconds.rem_euclid(SECONDS_PER_DAY);
    let hours = seconds_in_day / 3600;
    let minutes = seconds_in_day / 60 % 60;
    format!("{hours:02}:{minutes:02}")
}

fn panel_icon(data: &'static [u8]) -> Svg {
    svg()
        .data(data)
        .size(scaled_px(style::FAVICON))
        .flex_none()
        .text_color(style::frame_fg())
}

fn expand_icon(expanded: bool) -> Svg {
    let arrow = panel_icon(icon::EXPAND);
    if expanded {
        arrow.text_color(style::with_opacity(style::active_fg(), 0.7))
    } else {
        arrow.with_transformation(Transformation::rotate(radians(
            -std::f32::consts::FRAC_PI_2,
        )))
    }
}

fn panel_row(id: impl Into<ElementId>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w_full()
        .h(scaled_px(style::TAB_HEIGHT))
        .flex_none()
        .px(scaled_px(6.))
        .gap(scaled_px(5.))
        .rounded(scaled_px(style::RADIUS))
        .cursor_pointer()
        .hover(|row| row.bg(style::hover_overlay()))
        .active(|row| row.bg(style::pressed_overlay()))
}

impl HistoryPanel {
    pub fn new(history: Rc<RefCell<History>>) -> Self {
        let days = history
            .borrow()
            .days("", SystemTime::now(), local_offset_at);
        Self {
            history,
            query: String::new(),
            scroll: ScrollHandle::new(),
            selected: None,
            days,
            folding: GroupFolding::default(),
            confirm_clear: false,
            clear_error: None,
        }
    }

    pub(super) fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.selected.take().is_some() {
            cx.notify();
        }
        if self.query == query {
            return;
        }
        self.query = query.to_owned();
        self.folding.reset_filtered();
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.confirm_clear = false;
        self.refresh(cx);
    }

    pub(super) fn search_results(&self) -> Vec<(usize, ResultKey)> {
        self.rows()
            .enumerate()
            .filter_map(|(index, row)| match row {
                HistoryRow::Visit(visit) => Some((index, visit_key(visit))),
                HistoryRow::Header(..) => None,
            })
            .collect()
    }

    pub(super) fn select_result(&mut self, index: usize, key: ResultKey, cx: &mut Context<Self>) {
        self.selected = Some(key);
        self.scroll.scroll_to_item(index);
        cx.notify();
    }

    /// Re-reads the store after a visit or title update.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.days = self
            .history
            .borrow()
            .days(&self.query, SystemTime::now(), local_offset_at);
        cx.notify();
    }

    fn click_clear(&mut self, cx: &mut Context<Self>) {
        if !self.confirm_clear {
            self.confirm_clear = true;
            cx.notify();
            return;
        }
        self.confirm_clear = false;
        let result = self.history.borrow_mut().clear();
        self.clear_error = match result {
            Ok(()) => {
                self.folding = GroupFolding::default();
                None
            }
            Err(error) => {
                log::error!("{error}");
                Some(error)
            }
        };
        self.refresh(cx);
    }

    fn rows(&self) -> impl Iterator<Item = HistoryRow<'_>> {
        let filtering = !self.query.is_empty();
        self.days.iter().flat_map(move |day| {
            let expanded = self.folding.expanded(day, filtering);
            let visits = day
                .visits
                .iter()
                .filter(move |_| expanded)
                .map(HistoryRow::Visit);
            std::iter::once(HistoryRow::Header(day, expanded)).chain(visits)
        })
    }

    fn render_day_header(
        &self,
        day: &Day,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = day.date_key;
        let filtering = !self.query.is_empty();
        panel_row(("history-day-header", key as usize))
            .when(expanded, |row| row.bg(style::active_bg()))
            .child(
                div()
                    .flex_1()
                    .text_size(style::tab_font())
                    .font_weight(FontWeight::BOLD)
                    .when(expanded, |title| title.text_color(style::active_fg()))
                    .child(day.label.clone()),
            )
            .child(
                div()
                    .text_color(style::toolbar_fg())
                    .text_size(scaled_px(11.625))
                    .child(day.visits.len().to_string()),
            )
            .child(expand_icon(expanded))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.folding.toggle(key, filtering, expanded);
                cx.notify();
            }))
    }

    fn render_visit(&self, index: usize, visit: &Visit, cx: &mut Context<Self>) -> Stateful<Div> {
        let tooltip = visit.url.clone();
        let left_url = visit.url.clone();
        let middle_url = visit.url.clone();
        let row = panel_row(("history-visit", index))
            .pl(scaled_px(7.))
            .pr(scaled_px(5.))
            .gap(scaled_px(6.))
            .child(panel_icon(icon::WEB).text_color(rgb(VISIT_ICON_COLOR)))
            .child(render_visit_label(visit))
            .child(render_visit_time(visit))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(HistoryPanelEvent::open_visit(&left_url, false));
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |_, _, _, cx| {
                    cx.emit(HistoryPanelEvent::open_visit(&middle_url, true));
                }),
            );
        let selected = self.selected.as_ref() == Some(&visit_key(visit));
        result_style(row, !self.query.is_empty(), selected)
    }

    fn render_days(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        v_flex()
            .id("history-list")
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(scaled_px(style::MARGIN))
            .when(self.days.is_empty(), |list| {
                list.child(
                    div()
                        .p(scaled_px(8.))
                        .text_color(style::dim_fg())
                        .child("No history"),
                )
            })
            .children(self.rows().enumerate().map(|(index, row)| match row {
                HistoryRow::Header(day, expanded) => self.render_day_header(day, expanded, cx),
                HistoryRow::Visit(visit) => self.render_visit(index, visit, cx),
            }))
    }

    fn render_clear(&self, cx: &mut Context<Self>) -> Div {
        let label = if self.confirm_clear {
            "Click again to clear"
        } else {
            "Clear history"
        };
        let color = clear_color(self.confirm_clear);
        v_flex()
            .flex_none()
            .border_t_1()
            .border_color(style::indent_line())
            .when_some(self.clear_error.clone(), |panel, error| {
                panel.child(
                    div()
                        .p(scaled_px(4.))
                        .text_size(style::tab_font())
                        .child(error),
                )
            })
            .child(
                panel_row("clear-history")
                    .justify_center()
                    .text_size(scaled_px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(panel_icon(icon::TRASH).text_color(color))
                    .child(label)
                    .on_click(cx.listener(|this, _, _, cx| this.click_clear(cx))),
            )
    }
}

fn clear_color(confirm: bool) -> Rgba {
    if confirm {
        rgb(CLEAR_CONFIRM_COLOR)
    } else {
        style::frame_fg()
    }
}

fn render_visit_label(visit: &Visit) -> Div {
    let title = if visit.title.is_empty() {
        &visit.url
    } else {
        &visit.title
    };
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(scaled_px(13.56))
        .child(title.clone())
}

fn render_visit_time(visit: &Visit) -> Div {
    let timestamp = visit.timestamp_ms;
    let offset_seconds = local_offset_at(timestamp);
    let time = format_time(timestamp, offset_seconds);
    div()
        .flex_none()
        .text_color(rgb(VISIT_TIME_COLOR))
        .text_size(scaled_px(11.))
        .text_align(TextAlign::Right)
        .child(time)
}

impl Render for HistoryPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w(scaled_px(style::SIDEBAR_WIDTH))
            .flex_1()
            .min_h_0()
            .p(scaled_px(style::MARGIN))
            .gap(scaled_px(style::MARGIN))
            .bg(style::frame_bg())
            .text_color(style::frame_fg())
            .text_size(style::tab_font())
            .child(self.render_days(cx))
            .child(self.render_clear(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{Day, GroupFolding, Visit, format_time};

    fn day(label: &str, timestamp_ms: i64) -> Day {
        Day {
            date_key: timestamp_ms.div_euclid(86_400_000),
            label: label.into(),
            visits: vec![Visit {
                timestamp_ms,
                url: "https://example.org".into(),
                title: "Example".into(),
            }],
        }
    }

    #[test]
    fn folding_defaults_and_toggles() {
        let today = day("Today", 86_400_000);
        let yesterday = day("Yesterday", 1);
        let mut folding = GroupFolding::default();
        assert!(folding.expanded(&today, false));
        assert!(!folding.expanded(&yesterday, false));
        assert!(folding.expanded(&yesterday, true));

        folding.toggle(today.date_key, false, true);
        folding.toggle(yesterday.date_key, false, false);
        assert!(!folding.expanded(&today, false));
        assert!(folding.expanded(&yesterday, false));
        assert!(folding.expanded(&today, true));

        folding.toggle(today.date_key, true, true);
        assert!(!folding.expanded(&today, true));
        folding.reset_filtered();
        assert!(folding.expanded(&today, true));
        assert!(!folding.expanded(&today, false));
    }

    #[test]
    fn folding_tracks_date_not_relative_label() {
        let yesterday = day("Yesterday", 86_400_000);
        let older = day("1970-01-02", 86_400_000);
        let mut folding = GroupFolding::default();
        folding.toggle(yesterday.date_key, false, false);
        assert!(folding.expanded(&older, false));
    }

    #[test]
    fn time_is_zero_padded_and_wraps_at_midnight() {
        assert_eq!(format_time(0, 0), "00:00");
        assert_eq!(format_time(9 * 3_600_000 + 5 * 60_000, 0), "09:05");
        assert_eq!(format_time(86_399_999, 0), "23:59");
        assert_eq!(format_time(86_400_000, 0), "00:00");
        assert_eq!(format_time(0, -60), "23:59");
        assert_eq!(format_time(86_399_999, 60), "00:00");
        assert_eq!(format_time(-1, 0), "23:59");
    }

    #[test]
    fn formats_visit_times_across_spring_dst_transition() {
        use chrono::{TimeZone, Utc};

        let transition = Utc.with_ymd_and_hms(2026, 3, 8, 8, 0, 0).unwrap();
        let before = transition.timestamp_millis() - 60_000;
        let after = transition.timestamp_millis();
        assert_eq!(format_time(before, -6 * 3600), "01:59");
        assert_eq!(format_time(after, -5 * 3600), "03:00");
    }
}
