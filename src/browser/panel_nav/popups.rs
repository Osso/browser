use gpui_kit::*;

use super::Browser;
use crate::browser::style::{self, scaled_px};

#[derive(Default)]
pub(in crate::browser) struct NavPopups {
    pub(in crate::browser) recent_open: bool,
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
        Some(
            div()
                .id("nav-recently-closed")
                .absolute()
                .top(scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT))
                .left(scaled_px(style::MARGIN))
                .right(scaled_px(style::MARGIN))
                .max_h(scaled_px(style::NAV_PICKER_MAX_HEIGHT))
                .overflow_y_scroll()
                .rounded(scaled_px(style::RADIUS))
                .shadow_lg()
                .bg(self.sidebar_appearance.toolbar_bg())
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.nav_popups.recent_open = false;
                    cx.notify();
                }))
                .child(self.render_recently_closed(cx))
                .into_any_element(),
        )
    }
}
