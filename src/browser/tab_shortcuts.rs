//! Firefox-style tab navigation, dispatched at the browser root even over WebKit.

use gpui_kit::*;

use super::Browser;
use crate::tabs::TabNavigation;

actions!(browser, [CloseActiveTab, UndoCloseTab]);

#[derive(Action, Clone, Debug, PartialEq)]
#[action(namespace = browser, no_json)]
struct NavigateTab(TabNavigation);

pub(super) fn bind_keys(cx: &mut App) {
    use TabNavigation::{Last, Next, Number, Previous};
    cx.bind_keys([
        KeyBinding::new("ctrl-w", CloseActiveTab, None),
        KeyBinding::new("ctrl-shift-t", UndoCloseTab, None),
        KeyBinding::new("ctrl-tab", NavigateTab(Next), None),
        KeyBinding::new("ctrl-shift-tab", NavigateTab(Previous), None),
        KeyBinding::new("ctrl-pagedown", NavigateTab(Next), None),
        KeyBinding::new("ctrl-pageup", NavigateTab(Previous), None),
        KeyBinding::new("ctrl-9", NavigateTab(Last), None),
    ]);
    let numbered = [
        "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
    ];
    cx.bind_keys(
        numbered
            .into_iter()
            .enumerate()
            .map(|(index, key)| KeyBinding::new(key, NavigateTab(Number(index + 1)), None)),
    );
}

pub(super) fn register(root: Stateful<Div>, cx: &mut Context<Browser>) -> Stateful<Div> {
    root.on_action(cx.listener(|this, _: &CloseActiveTab, window, cx| {
        this.close_tab(this.active, window, cx);
    }))
    .on_action(cx.listener(|this, _: &UndoCloseTab, window, cx| this.undo_close(window, cx)))
    .on_action(cx.listener(|this, action: &NavigateTab, window, cx| {
        this.navigate_visible_tabs(action.0, window, cx);
    }))
}

impl Browser {
    fn navigate_visible_tabs(
        &mut self,
        navigation: TabNavigation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pins = self.pinned_ids_in_sidebar(self.active_panel);
        if let Some(id) = self
            .tree
            .navigate(self.active_panel, self.active, navigation, pins)
        {
            self.selection.clear();
            self.select_tab(id, window, cx);
        }
    }
}
