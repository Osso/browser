//! Sidebar new-tab buttons, their icons, and shortcut actions.

use std::sync::Arc;

use gpui_kit::*;

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;

use super::{
    Browser, DraggedTab, PanelId, TabId, icon, icon_svg, new_tab_button, scaled_px, style,
};
#[cfg(feature = "containers")]
use crate::engine::Command;
use crate::history::visit_host;
use crate::panel_layout::NewTabButton;

#[derive(Clone, Copy)]
struct DraggedShortcut {
    panel: PanelId,
    index: usize,
}

struct ShortcutPreview(SharedString);

impl Render for ShortcutPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .bg(style::nav_active_bg())
            .text_color(style::toolbar_fg())
            .child(self.0.clone())
    }
}

impl Browser {
    pub(super) fn new_tab_bar_height(&self) -> f32 {
        let panel = self.panel(self.active_panel);
        let breaks = panel
            .new_tab_buttons
            .iter()
            .filter(|button| button.is_separator())
            .count();
        let height_after_break = style::NEW_TAB_BUTTON + 2. * style::MARGIN;
        style::NEW_TAB_BUTTON + breaks as f32 * height_after_break
    }

    pub(super) fn render_new_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = self.panel(self.active_panel);
        h_flex()
            .flex_none()
            .flex_wrap()
            .gap(scaled_px(style::MARGIN))
            .child(self.render_plus_button(panel.id, cx))
            .children(panel.new_tab_buttons.iter().cloned().enumerate().scan(
                false,
                |wide, (index, shortcut)| {
                    if shortcut.is_separator() {
                        *wide = true;
                        return Some(div().w_full().h_0().into_any_element());
                    }
                    let button = self.render_new_tab_shortcut(index, shortcut, &panel, cx);
                    Some(
                        button
                            .when(*wide, |button| button.flex_1())
                            .into_any_element(),
                    )
                },
            ))
    }

    fn render_plus_button(&self, panel: PanelId, cx: &mut Context<Self>) -> Stateful<Div> {
        let graphic = icon_svg(
            icon::PLUS,
            style::FAVICON,
            self.sidebar_appearance.frame_fg(),
        );
        new_tab_button("new-tab", graphic)
            .flex_1()
            .map(|button| self.bind_shortcut_drop(button, panel, None, cx))
            .map(|button| self.bind_new_tab_menu(button, panel, cx))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.click_plus_button(event.modifiers(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, window, cx| {
                    this.new_tab_button_middle(None, window, cx);
                }),
            )
    }

    fn click_plus_button(
        &mut self,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "containers")]
        let alt_container = modifiers.alt;
        #[cfg(not(feature = "containers"))]
        let alt_container = false;
        if alt_container {
            let panel = self.active_panel;
            let container = self.panel_default_container(panel).unwrap_or_default();
            let button = NewTabButton {
                url: None,
                container: Some(container),
            };
            self.apply_new_tab_shortcut(panel, &button, window, cx);
        } else if modifiers.control {
            self.open_plus_child(None, window, cx);
        } else {
            self.open_new_tab_button(None, window, cx);
        }
    }

    fn bind_new_tab_menu(
        &self,
        button: Stateful<Div>,
        panel: PanelId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        #[cfg(not(any(feature = "panels", feature = "containers")))]
        {
            let _ = (panel, cx);
            button
        }
        #[cfg(any(feature = "panels", feature = "containers"))]
        button.on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                if !event.modifiers.control && !event.modifiers.shift {
                    this.open_new_tab_menu(panel, event.position, window, cx);
                    cx.stop_propagation();
                }
            }),
        )
    }

    fn render_new_tab_shortcut(
        &self,
        index: usize,
        shortcut: NewTabButton,
        panel: &crate::panel_layout::Panel,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        #[cfg(feature = "containers")]
        let identity = shortcut
            .container
            .as_deref()
            .and_then(|id| self.containers.find(id));
        #[cfg(not(feature = "containers"))]
        let identity: Option<&crate::containers::Container> = None;
        let title = shortcut
            .url
            .as_deref()
            .or_else(|| identity.map(|entry| entry.name.as_str()))
            .unwrap_or("No container");
        let color = identity.map_or(panel.color, |entry| entry.color);
        let icon = identity.map_or_else(
            || panel.icon.asset(),
            |entry| crate::panel_layout::PanelIcon::container_icon(&entry.icon).asset(),
        );
        let title = SharedString::from(title.to_owned());
        let id = panel.id;
        let color = self.sidebar_appearance.marker_color(color);
        let graphic = self.shortcut_graphic(&shortcut, icon, color);
        new_tab_button(("new-tab-shortcut", index), graphic)
            .w(scaled_px(style::NEW_TAB_BUTTON))
            .map(|button| self.bind_shortcut_drag(button, id, index, title.clone(), cx))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx)
            })
            .map(|button| self.bind_new_tab_menu(button, id, cx))
            .map(|button| self.bind_shortcut_clicks(button, id, shortcut, cx))
    }

    pub(in crate::browser) fn remember_shortcut_icon(&mut self, uri: &str, image: Arc<Image>) {
        if let Some(host) = visit_host(uri) {
            self.shortcut_icons.insert(host, image);
        }
    }

    fn shortcut_graphic(
        &self,
        shortcut: &NewTabButton,
        glyph: &'static [u8],
        color: Rgba,
    ) -> AnyElement {
        if shortcut.container.is_none()
            && let Some(host) = shortcut.url.as_deref().and_then(visit_host)
            && let Some(image) = self.shortcut_icons.get(&host)
        {
            return img(image.clone())
                .size(scaled_px(style::FAVICON))
                .into_any_element();
        }
        icon_svg(glyph, style::FAVICON, color).into_any_element()
    }

    fn bind_shortcut_clicks(
        &self,
        button: Stateful<Div>,
        panel: PanelId,
        shortcut: NewTabButton,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let middle = shortcut.clone();
        button
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    let reopen =
                        this.prefs.borrow().str("mouse.newTabMiddleClickAction") == "reopen";
                    if reopen {
                        this.apply_new_tab_shortcut(panel, &middle, window, cx);
                    } else {
                        this.open_panel_shortcut(panel, &middle, true, window, cx);
                    }
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let modifiers = event.modifiers();
                if modifiers.alt {
                    this.apply_new_tab_shortcut(panel, &shortcut, window, cx);
                } else {
                    this.open_panel_shortcut(panel, &shortcut, modifiers.control, window, cx);
                }
            }))
    }

    fn open_panel_shortcut(
        &mut self,
        panel: PanelId,
        shortcut: &NewTabButton,
        child: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let child = child
            && !self.tree.is_pinned(self.active)
            && self.tree.panel(self.active) == Some(panel);
        let placement = if child {
            crate::tabs::Placement::LastChildOf(self.active)
        } else {
            self.new_tab_button_placement()
        };
        let container = match &shortcut.container {
            Some(id) => (!id.is_empty()).then(|| id.clone()),
            None if child => self
                .tabs
                .get(&self.active)
                .and_then(|tab| tab.container.clone()),
            None => self.panel_default_container(panel),
        };
        let Some(id) = self.create_web_tab_in(panel, placement, container, window, cx) else {
            return;
        };
        self.select_tab(id, window, cx);
        self.scroll_to_new_tab(id);
        if let Some(url) = &shortcut.url {
            self.load(url.clone(), window, cx);
        } else {
            self.focus_address(&crate::browser::FocusAddress, window, cx);
        }
    }

    pub(super) fn bind_shortcut_drag(
        &self,
        button: Stateful<Div>,
        panel: PanelId,
        index: usize,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.bind_shortcut_drop(button, panel, Some(index), cx)
            .on_drag(DraggedShortcut { panel, index }, move |_, _, _, cx| {
                cx.new(|_| ShortcutPreview(label.clone()))
            })
    }

    pub(super) fn bind_shortcut_drop(
        &self,
        button: Stateful<Div>,
        panel: PanelId,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accent = self.sidebar_appearance.accent();
        button
            .drag_over::<DraggedShortcut>(move |button, _, _, _| {
                button.border_1().border_color(accent)
            })
            .drag_over::<DraggedTab>(move |button, _, _, _| button.border_1().border_color(accent))
            .on_drop(cx.listener(move |this, dragged: &DraggedShortcut, _, cx| {
                this.move_shortcut(*dragged, panel, index, cx)
            }))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                this.add_shortcut_from_tab(dragged.0, panel, index, cx)
            }))
    }

    fn move_shortcut(
        &self,
        source: DraggedShortcut,
        panel: PanelId,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if source.panel != panel {
            return;
        }
        let mut draft = self.panel(panel).clone();
        let buttons = &mut draft.new_tab_buttons;
        let Some(destination) = shortcut_destination(source.index, index, buttons.len()) else {
            return;
        };
        let button = buttons.remove(source.index);
        buttons.insert(destination, button);
        self.persist_shortcut_change(draft, cx);
    }

    fn add_shortcut_from_tab(
        &self,
        tab: TabId,
        panel: PanelId,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.tabs.get(&tab).filter(|tab| !tab.url.is_empty()) else {
            return;
        };
        if self.is_internal_tab(tab) {
            return;
        }
        let mut draft = self.panel(panel).clone();
        let shortcuts = &mut draft.new_tab_buttons;
        let button = NewTabButton {
            url: Some(state.url.clone()),
            container: state.container.clone(),
        };
        if !shortcuts.contains(&button) {
            shortcuts.insert(
                index.unwrap_or(shortcuts.len()).min(shortcuts.len()),
                button,
            );
            self.persist_shortcut_change(draft, cx);
        }
    }

    fn persist_shortcut_change(&self, draft: crate::panel_layout::Panel, cx: &mut Context<Self>) {
        let mut prefs = self.prefs.borrow_mut();
        let mut layout = prefs.panel_layout().clone();
        layout.update(draft);
        if let Err(error) = prefs.save_panel_layout(layout) {
            log::error!("save new-tab shortcuts: {error}");
            return;
        }
        drop(prefs);
        crate::browser_app::refresh_preferences(cx);
        cx.notify();
    }

    pub(in crate::browser) fn apply_new_tab_shortcut(
        &mut self,
        panel: PanelId,
        shortcut: &NewTabButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut tabs = self.shown_tab_targets();
        tabs.retain(|&tab| self.tree.panel(tab) == Some(panel));
        self.reset_sidebar_selection(cx);
        for tab in self.tree.window_move_ids(&tabs) {
            if !self.is_internal_tab(tab) {
                self.apply_shortcut_to_tab(tab, shortcut, window, cx);
            }
        }
    }

    fn apply_shortcut_to_tab(
        &mut self,
        tab: TabId,
        shortcut: &NewTabButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(feature = "containers"))]
        {
            if let Some(url) = &shortcut.url {
                self.wake_tab(tab, window, cx);
                self.load_tab_url(tab, url, window, cx);
            }
            return;
        }
        #[cfg(feature = "containers")]
        {
            let Some(container) = &shortcut.container else {
                if let Some(url) = &shortcut.url {
                    self.wake_tab(tab, window, cx);
                    self.load_tab_url(tab, url, window, cx);
                }
                return;
            };
            let container = (!container.is_empty()).then(|| container.clone());
            let Some(url) = &shortcut.url else {
                self.reopen_menu_tabs(&[tab], container, window, cx);
                return;
            };
            self.wake_tab(tab, window, cx);
            self.engine.send(Command::LoadInContainer {
                tab,
                container,
                url: url.clone(),
            });
        }
    }
}

fn shortcut_destination(source: usize, target: Option<usize>, len: usize) -> Option<usize> {
    if source >= len {
        return None;
    }
    let target = target.unwrap_or(len - 1).min(len - 1);
    (source != target).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::shortcut_destination;

    #[test]
    fn moving_a_shortcut_onto_the_plus_moves_it_to_the_end() {
        assert_eq!(shortcut_destination(0, None, 3), Some(2));
        assert_eq!(shortcut_destination(2, None, 3), None);
        assert_eq!(shortcut_destination(2, Some(0), 3), Some(0));
    }

    #[test]
    fn shortcut_moves_past_the_end_clamp_and_unknown_sources_are_ignored() {
        assert_eq!(shortcut_destination(0, Some(9), 3), Some(2));
        assert_eq!(shortcut_destination(3, Some(0), 3), None);
        assert_eq!(shortcut_destination(0, None, 0), None);
    }
}
