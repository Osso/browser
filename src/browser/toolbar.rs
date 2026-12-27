//! Vivaldi-like toolbar: back, forward, reload/stop and the address field
//! with history suggestions.

#[cfg(feature = "history")]
use std::sync::Arc;
use std::{cell::RefCell, rc::Rc};

use gpui_kit::assets::IconName;
use gpui_kit::base::input::{Escape, MoveDown, MoveUp};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Button, Metal as _, Palette};

#[cfg(feature = "bookmarks")]
use super::bookmarks_panel::{bookmark_star_svg, bookmarkable_url};
use super::panel_commands::{
    CommandTarget, PanelCommand, panel_command_query, suggest_panel_commands,
};
#[cfg(feature = "history")]
use super::site_icons::SiteIcons;
use super::style::{self, scaled_px};
#[cfg(feature = "history")]
use super::style::{SiteIcon, site_icon};
use crate::engine::{TabId, site_connection::SiteConnection};
#[cfg(feature = "history")]
use crate::history::History;
use crate::history::Suggestions;
use crate::prefs::Prefs;
use crate::settings::{AddressTarget, Settings};

mod site_info;

const PLACEHOLDER: &str = "Search or enter address";
const BACK_ICON: &[u8] = include_bytes!("../../assets/icons/toolbar-back.svg");
const FORWARD_ICON: &[u8] = include_bytes!("../../assets/icons/toolbar-forward.svg");
const RELOAD_ICON: &[u8] = include_bytes!("../../assets/icons/toolbar-reload.svg");
const STOP_ICON: &[u8] = include_bytes!("../../assets/icons/toolbar-stop.svg");

pub(super) enum ToolbarEvent {
    QueryAddressCommands,
    Navigate(String),
    PanelCommand(PanelCommand),
    Back,
    Forward,
    Reload,
    Stop,
    ToggleLogins,
    #[cfg(feature = "history")]
    QueryIcons(Vec<String>),
    #[cfg(feature = "bookmarks")]
    BookmarkPage,
    TrustRejectedCertificate {
        tab: TabId,
        uri: String,
        sha256: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
struct Suggestion {
    icon: &'static [u8],
    title: String,
    /// The address of a visited page.
    detail: Option<String>,
    target: SuggestionTarget,
    /// The target is in the history, so its favicon can replace `icon`.
    visited: bool,
    /// What the address field appends to the typed text for this row.
    completion: Option<String>,
}

impl Suggestion {
    /// The title, or the address of a visit that has an empty title.
    fn accessible_name(&self) -> String {
        match &self.detail {
            Some(detail) if self.title.trim().is_empty() => detail.clone(),
            _ => self.title.clone(),
        }
    }

    fn visited_url(&self) -> Option<&String> {
        match &self.target {
            SuggestionTarget::Url(url) if self.visited => Some(url),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SuggestionTarget {
    Url(String),
    Panel(PanelCommand),
}

/// Return the scheme (including its separator), authority and remaining URL.
fn split_display_url(url: &str) -> (&str, &str, &str) {
    let (scheme, address) = url
        .split_once("://")
        .map_or(("", url), |(scheme, rest)| (&url[..scheme.len() + 3], rest));
    let end = address.find(['/', '?', '#']).unwrap_or(address.len());
    (scheme, &address[..end], &address[end..])
}

/// The address display's bold part: web URLs show only the host,
/// other schemes keep their scheme. Returns it with the dimmed rest.
fn display_host(url: &str) -> (String, &str) {
    let (scheme, host, rest) = split_display_url(url);
    let web = scheme.eq_ignore_ascii_case("https://") || scheme.eq_ignore_ascii_case("http://");
    let host = if web {
        host.to_owned()
    } else {
        format!("{scheme}{host}")
    };
    (host, rest)
}

/// Rows under the address field. Like Firefox, an autofilled origin that
/// completes the typed text comes first, so Enter visits it; the search or
/// "Go to" row follows. Without `complete` (the user deleted text), Enter
/// takes the text as it is and the origin comes second.
fn build_suggestion_rows(
    settings: &Settings,
    text: &str,
    found: Suggestions,
    complete: bool,
) -> Vec<Suggestion> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let (title, icon, url) = match settings.resolve_address(text) {
        AddressTarget::Search { engine, query, url } => (
            format!("{} search: {query}", engine.name),
            style::icon::SEARCH,
            url,
        ),
        AddressTarget::Url(url) => (format!("Go to {url}"), style::icon::WEB, url),
    };
    let mut rows = Vec::new();
    // The autofilled origin already covers a "Go to" row for the same address.
    let same_address = found
        .autofill
        .as_ref()
        .is_some_and(|origin| origin.trim_end_matches('/') == url.trim_end_matches('/'));
    if !same_address {
        rows.push(Suggestion {
            icon,
            title,
            detail: None,
            target: SuggestionTarget::Url(url),
            visited: false,
            completion: None,
        });
    }
    if let Some(mut row) = found.autofill.map(autofill_row) {
        row.completion = complete.then(|| completion(text, &row.title)).flatten();
        let index = if row.completion.is_some() {
            0
        } else {
            rows.len()
        };
        rows.insert(index, row);
    }
    let history = found.visits.into_iter().map(|visit| Suggestion {
        icon: style::icon::CLOCK,
        title: visit.title,
        detail: Some(visit.url.clone()),
        target: SuggestionTarget::Url(visit.url),
        visited: true,
        completion: None,
    });
    rows.extend(history);
    rows
}

/// The rest of `address` after the typed text.
fn completion(typed: &str, address: &str) -> Option<String> {
    let (start, rest) = address.split_at_checked(typed.len())?;
    start.eq_ignore_ascii_case(typed).then(|| rest.to_owned())
}

/// The field's text for a page row that the user selected, and the length of
/// its part before the highlight. An address that continues the typed text is
/// shown as its completion; any other address replaces the text.
fn selected_address(typed: &str, url: &str) -> (String, usize) {
    let (scheme, _, _) = split_display_url(url);
    let address = &url[scheme.len()..];
    let without_www = address.strip_prefix("www.").unwrap_or(address);
    let rest = [url, address, without_www]
        .into_iter()
        .find_map(|address| completion(typed, address));
    match rest {
        Some(rest) => (format!("{typed}{rest}"), typed.len()),
        None => {
            let address = url.strip_prefix("https://").unwrap_or(url);
            (address.to_owned(), address.len())
        }
    }
}

fn autofill_row(origin: String) -> Suggestion {
    let (_, host, path) = split_display_url(&origin);
    Suggestion {
        icon: style::icon::WEB,
        title: format!("{}{path}", host.strip_prefix("www.").unwrap_or(host)),
        detail: None,
        target: SuggestionTarget::Url(origin),
        visited: true,
        completion: None,
    }
}

fn build_panel_suggestions(query: &str, prefs: &Prefs, extra: &[CommandTarget]) -> Vec<Suggestion> {
    suggest_panel_commands(query, prefs, extra)
        .into_iter()
        .map(|(command, title, icon)| Suggestion {
            icon,
            title,
            detail: None,
            target: SuggestionTarget::Panel(command),
            visited: false,
            completion: None,
        })
        .collect()
}

fn move_selection(selected: usize, count: usize, forward: bool) -> usize {
    if count == 0 {
        return 0;
    }
    let selected = selected.min(count - 1);
    if forward {
        (selected + 1) % count
    } else if selected == 0 {
        count - 1
    } else {
        selected - 1
    }
}

pub struct Toolbar {
    input: Entity<InputState>,
    #[cfg(feature = "history")]
    history: Rc<RefCell<History>>,
    prefs: Rc<RefCell<Prefs>>,
    page_url: String,
    #[cfg(feature = "bookmarks")]
    bookmarked: bool,
    loading: bool,
    can_back: bool,
    can_forward: bool,
    login_eligible: bool,
    login_focus: FocusHandle,
    site_info: site_info::SiteInfo,
    suggestions: Vec<Suggestion>,
    command_targets: Vec<CommandTarget>,
    selected: usize,
    /// The user's text since the field got focus, without a completion or the
    /// address of a selected row.
    typed: Option<String>,
    /// The field's text while `typed` is set.
    shown: String,
    /// The length of `shown` before its highlighted completion.
    kept: usize,
    /// The last edit added text at the end, so the field may complete it.
    complete: bool,
    #[cfg(feature = "history")]
    icons: SiteIcons,
    _input_subscription: Subscription,
}

impl EventEmitter<ToolbarEvent> for Toolbar {}

impl Toolbar {
    pub fn new(
        #[cfg(feature = "history")] history: Rc<RefCell<History>>,
        prefs: Rc<RefCell<Prefs>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(PLACEHOLDER));
        let subscription = cx.subscribe_in(&input, window, Self::on_input_event);
        Self {
            input,
            #[cfg(feature = "history")]
            history,
            prefs,
            page_url: String::new(),
            #[cfg(feature = "bookmarks")]
            bookmarked: false,
            loading: false,
            can_back: false,
            can_forward: false,
            login_eligible: false,
            login_focus: cx.focus_handle(),
            site_info: site_info::SiteInfo::default(),
            suggestions: Vec::new(),
            command_targets: Vec::new(),
            selected: 0,
            typed: None,
            shown: String::new(),
            kept: 0,
            complete: false,
            #[cfg(feature = "history")]
            icons: SiteIcons::default(),
            _input_subscription: subscription,
        }
    }

    /// Shows the active tab's state without overwriting the focused editor.
    pub fn set_page(
        &mut self,
        url: &str,
        loading: bool,
        can_back: bool,
        can_forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page_url = url.to_owned();
        self.loading = loading;
        self.can_back = can_back;
        self.can_forward = can_forward;
        if !self.is_address_focused(window, cx) {
            self.input.update(cx, |input, cx| {
                input.set_value(url, window, cx);
            });
            self.close_suggestions();
        }
        cx.notify();
    }

    pub(super) fn set_site_connection(
        &mut self,
        tab: TabId,
        connection: SiteConnection,
        cx: &mut Context<Self>,
    ) {
        if self.site_info.set_connection(tab, connection) {
            cx.notify();
        }
    }

    #[cfg(feature = "bookmarks")]
    pub(super) fn set_bookmarked(&mut self, bookmarked: bool, cx: &mut Context<Self>) {
        if self.bookmarked != bookmarked {
            self.bookmarked = bookmarked;
            cx.notify();
        }
    }

    pub fn set_login_eligible(&mut self, eligible: bool) {
        self.login_eligible = eligible;
    }

    pub fn focus_login_key(&self, window: &mut Window, cx: &mut App) {
        self.login_focus.focus(window, cx);
    }

    /// Focuses the address field and selects its complete contents.
    pub fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let already_focused = self.is_address_focused(window, cx);
        self.forget_edit();
        self.input.update(cx, |input, cx| {
            if !already_focused {
                input.set_value(self.page_url.as_str(), window, cx);
            }
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.refresh_suggestions(cx);
        cx.notify();
    }

    pub fn is_address_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    fn settings(&self) -> Settings {
        Settings::from_prefs(&self.prefs.borrow())
    }

    pub(super) fn set_address_targets(&mut self, targets: Vec<CommandTarget>) {
        self.command_targets = targets;
    }

    pub(super) fn refresh_suggestions(&mut self, cx: &mut Context<Self>) {
        let text = match &self.typed {
            Some(typed) => typed.clone(),
            None => self.input.read(cx).value().to_string(),
        };
        if text.trim().is_empty() {
            self.close_suggestions();
            return;
        }
        self.suggestions = if let Some(query) = panel_command_query(&text) {
            build_panel_suggestions(query, &self.prefs.borrow(), &self.command_targets)
        } else {
            self.navigation_suggestions(&text)
        };
        self.selected = 0;
        #[cfg(feature = "history")]
        self.query_missing_icons(cx);
    }

    #[cfg(feature = "history")]
    fn query_missing_icons(&mut self, cx: &mut Context<Self>) {
        let visited = self.suggestions.iter().filter_map(Suggestion::visited_url);
        let urls = self.icons.take_missing(visited);
        if !urls.is_empty() {
            cx.emit(ToolbarEvent::QueryIcons(urls));
        }
    }

    #[cfg(feature = "history")]
    pub(super) fn remember_icon(&mut self, url: &str, image: Arc<Image>, cx: &mut Context<Self>) {
        self.icons.remember(url, image);
        if !self.suggestions.is_empty() {
            cx.notify();
        }
    }

    /// The field shows the page's address again.
    fn forget_edit(&mut self) {
        self.typed = None;
        self.complete = false;
    }

    /// Records the user's edit. Returns false for the field's own change.
    fn accept_edit(&mut self, cx: &App) -> bool {
        let input = self.input.read(cx);
        let text = input.value().to_string();
        let edited = self.typed.is_some();
        if edited && text == self.shown {
            return false;
        }
        let deleted = edited && self.shown[..self.kept].starts_with(&text);
        self.complete = !deleted && input.cursor() == text.len();
        self.record_typed(text);
        true
    }

    fn record_typed(&mut self, text: String) {
        self.kept = text.len();
        self.shown.clone_from(&text);
        self.typed = Some(text);
    }

    /// Shows the first row's completion after the typed text.
    fn show_completion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typed) = &self.typed else {
            return;
        };
        let row = self.suggestions.first();
        let rest = row.and_then(|row| row.completion.as_deref());
        let text = format!("{typed}{}", rest.unwrap_or_default());
        self.show_in_field(text, typed.len(), window, cx);
    }

    /// Shows the address of the row that the user selected with the keyboard.
    /// A search, "Go to" or panel row, and a closed list, show the typed text.
    fn show_selected_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.typed.is_none() {
            self.record_typed(self.input.read(cx).value().to_string());
        }
        let typed = self.typed.as_deref().unwrap_or_default();
        let row = self.suggestions.get(self.selected);
        let (text, kept) = match row.and_then(Suggestion::visited_url) {
            Some(url) => selected_address(typed, url),
            None => (typed.to_owned(), typed.len()),
        };
        self.show_in_field(text, kept, window, cx);
    }

    /// Replaces the field's text and highlights the part after `kept`, so that
    /// the next character replaces that part.
    fn show_in_field(
        &mut self,
        text: String,
        kept: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text == self.shown && kept == self.kept {
            return;
        }
        let old_end = self.shown.len();
        self.shown.clone_from(&text);
        self.kept = kept;
        self.input.update(cx, |input, cx| {
            let end = text.len();
            input.set_selected_range(0..old_end, cx);
            input.replace(text, window, cx);
            input.set_selected_range(kept..end, cx);
        });
    }

    fn navigation_suggestions(&self, text: &str) -> Vec<Suggestion> {
        #[cfg(feature = "history")]
        let limit = self.prefs.borrow().int("history.suggestions") as usize;
        #[cfg(feature = "history")]
        let found =
            self.history
                .borrow()
                .suggestions(text.trim(), limit, std::time::SystemTime::now());
        #[cfg(not(feature = "history"))]
        let found = Suggestions::default();
        build_suggestion_rows(&self.settings(), text, found, self.complete)
    }

    /// Escape with no suggestions open: back to the page's URL, selected.
    fn revert_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_edit();
        self.input.update(cx, |input, cx| {
            input.set_value(self.page_url.as_str(), window, cx);
            input.select_all(window, cx);
        });
        self.close_suggestions();
        cx.stop_propagation();
        cx.notify();
    }

    fn close_suggestions(&mut self) {
        self.suggestions.clear();
        self.selected = 0;
    }

    fn on_input_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change | InputEvent::Focus => {
                if !self.is_address_focused(window, cx) {
                    return;
                }
                if matches!(event, InputEvent::Change) && !self.accept_edit(cx) {
                    return;
                }
                if panel_command_query(&self.input.read(cx).value()).is_some() {
                    cx.emit(ToolbarEvent::QueryAddressCommands);
                } else {
                    self.refresh_suggestions(cx);
                    self.show_completion(window, cx);
                }
            }
            InputEvent::Blur => self.close_suggestions(),
            InputEvent::PressEnter { .. } => self.submit_selection(window, cx),
        }
        cx.notify();
    }

    fn submit_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.suggestions.get(self.selected) {
            self.submit_target(row.target.clone(), window, cx);
            return;
        }
        let text = self.input.read(cx).value();
        if panel_command_query(&text).is_none() {
            let url = self.settings().address_url(&text);
            self.submit_target(SuggestionTarget::Url(url), window, cx);
        }
    }

    fn submit_target(
        &mut self,
        target: SuggestionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_suggestions();
        let event = match target {
            SuggestionTarget::Url(url) => ToolbarEvent::Navigate(url),
            SuggestionTarget::Panel(command) => ToolbarEvent::PanelCommand(command),
        };
        cx.emit(event);
        window.blur(cx);
        cx.notify();
    }

    fn capture_suggestion_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_address_focused(window, cx) {
            return;
        }
        if self.suggestions.is_empty() {
            if key == "escape" {
                self.revert_address(window, cx);
            }
            return;
        }
        let count = self.suggestions.len();
        match key {
            "up" => self.selected = move_selection(self.selected, count, false),
            "down" => self.selected = move_selection(self.selected, count, true),
            "escape" => self.close_suggestions(),
            _ => return,
        }
        self.show_selected_row(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn navigation_button(
        (id, label): (&'static str, &'static str),
        icon: &'static [u8],
        enabled: bool,
        event: fn() -> ToolbarEvent,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let color = if enabled {
            style::nav_enabled_fg()
        } else {
            style::nav_disabled_fg()
        };
        let plate = div()
            .flex()
            .items_center()
            .justify_center()
            .size(scaled_px(style::TOOLBAR_NAV_PLATE))
            .rounded(scaled_px(style::TOOLBAR_NAV_PLATE / 2.0))
            .child(toolbar_icon(icon, style::TOOLBAR_NAV_ICON, color))
            .when(enabled, |plate| {
                plate.group_hover("toolbar-nav", |s| s.bg(style::hover_overlay()))
            });
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .aria_disabled(!enabled)
            .group("toolbar-nav")
            .flex_none()
            .w(scaled_px(style::TOOLBAR_NAV_SLOT))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .child(plate)
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(event())))
            })
    }

    fn render_display(&self) -> Div {
        let field = div()
            .flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .items_center()
            .overflow_hidden();
        if self.page_url.is_empty() {
            return field.child(
                div()
                    .text_color(style::address_detail_fg())
                    .child(PLACEHOLDER),
            );
        }
        let (host, rest) = display_host(&self.page_url);
        field
            .child(div().flex_shrink_0().child(host))
            .child(dimmed_truncated_text(rest.to_owned()))
    }

    fn render_suggestion(
        &self,
        index: usize,
        row: &Suggestion,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let target = row.target.clone();
        let selected = index == self.selected;
        #[cfg(feature = "history")]
        let icon = self
            .visited_icon(row, cx)
            .unwrap_or_else(|| suggestion_icon(row));
        #[cfg(not(feature = "history"))]
        let icon = suggestion_icon(row);
        suggestion_row(index, row, icon, selected).on_click(
            cx.listener(move |this, _, window, cx| this.submit_target(target.clone(), window, cx)),
        )
    }

    #[cfg(feature = "history")]
    fn visited_icon(&self, row: &Suggestion, cx: &App) -> Option<AnyElement> {
        let image = self.icons.get(row.visited_url()?)?;
        let icon = SiteIcon::Image(image.clone());
        let background = Palette::of(cx).raised.into();
        Some(site_icon(icon, scaled_px(style::SUGGESTION_ICON), background).into_any_element())
    }

    fn render_suggestions(&self, cx: &mut Context<Self>) -> Deferred {
        let rows: Vec<_> = self
            .suggestions
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_suggestion(index, row, cx))
            .collect();
        deferred(
            div()
                .absolute()
                .top(scaled_px(style::ADDRESS_HEIGHT + style::SUGGESTION_OFFSET))
                .left_0()
                .right_0()
                .rounded(scaled_px(8.))
                .plate(&Palette::of(cx))
                .p(scaled_px(style::SUGGESTION_PADDING))
                .occlude()
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .children(rows),
        )
    }

    fn bind_suggestion_keys(address: Div, cx: &mut Context<Self>) -> Div {
        address
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.capture_suggestion_key(&event.keystroke.key, window, cx);
            }))
            // GPUI dispatches bound input actions before raw key events.
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.capture_suggestion_key("up", window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.capture_suggestion_key("down", window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                this.capture_suggestion_key("escape", window, cx);
            }))
    }

    fn render_address_field(&self, focused: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let address = div()
            .id("address-text")
            .flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .items_center();
        let address = if focused {
            address.child(self.render_address_input())
        } else {
            address
                .cursor_text()
                .role(Role::Button)
                .aria_label("Edit address")
                .on_click(cx.listener(|this, _, window, cx| this.focus_address(window, cx)))
                .child(self.render_display())
        };
        let field = address_field_frame(focused, cx)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .items_center()
                    .gap(scaled_px(style::ADDRESS_ICON_GAP / 2.))
                    .child(self.render_site_info(cx))
                    .child(address),
            )
            .when(self.login_eligible, |field| {
                field.child(self.render_login_key(cx))
            });
        #[cfg(feature = "bookmarks")]
        let field = field.when(bookmarkable_url(&self.page_url), |field| {
            field.child(self.render_bookmark_star(cx))
        });
        field
    }

    fn render_login_key(&self, cx: &mut Context<Self>) -> Button {
        Button::new("enpass-logins")
            .ghost()
            .icon(IconName::Key)
            .accessibility_label("Enpass logins")
            .tooltip("Enpass logins")
            .track_focus(&self.login_focus)
            .h(scaled_px(style::ADDRESS_HEIGHT - 4.))
            .w(scaled_px(style::ADDRESS_HEIGHT - 2.))
            .text_color(style::security_icon_fg())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ToolbarEvent::ToggleLogins)))
    }

    #[cfg(feature = "bookmarks")]
    fn render_bookmark_star(&self, cx: &mut Context<Self>) -> Button {
        let (color, label) = if self.bookmarked {
            (style::accent_mark(style::is_dark()), "Edit bookmark")
        } else {
            (style::security_icon_fg(), "Bookmark this page")
        };
        let icon = svg()
            .data(&bookmark_star_svg(self.bookmarked))
            .size(scaled_px(style::NAV_ICON))
            .flex_none()
            .text_color(color);
        Button::new("bookmark-page")
            .ghost()
            .w(scaled_px(style::ADDRESS_HEIGHT - 2.))
            .h(scaled_px(style::ADDRESS_HEIGHT - 2.))
            .p_0()
            .accessibility_label(label)
            .tooltip(label)
            .child(icon)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ToolbarEvent::BookmarkPage)))
    }

    fn render_address_input(&self) -> impl IntoElement {
        Input::new(&self.input)
            .appearance(false)
            .text_color(style::toolbar_fg())
            .text_size(scaled_px(style::ADDRESS_FONT))
            .h_full()
            .flex_1()
            .min_w_0()
            .p_0()
    }

    fn render_address(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let focused = self.is_address_focused(window, cx);
        let field = div()
            .relative()
            .flex_1()
            .min_w_0()
            .ml(scaled_px(style::TOOLBAR_ADDRESS_GAP));
        Self::bind_suggestion_keys(field, cx)
            .child(self.render_address_field(focused, cx))
            .when(focused && !self.suggestions.is_empty(), |field| {
                field.child(self.render_suggestions(cx))
            })
    }

    fn render_navigation_buttons(&self, cx: &mut Context<Self>) -> [Stateful<Div>; 3] {
        let (reload_label, reload_icon, reload_event): (_, _, fn() -> ToolbarEvent) =
            if self.loading {
                ("Stop loading", STOP_ICON, || ToolbarEvent::Stop)
            } else {
                ("Reload", RELOAD_ICON, || ToolbarEvent::Reload)
            };
        [
            Self::navigation_button(
                ("back", "Back"),
                BACK_ICON,
                self.can_back,
                || ToolbarEvent::Back,
                cx,
            ),
            Self::navigation_button(
                ("forward", "Forward"),
                FORWARD_ICON,
                self.can_forward,
                || ToolbarEvent::Forward,
                cx,
            ),
            Self::navigation_button(
                ("reload-stop", reload_label),
                reload_icon,
                true,
                reload_event,
                cx,
            ),
        ]
    }
}

fn address_field_frame(focused: bool, cx: &App) -> Stateful<Div> {
    div()
        .id("address-field")
        .flex()
        .items_center()
        .h(scaled_px(style::ADDRESS_HEIGHT))
        .rounded(scaled_px(style::ADDRESS_RADIUS))
        .well(&Palette::of(cx), focused)
        .text_size(scaled_px(style::ADDRESS_FONT))
        .font_weight(FontWeight::NORMAL)
        .px(scaled_px(style::ADDRESS_PADDING - 1.))
        .py(scaled_px(1.))
        .gap_2()
}

fn suggestion_icon(row: &Suggestion) -> AnyElement {
    toolbar_icon(row.icon, style::SUGGESTION_ICON, style::address_detail_fg()).into_any_element()
}

fn suggestion_row(
    index: usize,
    row: &Suggestion,
    icon: AnyElement,
    selected: bool,
) -> Stateful<Div> {
    let address = row.detail.as_ref().filter(|_| !row.title.trim().is_empty());
    let height = if address.is_some() {
        style::SUGGESTION_PAGE_HEIGHT
    } else {
        style::SUGGESTION_HEIGHT
    };
    let frame = div()
        .id(("address-suggestion", index))
        .role(Role::ListBoxOption)
        .aria_label(row.accessible_name())
        .aria_selected(selected)
        .flex()
        .items_center()
        .h(scaled_px(height))
        .px(scaled_px(style::SUGGESTION_ROW_PADDING))
        .gap(scaled_px(style::SUGGESTION_ICON_GAP))
        .rounded(scaled_px(style::RADIUS))
        .border_1()
        .border_color(rgba(0x00000000))
        .text_size(scaled_px(14.))
        .text_color(style::toolbar_fg())
        .cursor_pointer();
    let frame = if selected {
        frame
            .bg(style::pressed_overlay())
            .border_color(style::selected_border())
    } else {
        frame.hover(|s| s.bg(style::hover_overlay()))
    };
    frame.child(icon).child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .line_height(scaled_px(18.))
                    .child(row.accessible_name()),
            )
            .when_some(address, |text, address| {
                let address = address.strip_prefix("https://").unwrap_or(address);
                text.child(
                    dimmed_truncated_text(address.to_owned())
                        .text_size(scaled_px(12.))
                        .line_height(scaled_px(15.)),
                )
            }),
    )
}

fn dimmed_truncated_text(text: String) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_color(style::address_detail_fg())
        .child(text)
}

fn toolbar_icon(icon: &'static [u8], size: f32, color: Rgba) -> impl IntoElement {
    svg()
        .data(icon)
        .size(scaled_px(size))
        .flex_shrink_0()
        .text_color(color)
}

impl Render for Toolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .w_full()
            .h(scaled_px(style::TOOLBAR_HEIGHT))
            .flex_shrink_0()
            .px(scaled_px(style::TOOLBAR_PADDING))
            .bg(style::page_toolbar_bg())
            .text_color(style::toolbar_fg())
            .text_size(scaled_px(14.))
            .children(self.render_navigation_buttons(cx))
            .child(self.render_address(window, cx))
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "history")]
    use super::Suggestion;
    use super::{
        Settings, SuggestionTarget, Suggestions, build_suggestion_rows, display_host,
        move_selection, selected_address, split_display_url, style,
    };

    #[test]
    fn address_display_hides_only_web_schemes() {
        let shown = [
            "https://example.org/a?b",
            "HTTP://Example.org",
            "file:///tmp/x.html",
            "about:blank",
        ]
        .map(display_host);
        assert_eq!(
            shown,
            [
                ("example.org".to_owned(), "/a?b"),
                ("Example.org".to_owned(), ""),
                ("file://".to_owned(), "/tmp/x.html"),
                ("about:blank".to_owned(), ""),
            ]
        );
    }
    #[cfg(feature = "history")]
    use crate::history::Visit;

    fn none() -> Suggestions {
        Suggestions {
            autofill: None,
            visits: Vec::new(),
        }
    }

    fn autofill(origin: &str) -> Suggestions {
        Suggestions {
            autofill: Some(origin.into()),
            visits: Vec::new(),
        }
    }

    fn shown_rows(text: &str, origin: &str, complete: bool) -> Vec<(String, Option<String>)> {
        build_suggestion_rows(&Settings::default(), text, autofill(origin), complete)
            .into_iter()
            .map(|row| (row.title, row.completion))
            .collect()
    }

    #[test]
    fn autofilled_origin_completes_the_typed_text_and_comes_first() {
        let origin = "https://www.globalcomix.com/";
        assert_eq!(
            shown_rows("Global", origin, true),
            [
                ("globalcomix.com/".into(), Some("comix.com/".into())),
                ("Brave search: Global".into(), None),
            ]
        );
        // The completion continues when the text looks like a URL.
        assert_eq!(
            shown_rows("globalcomix.c", origin, true)[0],
            ("globalcomix.com/".into(), Some("om/".into()))
        );
        assert_eq!(
            shown_rows("example.com", "https://example.com/", true),
            [("example.com/".into(), Some("/".into()))],
            "one row for one address"
        );
    }

    #[test]
    fn selected_page_completes_the_typed_text_or_replaces_it() {
        let shown = |typed: &str, url: &str| {
            let (text, kept) = selected_address(typed, url);
            (text[..kept].to_owned(), text[kept..].to_owned())
        };
        let page = "https://github.com/world-of-osso/game-engine";
        assert_eq!(
            shown("github.com/worl", page),
            ("github.com/worl".into(), "d-of-osso/game-engine".into())
        );
        assert_eq!(
            shown("https://git", page),
            (
                "https://git".into(),
                "hub.com/world-of-osso/game-engine".into()
            )
        );
        assert_eq!(
            shown("exam", "http://www.example.com/a"),
            ("exam".into(), "ple.com/a".into())
        );
        assert_eq!(
            shown("engine", page),
            ("github.com/world-of-osso/game-engine".into(), String::new())
        );
        assert_eq!(
            shown("engine", "http://example.com/engine"),
            ("http://example.com/engine".into(), String::new())
        );
    }

    #[test]
    fn deleted_text_is_not_completed_and_enter_takes_it_as_typed() {
        assert_eq!(
            shown_rows("global", "https://www.globalcomix.com/", false),
            [
                ("Brave search: global".into(), None),
                ("globalcomix.com/".into(), None),
            ]
        );
    }

    #[test]
    fn display_separates_scheme_host_port_and_tail() {
        assert_eq!(
            split_display_url("https://example.com:8443/path?q=x#t"),
            ("https://", "example.com:8443", "/path?q=x#t")
        );
        assert_eq!(
            split_display_url("http://example.com?q=x"),
            ("http://", "example.com", "?q=x")
        );
        assert_eq!(
            split_display_url("https://example.com"),
            ("https://", "example.com", "")
        );
        assert_eq!(split_display_url("about:blank"), ("", "about:blank", ""));
        assert_eq!(
            split_display_url("file:///tmp/test"),
            ("file://", "", "/tmp/test")
        );
        assert_eq!(split_display_url(""), ("", "", ""));
    }

    #[cfg(feature = "history")]
    #[test]
    fn suggestions_preserve_history_order_and_search_target() {
        let rows = build_suggestion_rows(
            &Settings::default(),
            "a desk lamp",
            Suggestions {
                autofill: None,
                visits: vec![
                    Visit {
                        id: 0,
                        t_us: None,
                        title: "Lamp review".into(),
                        url: "https://example.com/review".into(),
                        timestamp_ms: 10,
                    },
                    Visit {
                        id: 1,
                        t_us: None,
                        title: "Lamp shop".into(),
                        url: "https://example.com/shop".into(),
                        timestamp_ms: 20,
                    },
                ],
            },
            true,
        );
        assert_eq!(
            rows,
            vec![
                Suggestion {
                    icon: style::icon::SEARCH,
                    title: "Amazon search: desk lamp".into(),
                    detail: None,
                    target: SuggestionTarget::Url("https://www.amazon.com/s?k=desk%20lamp".into()),
                    visited: false,
                    completion: None,
                },
                Suggestion {
                    icon: style::icon::CLOCK,
                    title: "Lamp review".into(),
                    detail: Some("https://example.com/review".into()),
                    target: SuggestionTarget::Url("https://example.com/review".into()),
                    visited: true,
                    completion: None,
                },
                Suggestion {
                    icon: style::icon::CLOCK,
                    title: "Lamp shop".into(),
                    detail: Some("https://example.com/shop".into()),
                    target: SuggestionTarget::Url("https://example.com/shop".into()),
                    visited: true,
                    completion: None,
                },
            ]
        );
    }

    #[test]
    fn typed_navigation_matches_the_address_resolver() {
        let settings = Settings::default();
        for (text, title, target, icon) in [
            (
                "g rust.rs",
                "Google search: rust.rs",
                "https://www.google.com/search?q=rust.rs",
                style::icon::SEARCH,
            ),
            (
                "  g   http://example.com  ",
                "Google search: http://example.com",
                "https://www.google.com/search?q=http%3A%2F%2Fexample.com",
                style::icon::SEARCH,
            ),
            (
                "desk lamp",
                "Brave search: desk lamp",
                "https://search.brave.com/search?q=desk%20lamp",
                style::icon::SEARCH,
            ),
            (
                "example.com/a",
                "Go to https://example.com/a",
                "https://example.com/a",
                style::icon::WEB,
            ),
            (
                "127.0.0.1:4",
                "Go to https://127.0.0.1:4",
                "https://127.0.0.1:4",
                style::icon::WEB,
            ),
            (
                "about:config",
                "Go to about:config",
                "about:config",
                style::icon::WEB,
            ),
        ] {
            let rows = build_suggestion_rows(&settings, text, none(), true);
            assert_eq!(rows.len(), 1, "{text}");
            assert_eq!(rows[0].title, title, "{text}");
            let expected = SuggestionTarget::Url(target.into());
            assert_eq!(rows[0].target, expected, "{text}");
            assert_eq!(rows[0].icon, icon, "{text}");
            assert_eq!(
                rows[0].target,
                SuggestionTarget::Url(settings.address_url(text))
            );
        }
        assert!(build_suggestion_rows(&settings, "  ", none(), true).is_empty());
    }

    #[test]
    fn arrow_selection_wraps_and_clamps_to_existing_rows() {
        assert_eq!(move_selection(0, 3, true), 1);
        assert_eq!(move_selection(2, 3, true), 0);
        assert_eq!(move_selection(0, 3, false), 2);
        assert_eq!(move_selection(2, 3, false), 1);
        assert_eq!(move_selection(9, 3, false), 1);
        assert_eq!(move_selection(0, 0, true), 0);
        assert_eq!(move_selection(0, 1, false), 0);
    }
}
