use gpui_kit::prelude::FluentBuilder as _;
use std::cell::Cell;

use gpui_kit::*;
use gpui_widgets::Metal as _;

use super::Browser;
use crate::browser::controls::sidebar_palette;
use crate::browser::style::{self, scaled_px};

#[derive(Default)]
pub(in crate::browser) struct NavPopups {
    pub(in crate::browser) recent_open: bool,
    pub(in crate::browser) recent_bottom: bool,
    pub(in crate::browser) history_open: bool,
    pub(super) vertical_height: Cell<Pixels>,
    pub(in crate::browser) temporary_panel: Option<Task<()>>,
}

impl Browser {
    pub(in crate::browser) fn close_nav_popups(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.nav_popups.history_open {
            self.show_sidebar_view(crate::browser::SidebarView::Tabs, window, cx);
            return true;
        }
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
                .when(self.nav_popups.recent_bottom, |popup| {
                    popup.bottom(scaled_px(style::NAV_HEIGHT))
                })
                .when(!self.nav_popups.recent_bottom, |popup| {
                    popup.top(scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT))
                })
                .left(scaled_px(style::MARGIN))
                .right(scaled_px(style::MARGIN))
                .max_h(scaled_px(style::NAV_PICKER_MAX_HEIGHT))
                .overflow_y_scroll()
                .rounded(scaled_px(style::RADIUS))
                .plate(&sidebar_palette(
                    &self.sidebar_appearance,
                    self.sidebar_appearance.toolbar_bg(),
                    cx,
                ))
                .occlude()
                .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    let at_bottom = event.position.y
                        >= window.viewport_size().height - scaled_px(style::NAV_HEIGHT);
                    if !this.nav_popups.recent_bottom || !at_bottom {
                        this.nav_popups.recent_open = false;
                        cx.notify();
                    }
                }))
                .child(self.render_recently_closed(cx))
                .into_any_element(),
        )
    }
}
