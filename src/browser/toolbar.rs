//! Vivaldi-like toolbar: back, forward, reload/stop and the address field
//! with history suggestions.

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
use super::style::{self, scaled_px};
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
    detail: Option<String>,
    target: SuggestionTarget,
}

impl Suggestion {
    /// The title, or the address of a visit that has an empty title.
    fn accessible_name(&self) -> String {
        match &self.detail {
            Some(detail) if self.title.trim().is_empty() => detail.clone(),
            _ => self.title.clone(),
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

/// Rows under the address field. Like Firefox, an autofilled origin comes
/// first, so Enter visits it; the search or "Go to" row follows.
fn build_suggestion_rows(settings: &Settings, text: &str, found: Suggestions) -> Vec<Suggestion> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let target = settings.resolve_address(text);
    let autofill = found
        .autofill
        .filter(|_| matches!(target, AddressTarget::Search { .. }))
        .map(autofill_row);
    let (title, icon, url) = match target {
        AddressTarget::Search { engine, query, url } => (
            format!("{} search: {query}", engine.name),
            style::icon::SEARCH,
            url,
        ),
        AddressTarget::Url(url) => (format!("Go to {url}"), style::icon::WEB, url),
    };
    let first = Suggestion {
        icon,
        title,
        detail: None,
        target: SuggestionTarget::Url(url),
    };
    let history = found.visits.into_iter().map(|visit| Suggestion {
        icon: style::icon::CLOCK,
        title: visit.title,
        detail: Some(visit.url.clone()),
        target: SuggestionTarget::Url(visit.url),
    });
    autofill
        .into_iter()
        .chain(std::iter::once(first))
        .chain(history)
        .collect()
}

fn autofill_row(origin: String) -> Suggestion {
    let (_, host, path) = split_display_url(&origin);
    Suggestion {
        icon: style::icon::WEB,
        title: format!("{}{path}", host.strip_prefix("www.").unwrap_or(host)),
        detail: None,
        target: SuggestionTarget::Url(origin),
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
        let text = self.input.read(cx).value();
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
        build_suggestion_rows(&self.settings(), text, found)
    }

    /// Escape with no suggestions open: back to the page's URL, selected.
    fn revert_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                if panel_command_query(&self.input.read(cx).value()).is_some() {
                    cx.emit(ToolbarEvent::QueryAddressCommands);
                } else {
                    self.refresh_suggestions(cx);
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
            rgb(style::NAV_ENABLED_FG)
        } else {
            rgb(style::NAV_DISABLED_FG)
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
                    .text_color(rgb(style::ADDRESS_DETAIL_FG))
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
        suggestion_row(index, row, selected).on_click(
            cx.listener(move |this, _, window, cx| this.submit_target(target.clone(), window, cx)),
        )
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
            .text_color(rgb(style::SECURITY_ICON_FG))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ToolbarEvent::ToggleLogins)))
    }

    #[cfg(feature = "bookmarks")]
    fn render_bookmark_star(&self, cx: &mut Context<Self>) -> Button {
        let (color, label) = if self.bookmarked {
            (style::accent(), "Edit bookmark")
        } else {
            (rgb(style::SECURITY_ICON_FG), "Bookmark this page")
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

fn suggestion_row(index: usize, row: &Suggestion, selected: bool) -> Stateful<Div> {
    let frame = div()
        .id(("address-suggestion", index))
        .role(Role::ListBoxOption)
        .aria_label(row.accessible_name())
        .aria_selected(selected)
        .flex()
        .items_center()
        .h(scaled_px(style::SUGGESTION_HEIGHT))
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
            .border_color(rgba(0xffffff12))
    } else {
        frame.hover(|s| s.bg(style::hover_overlay()))
    };
    frame
        .child(toolbar_icon(
            row.icon,
            style::SUGGESTION_ICON,
            rgb(style::ADDRESS_DETAIL_FG),
        ))
        .child(div().min_w_0().truncate().child(row.title.clone()))
        .when_some(row.detail.clone(), |s, detail| {
            s.child(dimmed_truncated_text(detail).text_size(scaled_px(12.)))
        })
}

fn dimmed_truncated_text(text: String) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_color(rgb(style::ADDRESS_DETAIL_FG))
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
            .bg(rgb(style::PAGE_TOOLBAR_BG))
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
        move_selection, split_display_url, style,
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

    #[test]
    fn autofilled_origin_comes_before_the_search_row() {
        let found = Suggestions {
            autofill: Some("https://www.globalcomix.com/".into()),
            visits: Vec::new(),
        };
        let rows = build_suggestion_rows(&Settings::default(), "global", found);
        let targets: Vec<_> = rows.iter().map(|row| &row.target).collect();
        assert_eq!(
            targets,
            [
                &SuggestionTarget::Url("https://www.globalcomix.com/".into()),
                &SuggestionTarget::Url("https://search.brave.com/search?q=global".into()),
            ]
        );
        assert_eq!(rows[0].title, "globalcomix.com/");
        let typed_url = Suggestions {
            autofill: Some("https://example.com/".into()),
            visits: Vec::new(),
        };
        let rows = build_suggestion_rows(&Settings::default(), "example.com", typed_url);
        assert_eq!(rows.len(), 1, "a typed URL is not replaced by autofill");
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
        );
        assert_eq!(
            rows,
            vec![
                Suggestion {
                    icon: style::icon::SEARCH,
                    title: "Amazon search: desk lamp".into(),
                    detail: None,
                    target: SuggestionTarget::Url("https://www.amazon.com/s?k=desk%20lamp".into())
                },
                Suggestion {
                    icon: style::icon::CLOCK,
                    title: "Lamp review".into(),
                    detail: Some("https://example.com/review".into()),
                    target: SuggestionTarget::Url("https://example.com/review".into())
                },
                Suggestion {
                    icon: style::icon::CLOCK,
                    title: "Lamp shop".into(),
                    detail: Some("https://example.com/shop".into()),
                    target: SuggestionTarget::Url("https://example.com/shop".into())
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
            let rows = build_suggestion_rows(&settings, text, none());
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
        assert!(build_suggestion_rows(&settings, "  ", none()).is_empty());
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
