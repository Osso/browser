//! The browser chrome's Enpass account picker. Passwords never reach this view.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Button, Metal as _, Palette};

use super::Browser;
use super::style::{self, scaled_px};
use crate::engine::{Command, InlineLogin, LoginFillOutcome, TabId};
use crate::enpass::{LoginAccount, LoginList};

const POPUP_WIDTH: f32 = 308.;
const POPUP_RADIUS: f32 = 9.;
const ACCOUNT_ROW_HEIGHT: f32 = 48.;
const ACCOUNT_ROW_PADDING: f32 = 7.;
const ACCOUNT_LIST_HEIGHT: f32 = ACCOUNT_ROW_HEIGHT * 5.5;

pub(super) struct Logins {
    next_query: u64,
    popup: Option<Popup>,
    focus: FocusHandle,
}

struct Popup {
    tab: TabId,
    query: u64,
    inline: Option<InlineLogin>,
    field_bounds: Option<Bounds<Pixels>>,
    content: Content,
}

/// Constructed only by the native account row selection handler.
/// The engine resolves the account from its own list, not client-supplied metadata.
pub struct NativeLoginSelection {
    account_id: String,
}

impl NativeLoginSelection {
    pub(crate) fn account_id(&self) -> &str {
        &self.account_id
    }
}

impl std::fmt::Debug for NativeLoginSelection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NativeLoginSelection(<redacted>)")
    }
}

enum Content {
    Loading,
    Accounts(Vec<LoginAccount>),
    Filling,
    Locked,
    Message(&'static str),
}

impl Logins {
    pub(super) fn new(cx: &mut Context<Browser>) -> Self {
        Self {
            next_query: 0,
            popup: None,
            focus: cx.focus_handle(),
        }
    }

    /// Tells if the picker opened from a field of the page.
    pub(super) fn is_inline(&self) -> bool {
        self.popup
            .as_ref()
            .is_some_and(|popup| popup.inline.is_some())
    }

    pub(super) fn receive_accounts(&mut self, tab: TabId, query: u64, result: LoginList) {
        if let Some(popup) = self.popup.as_mut() {
            popup.receive_accounts(tab, query, result);
        }
    }

    /// Gives an open locked picker a new query for the same tab and inline
    /// target; the caller sends it. A reply to the earlier query is then dropped.
    fn requery_locked(&mut self) -> Option<Command> {
        let command = self.popup.as_mut()?.requery_locked(self.next_query)?;
        self.next_query += 1;
        Some(command)
    }
}

impl Popup {
    fn requery_locked(&mut self, query: u64) -> Option<Command> {
        if !matches!(self.content, Content::Locked) {
            return None;
        }
        self.query = query;
        self.content = Content::Loading;
        Some(Command::QueryLogins {
            tab: self.tab,
            query,
            inline: self.inline.clone(),
        })
    }

    fn offers_passkey(&self) -> bool {
        self.inline
            .as_ref()
            .is_some_and(InlineLogin::offers_passkey)
    }

    fn address_picker(&self) -> bool {
        self.inline
            .as_ref()
            .is_some_and(|target| target.address_request.is_some())
    }

    fn code_picker(&self) -> bool {
        self.inline
            .as_ref()
            .is_some_and(|field| field.one_time_code)
    }

    fn password_picker(&self) -> bool {
        !self
            .inline
            .as_ref()
            .is_some_and(|target| target.username_only)
    }

    fn window_field_bounds(&self, page_origin: Point<Pixels>) -> Option<Bounds<Pixels>> {
        self.field_bounds.map(|bounds| bounds + page_origin)
    }

    /// Shows `result` only when it answers this popup's own query; a reply to
    /// an earlier query or another tab is dropped.
    fn receive_accounts(&mut self, tab: TabId, query: u64, result: LoginList) {
        if self.tab != tab || self.query != query {
            return;
        }
        self.content = match result {
            LoginList::Accounts(accounts) if accounts.is_empty() && self.code_picker() => {
                Content::Message("No saved one-time codes for this site")
            }
            LoginList::Accounts(accounts) if accounts.is_empty() => {
                Content::Message("No saved logins for this site")
            }
            LoginList::Accounts(accounts) => Content::Accounts(accounts),
            LoginList::Locked => Content::Locked,
            LoginList::CannotConnect => Content::Message("Cannot connect to Enpass"),
            LoginList::LoadFailed => Content::Message("Cannot load Enpass logins"),
        };
    }
}

impl Browser {
    pub(super) fn update_login_eligibility(
        &mut self,
        tab: TabId,
        eligible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_tab(tab, |state| state.login_eligible = eligible);
        if self
            .logins
            .popup
            .as_ref()
            .is_some_and(|popup| popup.tab == tab)
            && self.close_logins(cx)
        {
            self.focus_content(window, cx);
        }
        self.sync_toolbar(tab, window, cx);
    }

    /// Enpass is usually unlocked in its own window, so returning to this
    /// window repeats the non-interactive account lookup of a locked picker.
    pub(super) fn refresh_locked_logins(&mut self, cx: &mut Context<Self>) {
        if let Some(query) = self.logins.requery_locked() {
            self.engine.send(query);
            cx.notify();
        }
    }

    pub(super) fn toggle_logins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_logins(cx) {
            return;
        }
        self.open_logins(self.active, None, window, cx);
    }

    pub(super) fn open_logins(
        &mut self,
        tab: TabId,
        inline: Option<(InlineLogin, Bounds<Pixels>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.logins.popup.is_some()
            || tab != self.active
            || self.is_internal_tab(tab)
            || !self
                .tabs
                .get(&tab)
                .is_some_and(|state| state.login_eligible)
        {
            return;
        }
        let query = self.logins.next_query;
        self.logins.next_query += 1;
        let (inline, field_bounds) = inline.unzip();
        self.logins.popup = Some(Popup {
            tab,
            query,
            field_bounds,
            inline: inline.clone(),
            content: Content::Loading,
        });
        self.logins.focus.focus(window, cx);
        self.engine
            .send(Command::QueryLogins { tab, query, inline });
        cx.notify();
    }

    pub(super) fn close_logins(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Popup { tab, query, .. }) = self.logins.popup.take() else {
            return false;
        };
        self.engine.send(Command::CancelLogins { tab, query });
        cx.notify();
        true
    }

    pub(super) fn finish_login_fill(
        &mut self,
        tab: TabId,
        query: u64,
        outcome: LoginFillOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(popup) = self
            .logins
            .popup
            .as_mut()
            .filter(|p| p.tab == tab && p.query == query)
        else {
            return;
        };
        let message = match outcome {
            LoginFillOutcome::Filled => {
                self.close_logins(cx);
                self.focus_content(window, cx);
                return;
            }
            LoginFillOutcome::Denied => "Enpass did not approve the fill",
            LoginFillOutcome::NoAddress => "No saved identity address in Enpass",
            LoginFillOutcome::NoField if popup.address_picker() => {
                "No address fields could be filled"
            }
            LoginFillOutcome::Unavailable if popup.address_picker() => {
                "Enpass could not fill this address"
            }
            LoginFillOutcome::NoField => "No visible login field is available to fill",
            LoginFillOutcome::Unavailable => "Enpass could not fill this login",
        };
        popup.content = Content::Message(message);
    }

    fn select_login(
        &mut self,
        query: u64,
        account_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(popup) = self.logins.popup.as_mut().filter(|p| p.query == query) else {
            return;
        };
        if !matches!(popup.content, Content::Accounts(_)) {
            return;
        }
        popup.content = Content::Filling;
        self.logins.focus.focus(window, cx);
        self.engine.send(Command::FillLogin {
            tab: popup.tab,
            query,
            selection: NativeLoginSelection { account_id },
        });
        cx.notify();
    }

    pub(super) fn render_logins(&self, cx: &mut Context<Self>) -> Option<Deferred> {
        let popup = self.logins.popup.as_ref()?;
        // Deferred draws sit above the native WebKit surface, including their input regions.
        let backdrop = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                this.close_logins(cx);
                this.focus_content(window, cx);
            }));
        let panel = div()
            .id("enpass-popup")
            .track_focus(&self.logins.focus)
            .w(scaled_px(POPUP_WIDTH))
            .max_w_full()
            .rounded(scaled_px(POPUP_RADIUS))
            .plate(&Palette::of(cx))
            .text_color(style::toolbar_fg())
            .p_1()
            .occlude()
            .child(render_header(popup))
            .when(
                popup.offers_passkey() && !matches!(popup.content, Content::Filling),
                |panel| panel.child(render_passkey(popup.query, cx)),
            )
            .child(render_content(popup, cx));
        let overlay = div().absolute().inset_0().child(backdrop);
        let page_origin = self.page.read(cx).window_position(0, 0);
        Some(deferred(match popup.window_field_bounds(page_origin) {
            Some(field_bounds) => overlay.child(
                anchored()
                    .anchor(Anchor::TopRight)
                    .attach(field_bounds, Anchor::BottomRight)
                    .child(panel),
            ),
            None => overlay.child(
                panel
                    .absolute()
                    .top(scaled_px(style::TOOLBAR_HEIGHT))
                    .right_2(),
            ),
        }))
    }
}

fn render_header(popup: &Popup) -> Div {
    let title = div()
        .flex()
        .justify_between()
        .items_center()
        .px_2()
        .py_1()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .child(if popup.address_picker() {
            "Enpass address"
        } else if popup.code_picker() {
            "Enpass one-time codes"
        } else {
            "Enpass logins"
        });
    if popup.password_picker() {
        title.child(format!("Browser code: {}", crate::enpass::picker_code()))
    } else {
        title
    }
}

fn render_content(popup: &Popup, cx: &mut Context<Browser>) -> AnyElement {
    let message = match &popup.content {
        Content::Loading if popup.address_picker() => "Waiting for Enpass…",
        Content::Loading => "Looking up saved logins…",
        Content::Filling if popup.code_picker() => "Filling one-time code…",
        Content::Filling => "Filling login…",
        Content::Locked => "Unlock Enpass to see logins",
        Content::Message(message) => message,
        Content::Accounts(accounts) => {
            return div()
                .id("enpass-accounts")
                .overflow_y_scroll()
                .max_h(scaled_px(ACCOUNT_LIST_HEIGHT))
                .children(
                    accounts
                        .iter()
                        .enumerate()
                        .map(|(index, account)| render_account(index, popup.query, account, cx)),
                )
                .into_any_element();
        }
    };
    div()
        .px_2()
        .py_2()
        .text_sm()
        .text_color(style::address_detail_fg())
        .child(message)
        .into_any_element()
}

fn render_passkey(query: u64, cx: &mut Context<Browser>) -> Button {
    Button::new("enpass-passkey")
        .ghost()
        .accessibility_label("Use a passkey")
        .w_full()
        .h(scaled_px(ACCOUNT_ROW_HEIGHT))
        .cursor_pointer()
        .child("Use a passkey")
        .on_click(cx.listener(move |this, _, window, cx| {
            let Some(popup) = this
                .logins
                .popup
                .as_ref()
                .filter(|p| p.query == query && p.offers_passkey())
            else {
                return;
            };
            this.engine.send(Command::UsePasskey {
                tab: popup.tab,
                query,
            });
            this.close_logins(cx);
            this.focus_content(window, cx);
        }))
}

fn render_account(
    index: usize,
    query: u64,
    account: &LoginAccount,
    cx: &mut Context<Browser>,
) -> Button {
    let selected = account.id.clone();
    Button::new(("enpass-account", index))
        .ghost()
        .accessibility_label(account_label(account))
        .w_full()
        .h(scaled_px(ACCOUNT_ROW_HEIGHT))
        .px(scaled_px(ACCOUNT_ROW_PADDING))
        .cursor_pointer()
        .child(render_account_text(account))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.select_login(query, selected.clone(), window, cx)
        }))
}

fn account_label(account: &LoginAccount) -> String {
    let suffix = if account.has_password {
        ""
    } else {
        ", no password"
    };
    format!("{}, {}{suffix}", account.title, account.username)
}

fn render_account_text(account: &LoginAccount) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .text_left()
        .child(
            div()
                .truncate()
                .text_sm()
                .text_color(style::toolbar_fg())
                .child(account.title.clone()),
        )
        .child(
            div()
                .flex()
                .gap(scaled_px(8.))
                .text_xs()
                .text_color(style::address_detail_fg())
                .child(div().min_w_0().truncate().child(account.username.clone()))
                .when(!account.has_password, |row| {
                    row.child(div().flex_shrink_0().child("No password"))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::{Content, Popup};
    use crate::engine::Command;
    use crate::enpass::{LoginAccount, LoginList};
    use gpui_kit::{Bounds, point, px};

    fn popup() -> Popup {
        Popup {
            tab: 7,
            query: 3,
            inline: None,
            field_bounds: None,
            content: Content::Loading,
        }
    }

    fn message(popup: &Popup) -> Option<&'static str> {
        match popup.content {
            Content::Message(text) => Some(text),
            Content::Locked => Some("Unlock Enpass to see logins"),
            _ => None,
        }
    }

    fn account() -> LoginAccount {
        LoginAccount {
            id: "a1".into(),
            title: "Example".into(),
            username: "user".into(),
            has_password: true,
            has_code: false,
        }
    }

    #[test]
    fn only_a_locked_picker_queries_again_and_shows_only_the_new_reply() {
        let mut shown = popup();
        assert!(shown.requery_locked(4).is_none(), "loading picker");

        shown.receive_accounts(7, 3, LoginList::Locked);
        let Some(Command::QueryLogins {
            tab: 7,
            query: 4,
            inline: None,
        }) = shown.requery_locked(4)
        else {
            panic!("locked picker must query again for its own tab");
        };
        assert!(shown.requery_locked(5).is_none(), "lookup in progress");

        shown.receive_accounts(7, 3, LoginList::Locked);
        shown.receive_accounts(7, 4, LoginList::Accounts(vec![account()]));
        assert!(matches!(&shown.content, Content::Accounts(list) if list.len() == 1));
        assert!(shown.requery_locked(5).is_none(), "accounts listed");
    }

    #[test]
    fn inline_login_bounds_follow_the_page_origin_only_for_field_clicks() {
        let mut shown = popup();
        let origin = point(px(220.), px(48.));
        assert_eq!(shown.window_field_bounds(origin), None);
        shown.field_bounds = Some(Bounds::from_corners(
            point(px(60.75), px(162.)),
            point(px(360.75), px(210.)),
        ));
        shown.receive_accounts(7, 3, LoginList::Locked);
        let field = shown.window_field_bounds(origin).unwrap();
        assert_eq!(field.top_right(), point(px(580.75), px(210.)));
        assert_eq!(field.bottom_right(), point(px(580.75), px(258.)));
    }

    #[test]
    fn login_popup_shows_only_replies_to_its_own_tab_and_query() {
        let mut shown = popup();
        shown.receive_accounts(7, 2, LoginList::Accounts(vec![account()]));
        shown.receive_accounts(8, 3, LoginList::Accounts(vec![account()]));
        assert!(matches!(shown.content, Content::Loading));
        shown.receive_accounts(7, 3, LoginList::Accounts(vec![account()]));
        assert!(matches!(&shown.content, Content::Accounts(list) if list.len() == 1));

        let reply = |result| {
            let mut shown = popup();
            shown.receive_accounts(7, 3, result);
            message(&shown)
        };
        assert_eq!(
            reply(LoginList::Accounts(Vec::new())),
            Some("No saved logins for this site")
        );
        assert_eq!(
            reply(LoginList::Locked),
            Some("Unlock Enpass to see logins")
        );
        assert_eq!(
            reply(LoginList::CannotConnect),
            Some("Cannot connect to Enpass")
        );
        assert_eq!(
            reply(LoginList::LoadFailed),
            Some("Cannot load Enpass logins")
        );
    }
}
