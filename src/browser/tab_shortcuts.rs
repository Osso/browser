//! Firefox-style tab navigation, dispatched at the browser root even over WebKit.

use gpui_kit::*;

use super::Browser;
use crate::tabs::TabNavigation;

actions!(browser, [CloseActiveTab, UndoCloseTab]);

#[derive(Action, Clone, Debug, PartialEq)]
#[action(namespace = browser, no_json)]
pub(super) struct NavigateTab(pub TabNavigation);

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
