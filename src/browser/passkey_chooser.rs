//! Trusted provider selection for passkey ceremonies, separate from script responses.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Button, Metal as _, Palette};

use super::{Browser, style};
use crate::engine::TabId;
use crate::enpass::BrowserWindow;
use crate::security_key::{Chooser, Provider};

pub(super) struct Dialog {
    tab: TabId,
    request: Chooser,
    focus: FocusHandle,
}

impl Browser {
    pub(super) fn update_passkey_chooser(
        &mut self,
        tab: TabId,
        request: Option<Chooser>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = request else {
            // Completion also emits None. Retire only a chooser whose receiver was dropped.
            let canceled = self
                .passkey_chooser
                .as_ref()
                .is_some_and(|dialog| dialog.tab == tab && dialog.request.reply.is_canceled());
            if canceled {
                self.dismiss_passkey_chooser(window, cx);
            }
            return;
        };
        // An agent works in a tab that the user does not see. Enpass asks the user itself then.
        let is_seen = tab == self.active && window.is_window_active();
        if self.is_agent_tab(tab) && !is_seen {
            let _ = request.reply.send((Provider::Enpass, None));
            return;
        }
        if request.reply.is_canceled()
            || tab != self.active
            || self.active_web_tab() != Some(tab)
            || self
                .passkey_chooser
                .as_ref()
                .is_some_and(|dialog| !dialog.request.reply.is_canceled())
        {
            return;
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.passkey_chooser = Some(Dialog {
            tab,
            request,
            focus,
        });
        cx.notify();
    }

    pub(super) fn dismiss_passkey_chooser(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.passkey_chooser.take().is_none() {
            return false;
        }
        self.focus_content(window, cx);
        cx.notify();
        true
    }

    pub(super) fn dismiss_passkey_chooser_for(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .passkey_chooser
            .as_ref()
            .is_some_and(|dialog| dialog.tab == tab)
        {
            self.dismiss_passkey_chooser(window, cx);
        }
    }

    pub(super) fn cancel_passkey_chooser_for(&mut self, tab: TabId) -> bool {
        if self
            .passkey_chooser
            .as_ref()
            .is_some_and(|dialog| dialog.tab == tab)
        {
            self.passkey_chooser = None;
            return true;
        }
        false
    }

    fn answer_passkey_chooser(
        &mut self,
        provider: Provider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.passkey_chooser.take() else {
            return;
        };
        let browser_window = BrowserWindow {
            title: self.window_controls.title.clone(),
            // The user has just answered the chooser in this window.
            last_used: true,
        };
        let _ = dialog.request.reply.send((provider, Some(browser_window)));
        self.focus_content(window, cx);
        cx.notify();
    }

    fn passkey_chooser_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        // A key already on its way to the page must not choose a provider.
        // Enter and Space work only after Tab moves the focus to a button.
        let on_button = self
            .passkey_chooser
            .as_ref()
            .is_some_and(|dialog| !dialog.focus.is_focused(window));
        let handled = key == "escape" || (matches!(key, "enter" | "space") && !on_button);
        if !handled {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if key == "escape" && !event.is_held {
            self.dismiss_passkey_chooser(window, cx);
        }
    }

    pub(super) fn render_passkey_chooser(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let dialog = self.passkey_chooser.as_ref()?;
        let heading = if dialog.request.create {
            "Save a passkey"
        } else {
            "Choose a sign-in method"
        };
        let buttons = h_flex()
            .justify_end()
            .gap_2()
            .flex_shrink_0()
            .child(choose_button(
                "passkey-enpass",
                "Enpass",
                Provider::Enpass,
                cx,
            ))
            .child(choose_button(
                "passkey-usb",
                "USB security key",
                Provider::Usb,
                cx,
            ))
            .child(choose_button(
                "passkey-cancel",
                "Cancel",
                Provider::Denied,
                cx,
            ));
        let card = v_flex()
            .id("passkey-chooser")
            .track_focus(&dialog.focus)
            .capture_key_down(cx.listener(Self::passkey_chooser_key))
            .occlude()
            .w(px(440.))
            .max_w_full()
            .max_h(window.viewport_size().height * 0.85)
            .p_4()
            .gap_3()
            .rounded(px(style::RADIUS))
            .plate(&Palette::of(cx))
            .text_color(style::frame_fg())
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_lg()
                    .whitespace_normal()
                    .flex_shrink_0()
                    .child(heading),
            )
            .child(
                div()
                    .whitespace_normal()
                    .flex_shrink_0()
                    .child(dialog.request.origin.clone()),
            )
            .when(!dialog.request.create, |card| {
                card.child(
                    div()
                        .whitespace_normal()
                        .flex_shrink_0()
                        .child(format!("Browser code: {}", crate::enpass::picker_code())),
                )
            })
            .child(buttons);
        Some(deferred(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .bg(rgba(0x00000060))
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .child(card),
        ))
    }
}

fn choose_button(
    id: &'static str,
    label: &'static str,
    provider: Provider,
    cx: &mut Context<Browser>,
) -> Button {
    Button::new(id)
        .label(label)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.answer_passkey_chooser(provider, window, cx);
        }))
}
