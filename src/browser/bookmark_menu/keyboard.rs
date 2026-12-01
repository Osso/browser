use std::cell::RefCell;

use gpui_kit::base::Disableable as _;
use gpui_kit::component::Selectable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::{MenuItem, MenuRow, bookmark_menu_divider};
use super::{
    Action, BookmarkId, Browser, MENU_ROW_HEIGHT, POPUP_MAX_HEIGHT, PanelId, View, auxiliary,
    scaled_px, style,
};
use crate::browser::sidebar::icon_svg;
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
                browser.run_auxiliary_bookmark_menu(id, action.for_click(alt), window, cx)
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
        show_icons: bool,
        cx: &mut Context<Browser>,
    ) -> AnyElement {
        let rows: Vec<_> = rows.into_iter().collect();
        self.register_rows(&rows);
        let elements = rows.into_iter().enumerate().map(|(index, row)| match row {
            MenuRow::Divider => bookmark_menu_divider(),
            MenuRow::Item(item) => self.button(index, item, show_icons, cx).into_any_element(),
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
                MenuRow::Item(item) => item.action.clone().map(|choice| (index, choice)),
                MenuRow::Divider => None,
            })
            .collect();
    }

    fn button(
        &self,
        index: usize,
        item: MenuItem<Choice>,
        show_icons: bool,
        cx: &mut Context<Browser>,
    ) -> Button {
        let icon = item.icon.filter(|_| show_icons);
        let label = h_flex()
            .w_full()
            .gap_1()
            .children(icon.map(|icon| icon_svg(icon, style::menu::ICON, style::frame_fg())))
            .child(div().text_left().child(item.label));
        Button::new(("bookmark-menu-item", index))
            .ghost()
            .w_full()
            .h(scaled_px(MENU_ROW_HEIGHT))
            .px_2()
            .text_sm()
            .disabled(item.action.is_none())
            .selected(self.selected == Some(index))
            .child(label)
            .when_some(item.action, |button, choice| {
                bind_choice(button, index, choice, cx)
            })
    }
}

fn bind_choice(button: Button, index: usize, choice: Choice, cx: &mut Context<Browser>) -> Button {
    button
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
        let choices = keyboard.choices.borrow();
        let current = choices
            .iter()
            .position(|(row, _)| Some(*row) == keyboard.selected);
        let next = match current {
            Some(index) => direction.adjacent(index, choices.len(), true),
            None => direction.edge(choices.len()),
        };
        keyboard.selected = next.map(|index| choices[index].0);
        if let Some(row) = keyboard.selected {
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
                .iter()
                .find(|(row, _)| *row == index)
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
