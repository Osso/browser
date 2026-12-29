use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Button, Metal as _, Palette};

use super::{Browser, style};
use crate::browser::controls::well;
use crate::engine::{
    TabId,
    script_dialog::{Kind, Request},
};

pub(super) struct Dialog {
    request: Request,
    focus: FocusHandle,
    input: Option<Entity<InputState>>,
}

impl Browser {
    pub(super) fn update_script_dialog(
        &mut self,
        tab: TabId,
        request: Option<Request>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab != self.active {
            return;
        }
        let Some(request) = request else {
            self.finish_script_dialog(false, window, cx);
            return;
        };
        if request.reply.is_canceled()
            || self.active_web_tab() != Some(tab)
            || self.script_dialog.is_some()
        {
            return;
        }
        let focus = cx.focus_handle();
        let input = if let Kind::Prompt(default) = &request.kind {
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |input, cx| {
                input.set_value(default.clone(), window, cx);
                input.focus(window, cx);
                input.select_all(window, cx);
            });
            Some(input)
        } else {
            focus.focus(window, cx);
            None
        };
        self.script_dialog = Some(Dialog {
            request,
            focus,
            input,
        });
    }

    pub(super) fn finish_script_dialog(
        &mut self,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.script_dialog.take() else {
            return;
        };
        if accept {
            let text = dialog
                .input
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_default();
            // Navigation can retire the receiver before the last click reaches the UI.
            let _ = dialog.request.reply.send(text);
        }
        self.focus_content(window, cx);
        cx.notify();
    }

    fn dialog_button_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.script_dialog.as_ref().is_some_and(|dialog| {
            let input = dialog.input.as_ref().map(|input| input.focus_handle(cx));
            !dialog.focus.is_focused(window) && !input.is_some_and(|input| input.is_focused(window))
        })
    }

    fn script_dialog_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let accept = match event.keystroke.key.as_str() {
            // A button that has the focus handles Enter itself.
            "enter" if !self.dialog_button_has_focus(window, cx) => true,
            "escape" => false,
            _ => return,
        };
        window.prevent_default();
        cx.stop_propagation();
        if !event.is_held {
            self.finish_script_dialog(accept, window, cx);
        }
    }

    pub(super) fn render_script_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let dialog = self.script_dialog.as_ref()?;
        let buttons = h_flex()
            .justify_end()
            .gap_2()
            .flex_shrink_0()
            .when(dialog.request.kind != Kind::Alert, |row| {
                row.child(
                    Button::new("script-cancel")
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish_script_dialog(false, window, cx);
                        })),
                )
            })
            .child(
                Button::new("script-ok")
                    .primary()
                    .label("OK")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.finish_script_dialog(true, window, cx);
                    })),
            );
        let card = v_flex()
            .id("script-dialog")
            .track_focus(&dialog.focus)
            .capture_key_down(cx.listener(Self::script_dialog_key))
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
                    .child(format!("Tab: {}", dialog.request.origin)),
            )
            .child(
                div()
                    .id("script-message")
                    .overflow_y_scroll()
                    .whitespace_normal()
                    .child(dialog.request.message.clone()),
            )
            .when_some(dialog.input.as_ref(), |card, input| {
                card.child(well(Input::new(input), input, cx))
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
