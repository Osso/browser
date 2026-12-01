use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Browser;
use crate::browser::style::{self, scaled_px};

#[derive(Default)]
pub(in crate::browser) struct NavPopups {
    pub(super) recent_open: bool,
}

impl Browser {
    pub(in crate::browser) fn close_nav_popups(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !std::mem::take(&mut self.nav_popups.recent_open) {
            return false;
        }
        self.focus_content(window, cx);
        cx.notify();
        true
    }

    pub(in crate::browser) fn render_recent_nav_popup(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.nav_popups.recent_open {
            return None;
        }
        let entries: Vec<_> = self.closed_tabs.entries().collect();
        Some(
            v_flex()
                .id("nav-recently-closed")
                .absolute()
                .top(scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT))
                .left(scaled_px(style::MARGIN))
                .right(scaled_px(style::MARGIN))
                .max_h(scaled_px(style::NAV_PICKER_MAX_HEIGHT))
                .overflow_y_scroll()
                .p_2()
                .rounded(scaled_px(style::RADIUS))
                .shadow_lg()
                .bg(self.sidebar_appearance.toolbar_bg())
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.nav_popups.recent_open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Recently closed"),
                )
                .when(entries.is_empty(), |list| list.child("No closed tabs"))
                .children(entries.into_iter().rev().map(|(id, closed)| {
                    let label = if closed.url.is_empty() {
                        "New Tab"
                    } else {
                        &closed.url
                    };
                    result_button(("nav-closed-tab", id as usize), label.to_owned()).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.nav_popups.recent_open = false;
                            this.restore_closed_tabs(&[id], window, cx);
                            cx.notify();
                        }),
                    )
                }))
                .into_any_element(),
        )
    }
}

fn result_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .truncate()
        .rounded(scaled_px(style::RADIUS))
        .cursor_pointer()
        .hover(|button| button.bg(style::hover_overlay()))
        .child(label.into())
}
