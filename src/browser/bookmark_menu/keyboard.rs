use std::cell::RefCell;

use gpui_kit::component::Selectable as _;
use gpui_kit::component::button::Button;
use gpui_kit::{Context, ScrollHandle, SharedString, Window};

use super::{Action, BookmarkId, Browser, View, menu_button};
use crate::tabs::Direction;

#[derive(Default)]
pub(super) struct BookmarkMenuKeyboard {
    choices: RefCell<Vec<Action>>,
    selected: Option<usize>,
    pub(super) scroll: ScrollHandle,
}

impl BookmarkMenuKeyboard {
    pub(super) fn register(&self, choices: impl Iterator<Item = Action>) {
        *self.choices.borrow_mut() = choices.collect();
    }

    pub(super) fn button(
        &self,
        id: BookmarkId,
        index: usize,
        label: impl Into<SharedString>,
        action: Action,
        cx: &mut Context<Browser>,
    ) -> Button {
        menu_button(index, label)
            .selected(self.selected == Some(index))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.select_bookmark_menu_item(index, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.apply_bookmark_menu_action(id, action, window, cx);
            }))
    }
}

impl Browser {
    fn select_bookmark_menu_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(popup) = self.bookmarks.popup.as_mut() else {
            return;
        };
        if popup.keyboard.selected != Some(index) {
            popup.keyboard.selected = Some(index);
            cx.notify();
        }
    }

    pub(in crate::browser) fn step_bookmark_menu(
        &mut self,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = self.bookmarks.popup.as_mut() else {
            return false;
        };
        if !matches!(popup.view, View::Menu { .. }) {
            return matches!(popup.view, View::AuxiliaryMenu(_));
        }
        let keyboard = &mut popup.keyboard;
        let count = keyboard.choices.borrow().len();
        keyboard.selected = match keyboard.selected {
            Some(index) => direction.adjacent(index, count, true),
            None => direction.edge(count),
        };
        if let Some(index) = keyboard.selected {
            keyboard.scroll.scroll_to_item(index);
        }
        cx.notify();
        true
    }

    pub(in crate::browser) fn activate_focused_bookmark_menu_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = self.bookmarks.popup.as_ref() else {
            return false;
        };
        let View::Menu { id, .. } = popup.view else {
            return matches!(popup.view, View::AuxiliaryMenu(_));
        };
        let action = popup
            .keyboard
            .selected
            .and_then(|index| popup.keyboard.choices.borrow().get(index).copied());
        if let Some(action) = action {
            self.apply_bookmark_menu_action(id, action, window, cx);
        }
        true
    }

    pub(in crate::browser) fn dismiss_bookmark_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = self.bookmarks.popup.as_ref() else {
            return false;
        };
        let is_menu = matches!(popup.view, View::Menu { .. } | View::AuxiliaryMenu(_));
        is_menu && self.close_bookmark_popup(window, cx)
    }
}
