use gpui_kit::component::h_flex;
#[cfg(feature = "history")]
use gpui_kit::component::v_flex;
use gpui_kit::*;
use gpui_widgets::Metal as _;

use super::plan::footer_launchers;
use super::{Browser, ControlPlacement, NavControl, RECENT, icon, nav_button, scaled_px, style};
use crate::browser::SidebarView;
use crate::browser::controls::sidebar_palette;
#[cfg(feature = "bookmarks")]
use crate::browser::sidebar_search::Destination;

impl Browser {
    #[cfg(feature = "bookmarks")]
    pub(super) fn bind_bookmarks_launcher(
        &self,
        button: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let root = self.panel(self.active_panel).linked_bookmark_folder;
        let button = self.bind_bookmark_nav_hover(button, None, cx);
        self.register_bookmark_panel_drop(button, root, cx)
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, window, cx| {
                    this.convert_middle_clicked_bookmarks(None, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.hidden_panels_open = false;
                    if !this.bookmarks_launcher_active() {
                        this.show_linked_bookmarks(window, cx);
                    }
                    this.open_bookmarks_panel_menu(event.position, window, cx);
                }),
            )
    }

    #[cfg(feature = "bookmarks")]
    pub(super) fn bookmarks_launcher_active(&self) -> bool {
        self.current_destination() == Destination::Bookmarks
            && self.sidebar_search.preview.is_none()
            && self.active_auxiliary_panel().is_none()
    }

    #[cfg(feature = "bookmarks")]
    pub(super) fn select_bookmarks_launcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bookmarks_launcher_active() {
            self.bookmarks_reclick(cx);
        } else {
            self.show_linked_bookmarks(window, cx);
        }
    }
}

impl Browser {
    pub(in crate::browser) fn sidebar_footer_height(&self) -> Pixels {
        if footer_launchers(&self.prefs.borrow()).is_empty() {
            px(0.)
        } else {
            scaled_px(style::NAV_HEIGHT)
        }
    }

    pub(in crate::browser) fn render_bottom_subpanel_bar(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let controls = footer_launchers(&self.prefs.borrow());
        if controls.is_empty() {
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
                .children(
                    controls
                        .into_iter()
                        .map(|control| self.render_footer_control(control, cx)),
                ),
        )
    }

    fn render_footer_control(&self, control: NavControl, cx: &mut Context<Self>) -> Stateful<Div> {
        let (label, icon, active) = match control {
            NavControl::RecentlyClosed => (
                "Recently closed subpanel",
                RECENT,
                self.nav_popups.recent_open && self.nav_popups.recent_bottom,
            ),
            NavControl::History => (
                "History subpanel",
                icon::CLOCK,
                self.nav_popups.history_open && self.sidebar_search.preview.is_none(),
            ),
            _ => {
                return self
                    .render_nav_control(control, ControlPlacement::Footer, cx)
                    .w(scaled_px(style::NAV_HEIGHT));
            }
        };
        nav_button(
            &self.sidebar_appearance,
            label,
            label,
            icon,
            self.sidebar_appearance.toolbar_fg(),
            active,
        )
        .w(scaled_px(style::NAV_HEIGHT))
        .on_click(
            cx.listener(move |this, _, window, cx| {
                this.toggle_bottom_subpanel(control, window, cx)
            }),
        )
    }

    fn toggle_bottom_subpanel(
        &mut self,
        control: NavControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hidden_panels_open = false;
        self.active_auxiliary = None;
        match control {
            NavControl::RecentlyClosed => {
                let open = !self.nav_popups.recent_open || !self.nav_popups.recent_bottom;
                self.show_sidebar_view(SidebarView::Tabs, window, cx);
                self.nav_popups.recent_open = open;
                self.nav_popups.recent_bottom = open;
            }
            NavControl::History => {
                let active = self.nav_popups.history_open && self.sidebar_search.preview.is_none();
                let open = !active;
                let view = if open {
                    SidebarView::History
                } else {
                    SidebarView::Tabs
                };
                self.show_sidebar_view(view, window, cx);
                self.nav_popups.history_open = open;
            }
            _ => unreachable!("only the footer popup controls use this toggle"),
        }
        cx.notify();
    }

    #[cfg(feature = "history")]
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
            .plate(&sidebar_palette(
                &self.sidebar_appearance,
                self.sidebar_appearance.toolbar_bg(),
                cx,
            ))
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
