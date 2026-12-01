use std::cell::RefCell;

use gpui_kit::component::Selectable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::layout::{MenuRow, bookmark_menu_divider};
use super::{
    Action, BookmarkId, Browser, POPUP_MAX_HEIGHT, PanelId, View, auxiliary, menu_button, scaled_px,
};
use crate::tabs::Direction;

#[derive(Clone)]
pub(super) enum Choice {
    Bookmark(BookmarkId, Action),
    Auxiliary(Option<PanelId>, auxiliary::Action),
}

impl Choice {
    fn activate(
        self,
        browser: &mut Browser,
        alt: bool,
        window: &mut Window,
        cx: &mut Context<Browser>,
    ) {
        match self {
            Self::Bookmark(id, action) => {
                let alt_create = matches!(action, Action::OpenInNewPanel) && alt;
                let action = if alt_create {
                    Action::OpenAsTabsPanelDirectly
                } else {
                    action
                };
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
    choices: RefCell<Vec<(usize, Choice)>>,
    selected: Option<usize>,
    scroll: ScrollHandle,
}

impl BookmarkMenuKeyboard {
    pub(super) fn render_rows(
        &self,
        id: &'static str,
        rows: impl IntoIterator<Item = MenuRow<Choice>>,
        cx: &mut Context<Browser>,
    ) -> AnyElement {
        let rows: Vec<_> = rows.into_iter().collect();
        self.register_rows(&rows);
        let mut action_index = 0;
        let elements = rows.into_iter().map(|row| match row {
            MenuRow::Divider => bookmark_menu_divider(),
            MenuRow::Item(label, choice) => {
                let button = self.button(action_index, label, choice, cx);
                action_index += 1;
                button.into_any_element()
            }
        });
        v_flex()
            .id(id)
            .max_h(scaled_px(POPUP_MAX_HEIGHT - 10.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(elements)
            .into_any_element()
    }

    fn register_rows(&self, rows: &[MenuRow<Choice>]) {
        *self.choices.borrow_mut() = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| match row {
                MenuRow::Item(_, choice) => Some((index, choice.clone())),
                MenuRow::Divider => None,
            })
            .collect();
    }

    fn button(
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
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                choice
                    .clone()
                    .activate(this, event.modifiers().alt, window, cx);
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
            let row = keyboard.choices.borrow()[index].0;
            keyboard.scroll.scroll_to_item(row);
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
        let action = popup.keyboard.selected.and_then(|index| {
            popup
                .keyboard
                .choices
                .borrow()
                .get(index)
                .map(|(_, choice)| choice.clone())
        });
        if let Some(choice) = action {
            choice.activate(self, false, window, cx);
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
        matches!(self, Self::Menu { .. } | Self::AuxiliaryMenu(..))
    }
}
