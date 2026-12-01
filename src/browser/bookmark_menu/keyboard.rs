use std::cell::RefCell;

use gpui_kit::component::Selectable as _;
use gpui_kit::component::button::Button;
use gpui_kit::{Context, ScrollHandle, SharedString, Window};

use super::{Action, BookmarkId, Browser, PanelId, View, auxiliary, menu_button};
use crate::tabs::Direction;

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Bookmark(BookmarkId, Action),
    Auxiliary(Option<PanelId>, auxiliary::Action),
}

impl Choice {
    fn activate(self, browser: &mut Browser, window: &mut Window, cx: &mut Context<Browser>) {
        match self {
            Self::Bookmark(id, action) => {
                browser.apply_bookmark_menu_action(id, action, window, cx)
            }
            Self::Auxiliary(id, action) => {
                browser.run_auxiliary_bookmark_menu(id, action, window, cx)
            }
        }
    }
}

#[derive(Default)]
pub(super) struct BookmarkMenuKeyboard {
    choices: RefCell<Vec<Choice>>,
    selected: Option<usize>,
    pub(super) scroll: ScrollHandle,
}

impl BookmarkMenuKeyboard {
    pub(super) fn register(&self, choices: impl Iterator<Item = Choice>) {
        *self.choices.borrow_mut() = choices.collect();
    }

    pub(super) fn button(
        &self,
        index: usize,
        label: impl Into<SharedString>,
        choice: Choice,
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
                choice.activate(this, window, cx);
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
        if !popup.view.is_context_menu() {
            return false;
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
        if !popup.view.is_context_menu() {
            return false;
        }
        let action = popup
            .keyboard
            .selected
            .and_then(|index| popup.keyboard.choices.borrow().get(index).copied());
        if let Some(choice) = action {
            choice.activate(self, window, cx);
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
        popup.view.is_context_menu() && self.close_bookmark_popup(window, cx)
    }
}

impl View {
    fn is_context_menu(&self) -> bool {
        matches!(self, Self::Menu { .. } | Self::AuxiliaryMenu(_))
    }
}
