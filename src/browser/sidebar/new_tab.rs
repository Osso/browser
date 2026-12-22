//! Sidebar new-tab buttons, their icons, and shortcut actions.

use super::{Browser, icon, icon_svg, new_tab_button, style};
#[cfg(not(feature = "panels"))]
use gpui_kit::component::h_flex;
use gpui_kit::*;

impl Browser {
    #[cfg(not(feature = "panels"))]
    pub(super) fn new_tab_bar_height(&self) -> f32 {
        style::NEW_TAB_BUTTON
    }

    #[cfg(not(feature = "panels"))]
    pub(super) fn render_new_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex().flex_none().child(self.render_plus_button(cx))
    }

    fn render_plus_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let graphic = icon_svg(
            icon::PLUS,
            style::FAVICON,
            self.sidebar_appearance.frame_fg(),
        );
        let button = new_tab_button("new-tab", "New tab", graphic).flex_1();
        #[cfg(feature = "panels")]
        let button = self.bind_plus_menu(button, cx);
        button
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                #[cfg(feature = "panels")]
                this.click_plus_button(event.modifiers(), window, cx);
                #[cfg(not(feature = "panels"))]
                {
                    let _ = event;
                    this.open_new_tab_button(None, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, window, cx| {
                    #[cfg(feature = "panels")]
                    this.new_tab_button_middle(None, window, cx);
                    #[cfg(not(feature = "panels"))]
                    this.open_new_tab_button(None, window, cx);
                }),
            )
    }
}

#[cfg(feature = "panels")]
mod shortcuts;
