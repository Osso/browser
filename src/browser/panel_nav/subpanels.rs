use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::{Browser, RECENT, icon, nav_button, scaled_px, style};
use crate::browser::SidebarView;

#[derive(Clone, Copy)]
enum Tool {
    RecentlyClosed,
    History,
}

impl Browser {
    pub(in crate::browser) fn render_bottom_subpanel_bar(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let tabs = self.sidebar_view == SidebarView::Tabs;
        if !tabs && !self.nav_popups.history_open {
            return None;
        }
        let prefs = self.prefs.borrow();
        let recent = prefs.bool("sidebar.subpanel_recently_closed");
        let history = prefs.bool("sidebar.subpanel_history");
        if !recent && !history {
            return None;
        }
        Some(
            h_flex()
                .flex_none()
                .h(scaled_px(style::NAV_HEIGHT))
                .px_1()
                .gap_1()
                .border_t_1()
                .border_color(self.sidebar_appearance.indent_line())
                .children(recent.then(|| self.render_bottom_tool(Tool::RecentlyClosed, cx)))
                .children(history.then(|| self.render_bottom_tool(Tool::History, cx))),
        )
    }

    fn render_bottom_tool(&self, tool: Tool, cx: &mut Context<Self>) -> Stateful<Div> {
        let (label, icon, active) = match tool {
            Tool::RecentlyClosed => (
                "Recently closed subpanel",
                RECENT,
                self.nav_popups.recent_open && self.nav_popups.recent_bottom,
            ),
            Tool::History => (
                "History subpanel",
                icon::CLOCK,
                self.nav_popups.history_open,
            ),
        };
        nav_button(
            &self.sidebar_appearance,
            label,
            icon,
            self.sidebar_appearance.toolbar_fg(),
            active,
        )
        .w(scaled_px(style::NAV_HEIGHT))
        .on_click(
            cx.listener(move |this, _, window, cx| this.toggle_bottom_subpanel(tool, window, cx)),
        )
    }

    fn toggle_bottom_subpanel(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        match tool {
            Tool::RecentlyClosed => {
                let open = !self.nav_popups.recent_open || !self.nav_popups.recent_bottom;
                self.show_sidebar_view(SidebarView::Tabs, window, cx);
                self.nav_popups.recent_open = open;
                self.nav_popups.recent_bottom = open;
            }
            Tool::History => {
                let open = !self.nav_popups.history_open;
                let view = if open {
                    SidebarView::History
                } else {
                    SidebarView::Tabs
                };
                self.active_auxiliary = None;
                self.show_sidebar_view(view, window, cx);
                self.nav_popups.history_open = open;
            }
        }
        cx.notify();
    }

    pub(in crate::browser) fn render_history_subpanel(
        &self,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        v_flex()
            .id("history-subpanel")
            .absolute()
            .left_0()
            .right_0()
            .bottom(scaled_px(style::NAV_HEIGHT))
            .h(relative(0.72))
            .min_h_0()
            .bg(self.sidebar_appearance.toolbar_bg())
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                let bottom_bar_top = window.viewport_size().height - scaled_px(style::NAV_HEIGHT);
                if event.position.y < bottom_bar_top {
                    this.show_sidebar_view(SidebarView::Tabs, window, cx);
                }
            }))
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .font_weight(FontWeight::BOLD)
                    .child("History"),
            )
            .child(self.history_panel.clone())
    }
}
