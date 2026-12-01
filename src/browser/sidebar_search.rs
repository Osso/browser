//! Shared sidebar query, panel preview, and keyboard result navigation.

use gpui_kit::base::input::{Escape, MoveDown, MoveUp};
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::bookmarks_panel::BookmarkOpen;
use super::sidebar::PANELS;
use super::style::scaled_px;
use super::{Browser, SidebarView, ToggleSearch, style};
use crate::bookmarks::{BookmarkId, Kind};
use crate::engine::TabId;
use crate::settings::{SearchBarMode, SearchPanelSwitch, SearchShortcut, SidebarSearchSettings};
use crate::tabs::{PanelId, Row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Destination {
    Tabs(PanelId),
    Bookmarks,
    History,
}

impl Destination {
    pub(super) fn view(self) -> SidebarView {
        match self {
            Self::Tabs(_) => SidebarView::Tabs,
            Self::Bookmarks => SidebarView::Bookmarks,
            Self::History => SidebarView::History,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Query {
    #[default]
    Empty,
    Items(String),
    Panel(String),
}

impl Query {
    fn parse(text: &str) -> Self {
        let text = text.trim_start().to_lowercase();
        if let Some(name) = text.strip_prefix(". ") {
            return Self::Panel(name.trim().to_owned());
        }
        let text = text.trim_end();
        if text.encode_utf16().count() >= 2 || text.chars().any(is_cjk) {
            Self::Items(text.to_owned())
        } else {
            Self::Empty
        }
    }
}

fn is_cjk(character: char) -> bool {
    matches!(character, '\u{3040}'..='\u{312f}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}')
}

fn named_panel(needle: &str) -> Option<Destination> {
    let tab_panels = PANELS
        .iter()
        .enumerate()
        .map(|(index, panel)| (panel.name, Destination::Tabs(index)));
    let other_panels = [
        ("Bookmarks", Destination::Bookmarks),
        ("History", Destination::History),
    ];
    if needle.is_empty() {
        return None;
    }
    tab_panels
        .chain(other_panels)
        .find_map(|(name, destination)| name.to_lowercase().contains(needle).then_some(destination))
}

fn keep_query(mode: SearchPanelSwitch, from: Destination, to: Destination) -> bool {
    match mode {
        SearchPanelSwitch::SameType => from.view() == to.view(),
        SearchPanelSwitch::Any => true,
        SearchPanelSwitch::None => false,
    }
}

pub(super) fn matches_text(needle: &str, title: &str, url: &str) -> bool {
    title.to_lowercase().contains(needle) || url.to_lowercase().contains(needle)
}

/// Rows are in preorder. A kept row deeper than the current one needs this ancestor.
pub(super) fn retain_matches_and_ancestors<T>(
    mut rows: Vec<T>,
    depth: impl Fn(&T) -> usize,
    matches: impl Fn(&T) -> bool,
) -> Vec<T> {
    let mut kept_depth = 0;
    rows.reverse();
    rows.retain(|row| {
        let level = depth(row);
        let keep = kept_depth > level || matches(row);
        if keep {
            kept_depth = level;
        }
        keep
    });
    rows.reverse();
    rows
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ResultKey {
    Tab(TabId),
    Bookmark(BookmarkId),
    Visit { url: String, timestamp_ms: i64 },
}

#[derive(Clone, Copy)]
enum Direction {
    Previous,
    Next,
}

fn next_result(selected: Option<usize>, count: usize, direction: Direction) -> Option<usize> {
    match (direction, selected) {
        (Direction::Next, index) => Some(index.map_or(0, |index| index + 1)).filter(|i| *i < count),
        (Direction::Previous, Some(index)) => index.checked_sub(1),
        (Direction::Previous, None) => count.checked_sub(1),
    }
}

pub(super) struct SidebarSearch {
    pub(super) input: Entity<InputState>,
    pub(super) scroll: ScrollHandle,
    query: Query,
    preview: Option<Destination>,
    selected: Option<ResultKey>,
    dynamic_open: bool,
    pending: Option<Task<()>>,
}

impl SidebarSearch {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        Self {
            input: cx.new(|cx| InputState::new(window, cx).placeholder("Search sidebar")),
            scroll: ScrollHandle::new(),
            query: Query::Empty,
            preview: None,
            selected: None,
            dynamic_open: false,
            pending: None,
        }
    }

    fn visible(&self, mode: SearchBarMode) -> bool {
        mode == SearchBarMode::Static || (mode == SearchBarMode::Dynamic && self.dynamic_open)
    }

    pub(super) fn needle(&self) -> Option<&str> {
        match &self.query {
            Query::Items(needle) => Some(needle),
            Query::Empty | Query::Panel(_) => None,
        }
    }

    pub(super) fn selected(&self, key: &ResultKey) -> bool {
        self.selected.as_ref() == Some(key)
    }
}

pub(super) fn result_style(row: Stateful<Div>, matched: bool, selected: bool) -> Stateful<Div> {
    row.when(matched, |row| row.text_color(style::accent()))
        .when(selected, |row| {
            row.bg(style::hover_overlay())
                .border_1()
                .border_color(style::accent())
        })
}

impl Browser {
    fn sidebar_search_settings(&self) -> SidebarSearchSettings {
        SidebarSearchSettings::from_prefs(&self.prefs.borrow())
    }

    fn current_destination(&self) -> Destination {
        match self.sidebar_view {
            SidebarView::Tabs => Destination::Tabs(self.active_panel),
            SidebarView::Bookmarks => Destination::Bookmarks,
            SidebarView::History => Destination::History,
        }
    }

    pub(super) fn sidebar_destination(&self) -> Destination {
        self.sidebar_search
            .preview
            .unwrap_or_else(|| self.current_destination())
    }

    pub(super) fn sidebar_search_visible(&self) -> bool {
        self.sidebar_search
            .visible(self.sidebar_search_settings().bar_mode)
    }

    pub(super) fn sidebar_is_previewing_or_filtering(&self) -> bool {
        self.sidebar_search.preview.is_some() || self.sidebar_search.needle().is_some()
    }

    pub(super) fn sidebar_search_has_query(&self, cx: &App) -> bool {
        self.sidebar_search.dynamic_open || !self.sidebar_search.input.read(cx).value().is_empty()
    }

    pub(super) fn tab_matches_search(&self, tab: TabId, needle: &str) -> bool {
        self.tabs
            .get(&tab)
            .is_some_and(|tab| matches_text(needle, &tab.title, &tab.url))
    }

    pub(super) fn searched_tab_rows(&self, panel: PanelId, needle: &str) -> Vec<Row> {
        retain_matches_and_ancestors(
            self.tree.unfolded_rows(panel),
            |row| row.level,
            |row| self.tab_matches_search(row.id, needle),
        )
    }

    pub(super) fn toggle_sidebar_search(
        &mut self,
        _: &ToggleSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.sidebar_search_settings().bar_mode {
            SearchBarMode::None => return,
            SearchBarMode::Dynamic if self.sidebar_search.dynamic_open => {
                self.clear_sidebar_search(window, cx);
                return;
            }
            _ => self.sidebar_search.dynamic_open = true,
        }
        self.focus_sidebar_search(window, cx);
        cx.notify();
    }

    fn focus_sidebar_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_search
            .input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    pub(super) fn clear_sidebar_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_sidebar_query(window, cx);
        self.sidebar_search.dynamic_open = false;
        self.focus_content(window, cx);
    }

    fn reset_sidebar_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_search.pending = None;
        self.sidebar_search.preview = None;
        self.sidebar_search.query = Query::Empty;
        self.sidebar_search
            .input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.refresh_search_results(cx);
    }

    pub(super) fn sidebar_search_pref_changed(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if name == "search.bar_mode"
            && self.sidebar_search_settings().bar_mode == SearchBarMode::None
        {
            self.reset_sidebar_query(window, cx);
            self.sidebar_search.dynamic_open = false;
        }
    }

    pub(super) fn sidebar_panel_changed(
        &mut self,
        from: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = self.current_destination();
        let was_preview = self.sidebar_search.preview.take().is_some();
        if (from == to && !was_preview) || !self.sidebar_search_has_query(cx) {
            return;
        }
        let mode = self.sidebar_search_settings().panel_switch;
        if matches!(self.sidebar_search.query, Query::Panel(_)) || !keep_query(mode, from, to) {
            self.clear_sidebar_search(window, cx);
        } else {
            self.refresh_search_results(cx);
        }
    }

    pub(super) fn on_sidebar_search_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change if self.sidebar_search_visible() => {
                self.queue_sidebar_query(window, cx)
            }
            InputEvent::PressEnter { .. } => self.activate_search_result(window, cx),
            _ => {}
        }
    }

    fn queue_sidebar_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let delay = self.sidebar_search_settings().input_timeout;
        self.sidebar_search.pending = None;
        if delay.is_zero() || self.sidebar_search.input.read(cx).value().is_empty() {
            self.apply_sidebar_query(cx);
            return;
        }
        self.sidebar_search.pending = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |browser, _, cx| browser.apply_sidebar_query(cx));
        }));
    }

    fn apply_sidebar_query(&mut self, cx: &mut Context<Self>) {
        let query = Query::parse(&self.sidebar_search.input.read(cx).value());
        if query == self.sidebar_search.query {
            return;
        }
        match &query {
            Query::Panel(name) => self.sidebar_search.preview = named_panel(name),
            Query::Empty => self.sidebar_search.preview = None,
            Query::Items(_) if matches!(self.sidebar_search.query, Query::Panel(_)) => {
                self.sidebar_search.preview = None;
            }
            Query::Items(_) => {}
        }
        self.sidebar_search.query = query;
        self.refresh_search_results(cx);
    }

    fn refresh_search_results(&mut self, cx: &mut Context<Self>) {
        self.sidebar_search.selected = None;
        self.bookmarks.reset_search_folders();
        self.sidebar_search.scroll.set_offset(point(px(0.), px(0.)));
        let needle = (self.sidebar_destination() == Destination::History)
            .then(|| self.sidebar_search.needle())
            .flatten();
        self.history_panel.update(cx, |history, cx| {
            history.set_query(needle.unwrap_or(""), cx)
        });
        if self.sidebar_destination() == Destination::Bookmarks {
            self.request_bookmark_icons();
        }
        cx.notify();
    }

    fn search_results(&self, cx: &App) -> Vec<(usize, ResultKey)> {
        let Some(needle) = self.sidebar_search.needle() else {
            return Vec::new();
        };
        match self.sidebar_destination() {
            Destination::Tabs(panel) => self
                .searched_tab_rows(panel, needle)
                .into_iter()
                .enumerate()
                .filter(|(_, row)| self.tab_matches_search(row.id, needle))
                .map(|(index, row)| (index, ResultKey::Tab(row.id)))
                .collect(),
            Destination::Bookmarks => self.bookmarks.search_results(needle),
            Destination::History => self.history_panel.read(cx).search_results(),
        }
    }

    fn move_search_selection(
        &mut self,
        direction: Direction,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .sidebar_search
            .input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            return;
        }
        cx.stop_propagation();
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        let results = self.search_results(cx);
        let current = results
            .iter()
            .position(|(_, key)| self.sidebar_search.selected(key));
        if let Some(index) = next_result(current, results.len(), direction) {
            self.scroll_to_selected_result(&results[index], cx);
        }
    }

    fn scroll_to_selected_result(
        &mut self,
        (index, key): &(usize, ResultKey),
        cx: &mut Context<Self>,
    ) {
        self.sidebar_search.selected = Some(key.clone());
        if self.sidebar_destination() == Destination::History {
            self.history_panel.update(cx, |history, cx| {
                history.select_result(*index, key.clone(), cx)
            });
        } else {
            self.sidebar_search.scroll.scroll_to_item(*index);
        }
        cx.notify();
    }

    fn activate_search_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        if matches!(self.sidebar_search.query, Query::Panel(_)) {
            if let Some(destination) = self.sidebar_search.preview {
                self.clear_sidebar_search(window, cx);
                self.activate_destination(destination, window, cx);
            }
            return;
        }
        let results = self.search_results(cx);
        let result = results
            .iter()
            .find(|(_, key)| self.sidebar_search.selected(key))
            .or_else(|| results.first());
        if let Some((_, key)) = result {
            self.open_search_result(key, window, cx);
        } else {
            self.find_tab_in_another_panel(window, cx);
        }
    }

    fn open_search_result(&mut self, key: &ResultKey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            ResultKey::Tab(tab) => self.activate_tab_search_result(*tab, window, cx),
            ResultKey::Bookmark(id) => self.activate_bookmark_search_result(*id, window, cx),
            ResultKey::Visit { url, .. } => {
                self.clear_sidebar_search(window, cx);
                let placement = self.new_tab_placement();
                self.open_tab(self.active_panel, placement, Some(url.clone()), window, cx);
            }
        }
    }

    pub(super) fn activate_tab_search_result(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keep = self.sidebar_search_settings().keep_on_tab_switch;
        self.finish_tab_search_switch(tab, window, cx);
        self.select_tab(tab, window, cx);
        if keep {
            self.focus_sidebar_search(window, cx);
        }
    }

    pub(super) fn finish_tab_search_switch(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matched = self
            .sidebar_search
            .needle()
            .is_some_and(|needle| self.tab_matches_search(tab, needle));
        let panel_preview = matches!(self.sidebar_search.query, Query::Panel(_));
        if panel_preview || (matched && !self.sidebar_search_settings().keep_on_tab_switch) {
            self.clear_sidebar_search(window, cx);
        }
    }

    pub(super) fn activate_bookmark_search_result(
        &mut self,
        id: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = self.bookmarks.tree.node(id).map(|node| node.kind) else {
            return;
        };
        if kind == Kind::Folder {
            self.bookmarks.toggle_search_folder(id);
            self.request_bookmark_icons();
            cx.notify();
        } else {
            self.clear_sidebar_search(window, cx);
            self.open_bookmark(id, BookmarkOpen::Foreground(self.active_panel), window, cx);
        }
    }

    fn find_tab_in_another_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Destination::Tabs(active) = self.sidebar_destination() else {
            return;
        };
        let Some(needle) = self.sidebar_search.needle() else {
            return;
        };
        let next = (0..PANELS.len())
            .filter(|panel| *panel != active)
            .find(|panel| !self.searched_tab_rows(*panel, needle).is_empty());
        if let Some(panel) = next {
            self.select_panel(panel, window, cx);
            if self.sidebar_search_visible() {
                self.focus_sidebar_search(window, cx);
            }
        }
    }

    fn activate_destination(
        &mut self,
        destination: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match destination {
            Destination::Tabs(panel) => self.select_panel(panel, window, cx),
            Destination::Bookmarks => self.show_sidebar_view(SidebarView::Bookmarks, window, cx),
            Destination::History => self.show_sidebar_view(SidebarView::History, window, cx),
        }
    }

    fn search_shortcut(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .sidebar_search
            .input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            return;
        }
        if key.key == "menu" || (key.key == "f10" && key.modifiers.shift) {
            self.open_bookmark_result_menu(window, cx);
            return;
        }
        let destination = {
            let prefs = self.prefs.borrow();
            [
                ("search.bookmarks_shortcut", Destination::Bookmarks),
                ("search.history_shortcut", Destination::History),
            ]
            .into_iter()
            .find_map(|(name, destination)| {
                shortcut_matches(prefs.str(name), key).then_some(destination)
            })
        };
        let Some(destination) = destination else {
            return;
        };
        cx.stop_propagation();
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        self.sidebar_search.preview =
            (self.sidebar_destination() != destination).then_some(destination);
        self.refresh_search_results(cx);
    }

    fn open_bookmark_result_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let results = self.search_results(cx);
        let chosen = results
            .iter()
            .find(|(_, key)| self.sidebar_search.selected(key));
        let Some((index, ResultKey::Bookmark(id))) = chosen.or_else(|| results.first()) else {
            return;
        };
        let Some(bounds) = self.sidebar_search.scroll.bounds_for_item(*index) else {
            return;
        };
        cx.stop_propagation();
        let origin = point(bounds.left(), bounds.bottom());
        self.open_bookmark_menu(*id, origin, window, cx);
    }

    pub(super) fn finish_search_menu_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let searching_bookmarks = self.sidebar_destination() == Destination::Bookmarks
            && self.sidebar_search.needle().is_some();
        if searching_bookmarks && !self.prefs.borrow().bool("search.menu_trigger") {
            self.clear_sidebar_search(window, cx);
        }
    }

    fn escape_sidebar_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .sidebar_search
            .input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            cx.stop_propagation();
            self.clear_sidebar_search(window, cx);
        }
    }

    fn clear_search_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_search.input.read(cx).value().is_empty() {
            self.clear_sidebar_search(window, cx);
        } else {
            self.reset_sidebar_query(window, cx);
            self.focus_sidebar_search(window, cx);
        }
    }

    pub(super) fn render_sidebar_search(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let count = self
            .sidebar_search
            .needle()
            .map(|_| self.search_results(cx).len());
        h_flex()
            .id("sidebar-search")
            .flex_none()
            .px(scaled_px(style::MARGIN))
            .h(scaled_px(style::SIDEBAR_SEARCH_HEIGHT))
            .gap_1()
            .text_color(style::toolbar_fg())
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.search_shortcut(&event.keystroke, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.move_search_selection(Direction::Previous, window, cx)
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.move_search_selection(Direction::Next, window, cx)
            }))
            .capture_action(
                cx.listener(|this, _: &Escape, window, cx| this.escape_sidebar_search(window, cx)),
            )
            .child(self.render_sidebar_search_input())
            .when_some(count, |bar, count| {
                bar.child(
                    div()
                        .text_size(style::count_font())
                        .child(count.to_string()),
                )
            })
            .child(self.render_search_clear(cx))
    }

    fn render_sidebar_search_input(&self) -> Input {
        Input::new(&self.sidebar_search.input)
            .flex_1()
            .min_w_0()
            .bg(style::toolbar_bg())
            .text_color(style::toolbar_fg())
            .text_size(style::tab_font())
            .aria_label("Search sidebar")
    }

    fn render_search_clear(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("clear-sidebar-search")
            .flex_none()
            .p_1()
            .cursor_pointer()
            .child(
                svg()
                    .data(style::icon::CLOSE)
                    .size(scaled_px(style::FAVICON))
                    .text_color(style::toolbar_fg()),
            )
            .on_click(cx.listener(|this, _, window, cx| this.clear_search_button(window, cx)))
    }
}

fn shortcut_matches(preference: &str, key: &Keystroke) -> bool {
    let Some(shortcut) = SearchShortcut::parse(preference) else {
        return false;
    };
    let actual = &key.modifiers;
    let modifiers_match = shortcut.ctrl == actual.control
        && shortcut.alt == actual.alt
        && shortcut.meta == actual.platform;
    modifiers_match && !actual.shift && shortcut.key.eq_ignore_ascii_case(&key.key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::{PrefValue, Prefs};
    use crate::tabs::{Placement, TabTree};
    use std::time::Duration;

    #[test]
    fn filters_folded_tab_trees_without_changing_the_fold() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelStart);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(1));
        tree.insert(4, 0, Placement::PanelEnd);
        tree.insert(5, 1, Placement::PanelStart);
        tree.toggle_fold(1);
        let rows = retain_matches_and_ancestors(
            tree.unfolded_rows(0),
            |row| row.level,
            |row| {
                let (title, url) = match row.id {
                    2 => ("Winter", "https://example.test/ORCHARD"),
                    3 => ("Unrelated Child", "https://example.test/"),
                    4 => ("Orchard Notes", "https://notes.test/"),
                    _ => ("Parent", ""),
                };
                matches_text("orchard", title, url)
            },
        );
        let shown = rows.iter().map(|row| row.id).collect::<Vec<_>>();
        assert_eq!(shown, [1, 2, 4]);
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            [1, 4]
        );
        assert!(tree.rows(0)[0].folded);
    }

    #[test]
    fn parses_panel_queries_without_filtering_panel_contents() {
        assert_eq!(Query::parse(". yOuT"), Query::Panel("yout".into()));
        assert_eq!(named_panel("yout"), Some(Destination::Tabs(2)));
        assert_eq!(named_panel("hist"), Some(Destination::History));
        assert_eq!(named_panel("missing"), None);
        assert_eq!(Query::parse("r"), Query::Empty);
        assert_eq!(Query::parse("猫"), Query::Items("猫".into()));
    }

    #[test]
    fn chooses_results_in_display_order_without_wrapping() {
        assert_eq!(next_result(None, 3, Direction::Next), Some(0));
        assert_eq!(next_result(None, 3, Direction::Previous), Some(2));
        assert_eq!(next_result(Some(1), 3, Direction::Next), Some(2));
        assert_eq!(next_result(Some(1), 3, Direction::Previous), Some(0));
        assert_eq!(next_result(Some(2), 3, Direction::Next), None);
        assert_eq!(next_result(Some(0), 3, Direction::Previous), None);
        assert_eq!(next_result(None, 0, Direction::Next), None);
    }

    #[test]
    fn reads_sidebery_defaults_and_changed_search_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let defaults = SidebarSearchSettings::from_prefs(&prefs);
        assert_eq!(defaults.bar_mode, SearchBarMode::Dynamic);
        assert_eq!(defaults.input_timeout, Duration::from_millis(300));
        assert!(!defaults.keep_on_tab_switch);
        assert!(keep_query(
            defaults.panel_switch,
            Destination::Tabs(0),
            Destination::Tabs(1)
        ));
        assert!(!keep_query(
            defaults.panel_switch,
            Destination::Tabs(0),
            Destination::History
        ));
        assert!(SearchShortcut::parse(prefs.str("search.history_shortcut")).is_none());
        assert!(SearchShortcut::parse(prefs.str("search.bookmarks_shortcut")).is_none());
        assert!(!prefs.bool("search.menu_trigger"));
        prefs
            .set("search.bar_mode", PrefValue::Str("static".into()))
            .unwrap();
        prefs
            .set("search.panel_switch", PrefValue::Str("any".into()))
            .unwrap();
        prefs
            .set("search.input_timeout", PrefValue::Int(0))
            .unwrap();
        prefs
            .set("search.tab_switch", PrefValue::Bool(true))
            .unwrap();
        let settings = SidebarSearchSettings::from_prefs(&prefs);
        assert_eq!(settings.bar_mode, SearchBarMode::Static);
        assert!(settings.input_timeout.is_zero());
        assert!(settings.keep_on_tab_switch);
        assert!(keep_query(
            settings.panel_switch,
            Destination::Bookmarks,
            Destination::History
        ));
        assert!(!keep_query(
            SearchPanelSwitch::None,
            Destination::Tabs(0),
            Destination::Tabs(1)
        ));
    }
}
