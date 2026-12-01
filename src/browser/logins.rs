//! The browser chrome's Enpass account picker. Passwords never reach this view.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Browser, style};
use crate::engine::{Command, LoginFillOutcome, TabId};
use crate::enpass::{LoginAccount, LoginList};

const POPUP_WIDTH: f32 = 308.;
const ACCOUNT_ROW_HEIGHT: f32 = 48.;
const ACCOUNT_LIST_HEIGHT: f32 = ACCOUNT_ROW_HEIGHT * 5.5;

pub(super) struct Logins {
    next_query: u64,
    popup: Option<Popup>,
    focus: FocusHandle,
}

struct Popup {
    tab: TabId,
    query: u64,
    content: Content,
}

enum Content {
    Loading,
    Accounts(Vec<LoginAccount>),
    Approving,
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

    pub(super) fn receive_accounts(&mut self, tab: TabId, query: u64, result: LoginList) {
        let Some(popup) = self
            .popup
            .as_mut()
            .filter(|p| p.tab == tab && p.query == query)
        else {
            return;
        };
        popup.content = match result {
            LoginList::Accounts(accounts) if accounts.is_empty() => {
                Content::Message("No saved logins for this site")
            }
            LoginList::Accounts(accounts) => Content::Accounts(accounts),
            LoginList::Locked => Content::Message("Unlock Enpass to see logins"),
            LoginList::Unavailable => Content::Message("Enpass not running"),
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

    pub(super) fn toggle_logins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_logins(cx) {
            return;
        }
        let tab = self.active;
        if self.is_config_tab(tab)
            || !self
                .tabs
                .get(&tab)
                .is_some_and(|state| state.login_eligible)
        {
            return;
        }
        let query = self.logins.next_query;
        self.logins.next_query += 1;
        self.logins.popup = Some(Popup {
            tab,
            query,
            content: Content::Loading,
        });
        self.logins.focus.focus(window, cx);
        self.engine.send(Command::QueryLogins { tab, query });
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
            LoginFillOutcome::NoField => "No visible password field on this page",
            LoginFillOutcome::Unavailable => "Enpass could not fill this login",
        };
        popup.content = Content::Message(message);
    }

    fn select_login(
        &mut self,
        query: u64,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(popup) = self.logins.popup.as_mut().filter(|p| p.query == query) else {
            return;
        };
        if !matches!(popup.content, Content::Accounts(_)) {
            return;
        }
        popup.content = Content::Approving;
        self.logins.focus.focus(window, cx);
        self.engine.send(Command::FillLogin {
            tab: popup.tab,
            query,
            id,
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
        Some(deferred(
            div().absolute().inset_0().child(backdrop).child(
                div()
                    .id("enpass-popup")
                    .track_focus(&self.logins.focus)
                    .absolute()
                    .top(px(style::TOOLBAR_HEIGHT))
                    .right_2()
                    .w(px(POPUP_WIDTH))
                    .max_w_full()
                    .rounded(px(style::ADDRESS_RADIUS))
                    .border_1()
                    .border_color(style::indent_line())
                    .bg(style::frame_bg())
                    .text_color(style::toolbar_fg())
                    .p_1()
                    .shadow_lg()
                    .occlude()
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Enpass logins"),
                    )
                    .child(render_content(popup, cx)),
            ),
        ))
    }
}

fn render_content(popup: &Popup, cx: &mut Context<Browser>) -> AnyElement {
    let message = match &popup.content {
        Content::Loading => "Looking up saved logins…",
        Content::Approving => "Approve fill in Enpass",
        Content::Message(message) => message,
        Content::Accounts(accounts) => {
            return div()
                .id("enpass-accounts")
                .overflow_y_scroll()
                .max_h(px(ACCOUNT_LIST_HEIGHT))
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
        .text_color(rgb(style::ADDRESS_DETAIL_FG))
        .child(message)
        .into_any_element()
}

fn render_account(
    index: usize,
    query: u64,
    account: &LoginAccount,
    cx: &mut Context<Browser>,
) -> Button {
    let id = account.id.clone();
    Button::new(("enpass-account", index))
        .ghost()
        .accessibility_label(format!("{}, {}", account.title, account.username))
        .w_full()
        .h(px(ACCOUNT_ROW_HEIGHT))
        .justify_start()
        .cursor_pointer()
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .items_start()
                .text_left()
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_sm()
                        .text_color(style::toolbar_fg())
                        .child(account.title.clone()),
                )
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(style::ADDRESS_DETAIL_FG))
                        .child(account.username.clone()),
                ),
        )
        .on_click(
            cx.listener(move |this, _, window, cx| {
                this.select_login(query, id.clone(), window, cx)
            }),
        )
}
