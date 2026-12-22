//! Sidebery-style history panel: visits grouped by day.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use chrono::{Local, TimeZone};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::sidebar_search::{Direction, next_result, result_style};
use super::style::{self, icon, scaled_px};
use crate::history::{Day, History, visit_host};
use crate::prefs::Prefs;

mod keyboard;
mod menu;
mod site_deletion;
mod visit_rows;

const SECONDS_PER_DAY: i64 = 86_400;
const PAGE_SIZE: usize = 50;
const CLEAR_CONFIRM_COLOR: u32 = 0xdf6464;
const VISIT_TIME_COLOR: u32 = 0xa3a3a3;

pub enum HistoryPanelEvent {
    Open { urls: Vec<String>, mode: OpenMode },
    BeginDrag(Pixels),
    QueryIcons(Vec<String>),
    FilterHost(String),
    MenuAction,
    Changed,
}

#[derive(Clone, Copy)]
pub enum OpenMode {
    Current,
    New { activate: bool, after_active: bool },
}

pub struct HistoryPanel {
    history: Rc<RefCell<History>>,
    prefs: Rc<RefCell<Prefs>>,
    query: Option<String>,
    domain: Option<String>,
    limit: usize,
    has_more: bool,
    scroll: UniformListScrollHandle,
    selected: Option<usize>,
    keyboard_anchor: Option<usize>,
    selection: HashSet<usize>,
    revealed: HashSet<usize>,
    icons: HashMap<String, Arc<Image>>,
    queried_icons: HashSet<String>,
    menu: Option<menu::HistoryMenu>,
    site_deletion: Option<Task<()>>,
    title_refresh_epoch: Instant,
    title_refresh_task: Option<Task<()>>,
    days: Vec<Day>,
    rows: Vec<HistoryRow>,
    visit_rows: Vec<usize>,
    folding: GroupFolding,
    confirm_clear: bool,
    clear_error: Option<String>,
}

impl EventEmitter<HistoryPanelEvent> for HistoryPanel {}

#[derive(Debug, PartialEq, Eq)]
enum HistoryRow {
    Header { day: usize, expanded: bool },
    Visit { day: usize, visit: usize },
    Repeat { id: usize, count: usize },
    LoadMore,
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

/// `label` names the row for accessibility; the caller draws its content.
fn panel_row(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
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
    fn configured_text_size(&self, medium_size: f32) -> Pixels {
        sidebar_text_size(&self.prefs.borrow(), medium_size)
    }

    pub fn new(history: Rc<RefCell<History>>, prefs: Rc<RefCell<Prefs>>) -> Self {
        Self {
            history,
            prefs,
            query: None,
            domain: None,
            limit: PAGE_SIZE,
            has_more: false,
            selection: HashSet::new(),
            revealed: HashSet::new(),
            icons: HashMap::new(),
            queried_icons: HashSet::new(),
            menu: None,
            site_deletion: None,
            title_refresh_epoch: Instant::now(),
            title_refresh_task: None,
            scroll: UniformListScrollHandle::new(),
            selected: None,
            keyboard_anchor: None,
            days: Vec::new(),
            rows: Vec::new(),
            visit_rows: Vec::new(),
            folding: GroupFolding::default(),
            confirm_clear: false,
            clear_error: None,
        }
    }

    pub(super) fn set_visible_query(&mut self, query: Option<&str>, cx: &mut Context<Self>) {
        if self.query.as_deref() == query {
            return;
        }
        if self.domain.as_deref() != query {
            self.domain = None;
        }
        if self.query.is_none() {
            self.title_refresh_epoch = Instant::now();
        }
        if query.is_none() {
            self.title_refresh_task.take();
        }
        self.query = query.map(str::to_owned);
        self.selection.clear();
        self.revealed.clear();
        self.menu = None;
        self.limit = PAGE_SIZE;
        self.folding.reset_filtered();
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.confirm_clear = false;
        self.refresh(cx);
    }

    fn filtering(&self) -> bool {
        self.query.as_ref().is_some_and(|query| !query.is_empty())
    }

    pub(super) fn result_count(&self) -> usize {
        self.visit_rows.len()
    }

    pub(super) fn scroll_to_edge(&mut self, direction: Direction, cx: &mut Context<Self>) {
        if direction == Direction::Next && self.has_more {
            self.limit = usize::MAX;
            self.refresh(cx);
        }
        let (index, strategy) = match direction {
            Direction::Previous => (0, ScrollStrategy::Top),
            Direction::Next => (self.rows.len().saturating_sub(1), ScrollStrategy::Bottom),
        };
        self.scroll.scroll_to_item_strict(index, strategy);
        cx.notify();
    }

    /// Re-reads the store after a visit or title update, only while visible.
    pub(super) fn refresh_if_visible(&mut self, cx: &mut Context<Self>) {
        if self.query.is_some() {
            self.refresh(cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        (self.days, self.has_more) = self.visible_days();
        self.rebuild_rows();
        cx.notify();
    }

    fn visible_days(&self) -> (Vec<Day>, bool) {
        let Some(query) = self.query.as_deref() else {
            return (Vec::new(), false);
        };
        let history = self.history.borrow();
        let now = SystemTime::now();
        if query.is_empty() || self.domain.is_some() {
            return history.page(
                query,
                self.domain.as_deref(),
                0..self.limit,
                now,
                local_offset_at,
            );
        }
        (history.days(query, now, local_offset_at), false)
    }

    pub(super) fn schedule_title_refresh(&mut self, cx: &mut Context<Self>) {
        if self.query.is_none() {
            return;
        }
        let interval = self.prefs.borrow().int("history.title_update_interval_ms");
        if interval == 0 {
            self.title_refresh_task.take();
            self.refresh(cx);
            return;
        }
        if self.title_refresh_task.is_some() {
            return;
        }
        let delay = next_title_tick(interval as u64, self.title_refresh_epoch.elapsed());
        self.title_refresh_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                this.title_refresh_task.take();
                this.refresh_if_visible(cx);
            });
        }));
    }

    fn query_rendered_icons(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let visible_urls = range.filter_map(|index| match self.rows.get(index)? {
            HistoryRow::Visit { day, visit } => Some(&self.days[*day].visits[*visit].url),
            _ => None,
        });
        let urls = collect_icon_requests(visible_urls, &self.icons, &mut self.queried_icons);
        if !urls.is_empty() {
            cx.emit(HistoryPanelEvent::QueryIcons(urls));
        }
    }

    pub(super) fn remember_icon(&mut self, url: &str, image: Arc<Image>, cx: &mut Context<Self>) {
        if let Some(host) = visit_host(url) {
            self.icons.insert(host, image);
            cx.notify();
        }
    }

    fn scroll_history(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height()).y;
        let at_bottom = {
            let scroll = &self.scroll.0.borrow().base_handle;
            scroll.offset().y + delta <= -scroll.max_offset().y
        };
        if delta < px(0.) && at_bottom {
            self.load_more(cx);
        }
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        if !self.has_more {
            return;
        }
        let end = self.limit + PAGE_SIZE;
        let query = self.query.as_deref().unwrap_or_default();
        let (days, more) = self.history.borrow().page(
            query,
            self.domain.as_deref(),
            self.limit..end,
            SystemTime::now(),
            local_offset_at,
        );
        self.limit = end;
        self.has_more = more;
        append_days(&mut self.days, days);
        self.rebuild_rows();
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
                self.selection.clear();
                self.revealed.clear();
                cx.emit(HistoryPanelEvent::Changed);
                None
            }
            Err(error) => {
                log::error!("{error}");
                Some(error)
            }
        };
        self.refresh(cx);
    }

    fn rebuild_rows(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        for (day, group) in self.days.iter().enumerate() {
            self.append_rows_for_day(day, group, &mut rows);
        }
        self.rows = rows;
        if self.has_more {
            self.rows.push(HistoryRow::LoadMore);
        }
        update_visit_row_indices(&self.rows, &mut self.visit_rows);
        self.selected = None;
        self.keyboard_anchor = None;
    }

    fn render_day_header(
        &self,
        day: &Day,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = day.date_key;
        let filtering = self.filtering();
        panel_row(("history-day-header", key as usize), day.label.clone())
            .aria_expanded(expanded)
            .when(expanded, |row| row.bg(style::active_bg()))
            .child(
                div()
                    .flex_1()
                    .text_size(self.configured_text_size(15.))
                    .font_weight(FontWeight::BOLD)
                    .when(expanded, |title| title.text_color(style::active_fg()))
                    .child(day.label.clone()),
            )
            .child(
                div()
                    .text_color(style::toolbar_fg())
                    .text_size(self.configured_text_size(11.625))
                    .child(day.total_visits.unwrap_or(day.visits.len()).to_string()),
            )
            .child(expand_icon(expanded))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.toggle_day(key, filtering, expanded, event.modifiers().alt, cx);
            }))
    }

    fn toggle_day(
        &mut self,
        key: i64,
        filtering: bool,
        expanded: bool,
        all: bool,
        cx: &mut Context<Self>,
    ) {
        self.folding.toggle(key, filtering, expanded);
        if all {
            for day in &self.days {
                self.folding.toggle(day.date_key, filtering, expanded);
            }
        }
        self.rebuild_rows();
        cx.notify();
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let row = match self.rows[index] {
            HistoryRow::Header { day, expanded } => {
                self.render_day_header(&self.days[day], expanded, cx)
            }
            HistoryRow::Visit { day, visit } => {
                let row = self.render_visit(&self.days[day].visits[visit], cx);
                let selected = self
                    .selected
                    .is_some_and(|chosen| self.visit_rows[chosen] == index);
                result_style(row, self.filtering(), selected, style::accent())
            }
            HistoryRow::Repeat { id, count } => visit_rows::repeat_button(count, id, cx),
            HistoryRow::LoadMore => panel_row("history-more", "Load more")
                .child("Load more")
                .on_click(cx.listener(|this, _, _, cx| this.load_more(cx))),
        };
        div()
            .w_full()
            .h(scaled_px(style::TAB_HEIGHT + style::MARGIN))
            .child(row)
    }

    fn render_days(&self, cx: &mut Context<Self>) -> UniformList {
        let panel = cx.entity();
        uniform_list("history-list", self.rows.len(), move |range, _, cx| {
            panel.update(cx, |this, cx| {
                this.query_rendered_icons(range.clone(), cx);
                range.map(|index| this.render_row(index, cx)).collect()
            })
        })
        .track_scroll(&self.scroll)
        .on_scroll(cx.listener(Self::scroll_history))
        .w_full()
        .flex_1()
        .min_h_0()
    }

    fn render_empty_history() -> Div {
        div()
            .flex_1()
            .p(scaled_px(8.))
            .text_color(style::dim_fg())
            .child("No history")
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
                        .text_size(self.configured_text_size(15.))
                        .child(error),
                )
            })
            .child(
                panel_row("clear-history", label)
                    .justify_center()
                    .text_size(self.configured_text_size(13.))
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

fn update_visit_row_indices(rows: &[HistoryRow], indices: &mut Vec<usize>) {
    indices.clear();
    indices.extend(
        rows.iter()
            .enumerate()
            .filter_map(|(index, row)| matches!(row, HistoryRow::Visit { .. }).then_some(index)),
    );
}

fn collect_icon_requests<'a, T>(
    urls: impl Iterator<Item = &'a String>,
    icons: &HashMap<String, T>,
    queried: &mut HashSet<String>,
) -> Vec<String> {
    urls.filter(|url| {
        if queried.contains(url.as_str()) {
            return false;
        }
        let needs_icon = visit_host(url).is_some_and(|host| !icons.contains_key(&host));
        needs_icon && queried.insert((*url).clone())
    })
    .cloned()
    .collect()
}

fn append_days(current: &mut Vec<Day>, incoming: Vec<Day>) {
    let mut days = incoming.into_iter().peekable();
    if let Some(last) = current.last_mut()
        && days
            .peek()
            .is_some_and(|first| first.date_key == last.date_key)
    {
        let first = days.next().expect("day exists");
        last.total_visits = first.total_visits.or(last.total_visits);
        last.visits.extend(first.visits);
    }
    current.extend(days);
}

fn sidebar_text_size(prefs: &Prefs, medium_size: f32) -> Pixels {
    let root = style::sidebar_root_font(prefs.str("sidebar.font_size"));
    style::sidebar_text_size(root, medium_size)
}

pub(super) fn render_time(timestamp: i64, prefs: &Prefs) -> Div {
    let offset_seconds = local_offset_at(timestamp);
    let time = format_time(timestamp, offset_seconds);
    div()
        .flex_none()
        .text_color(rgb(VISIT_TIME_COLOR))
        .text_size(sidebar_text_size(prefs, 11.))
        .text_align(TextAlign::Right)
        .child(time)
}

impl Render for HistoryPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w(scaled_px(style::SIDEBAR_WIDTH))
            .flex_1()
            .min_h_0()
            .relative()
            .p(scaled_px(style::MARGIN))
            .gap(scaled_px(style::MARGIN))
            .bg(style::frame_bg())
            .text_color(style::frame_fg())
            .text_size(self.configured_text_size(15.))
            .when(self.rows.is_empty(), |panel| {
                panel.child(Self::render_empty_history())
            })
            .when(!self.rows.is_empty(), |panel| {
                panel.child(self.render_days(cx))
            })
            .children(
                self.site_deletion
                    .as_ref()
                    .map(|_| self.render_site_deletion(cx)),
            )
            .child(self.render_clear(cx))
            .when_some(self.menu, |panel, menu| {
                panel.child(self.render_menu(menu, window, cx))
            })
    }
}

fn next_title_tick(interval_ms: u64, since_open: Duration) -> Duration {
    let elapsed_in_tick = (since_open.as_millis() % u128::from(interval_ms)) as u64;
    Duration::from_millis(interval_ms - elapsed_in_tick)
}

#[cfg(test)]
mod tests {
    use super::{
        Day, GroupFolding, HistoryRow, append_days, collect_icon_requests, format_time,
        next_title_tick, update_visit_row_indices,
    };
    use crate::history::{History, Visit};
    use std::collections::{HashMap, HashSet};
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn only_a_typed_search_without_a_domain_loads_every_match_at_once() {
        use super::HistoryPanel;
        use crate::prefs::Prefs;
        use std::cell::RefCell;
        use std::rc::Rc;
        use std::time::SystemTime;

        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path().join("history.jsonl")).unwrap();
        let now = SystemTime::now();
        for page in ["a", "b", "c"] {
            let url = format!("https://docs.test/{page}");
            history.record_visit(&url, "Docs", now).unwrap();
        }
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let mut panel =
            HistoryPanel::new(Rc::new(RefCell::new(history)), Rc::new(RefCell::new(prefs)));
        panel.limit = 2;
        let mut loaded = |query: &str, domain: Option<&str>| {
            panel.query = Some(query.to_owned());
            panel.domain = domain.map(str::to_owned);
            let (days, more) = panel.visible_days();
            (days.iter().map(|day| day.visits.len()).sum::<usize>(), more)
        };

        assert_eq!(loaded("", None), (2, true));
        assert_eq!(loaded("docs", Some("docs.test")), (2, true));
        assert_eq!(loaded("docs", None), (3, false));
    }

    #[test]
    fn loading_the_next_page_merges_only_the_shared_day() {
        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path().join("history.jsonl")).unwrap();
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        for (title, seconds) in [("newest", 86_401), ("midnight", 86_400), ("older", 86_399)] {
            history
                .record_visit(&format!("https://example.org/{title}"), title, at(seconds))
                .unwrap();
        }
        let now = at(86_402);
        let (mut days, more) = history.page("", None, 0..1, now, |_| 0);
        assert!(more);
        let (next, more) = history.page("", None, 1..3, now, |_| 0);
        assert!(!more);
        append_days(&mut days, next);

        assert_eq!(days.len(), 2);
        assert_eq!(days[0].date_key, 1);
        assert_eq!(days[0].total_visits, Some(2));
        let titles: Vec<_> = days[0]
            .visits
            .iter()
            .map(|visit| visit.title.as_str())
            .collect();
        assert_eq!(titles, ["newest", "midnight"]);
        assert_eq!(days[1].date_key, 0);
        assert_eq!(days[1].total_visits, None);
        assert_eq!(days[1].visits.len(), 1);
        assert_eq!(days[1].visits[0].title, "older");
    }

    #[test]
    fn visit_row_indices_follow_visible_rows_after_repeat_and_day_changes() {
        use HistoryRow::*;
        let mut indices = Vec::new();
        let header = Header {
            day: 0,
            expanded: true,
        };
        update_visit_row_indices(
            &[
                header,
                Visit { day: 0, visit: 0 },
                Repeat { id: 0, count: 1 },
                Header {
                    day: 1,
                    expanded: true,
                },
                Visit { day: 1, visit: 0 },
                LoadMore,
            ],
            &mut indices,
        );
        assert_eq!(indices, [1, 4]);
        update_visit_row_indices(
            &[
                Header {
                    day: 0,
                    expanded: false,
                },
                Header {
                    day: 1,
                    expanded: true,
                },
                Visit { day: 1, visit: 0 },
                LoadMore,
            ],
            &mut indices,
        );
        assert_eq!(indices, [2]);
        update_visit_row_indices(&[], &mut indices);
        assert!(indices.is_empty());
    }

    #[test]
    fn icon_requests_keep_url_order_and_skip_previously_queried_urls() {
        let existing = "https://cached.test/page".to_owned();
        let first = "https://notes.test/a".to_owned();
        let second = "https://notes.test/b".to_owned();
        let invalid = "invalid URL".to_owned();
        let icons = HashMap::from([("cached.test".to_owned(), ())]);
        let mut queried = HashSet::new();
        let rows = [&existing, &first, &invalid, &first, &second];
        assert_eq!(
            collect_icon_requests(rows.into_iter(), &icons, &mut queried),
            [first.clone(), second.clone()]
        );
        assert_eq!(queried, HashSet::from([first.clone(), second.clone()]));
        assert!(collect_icon_requests(rows.into_iter(), &icons, &mut queried).is_empty());
    }

    #[test]
    fn titles_updated_at_different_times_share_the_same_refresh_tick() {
        let tick = |changed_at_ms| {
            let elapsed = Duration::from_millis(changed_at_ms);
            elapsed + next_title_tick(1100, elapsed)
        };
        assert_eq!(tick(500), Duration::from_millis(1100));
        assert_eq!(tick(1000), Duration::from_millis(1100));
        assert_eq!(tick(1200), Duration::from_millis(2200));
    }

    fn day(label: &str, timestamp_ms: i64) -> Day {
        Day {
            date_key: timestamp_ms.div_euclid(86_400_000),
            label: label.into(),
            total_visits: None,
            visits: vec![Visit {
                id: 0,
                t_us: None,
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
