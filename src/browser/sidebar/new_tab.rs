//! Drag and alternate actions for the sidebar new-tab buttons.

use gpui_kit::*;

use super::{Browser, DraggedTab, PanelId, TabId, style};
use crate::engine::Command;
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
        button
            .drag_over::<DraggedShortcut>(|button, _, _, _| {
                button.border_1().border_color(style::accent())
            })
            .drag_over::<DraggedTab>(|button, _, _, _| {
                button.border_1().border_color(style::accent())
            })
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
        cx.refresh_windows();
    }

    pub(super) fn apply_new_tab_shortcut(
        &mut self,
        panel: PanelId,
        shortcut: &NewTabButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut tabs = self.selected_tabs();
        if tabs.is_empty() {
            tabs.push(self.active);
        }
        for tab in tabs {
            if self.tree.panel(tab) != Some(panel) || self.is_internal_tab(tab) {
                continue;
            }
            self.apply_shortcut_to_tab(tab, shortcut, window, cx);
        }
    }

    fn apply_shortcut_to_tab(
        &mut self,
        tab: TabId,
        shortcut: &NewTabButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

fn shortcut_destination(source: usize, target: Option<usize>, len: usize) -> Option<usize> {
    if source >= len {
        return None;
    }
    let target = target.unwrap_or(len - 1).min(len - 1);
    (source != target).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_a_shortcut_onto_the_plus_moves_it_to_the_end() {
        assert_eq!(shortcut_destination(0, None, 3), Some(2));
        assert_eq!(shortcut_destination(2, None, 3), None);
        assert_eq!(shortcut_destination(2, Some(0), 3), Some(0));
    }
}
