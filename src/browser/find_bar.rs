//! The bar above the page that finds text in it.

use gpui_kit::base::input::Escape;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::controls::well;
use super::style::{self, scaled_px};
use super::{Browser, FindInPage, FindNext, FindPrevious};
use crate::engine::{Command, Find, MAX_COUNTED, TabId};

const FIELD_WIDTH: f32 = 280.;

pub(super) struct FindBar {
    input: Entity<InputState>,
    /// The tab whose page the open bar searches.
    tab: Option<TabId>,
    matches: Option<u32>,
}

impl FindBar {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        Self {
            input: cx.new(|cx| InputState::new(window, cx).placeholder("Find in page")),
            tab: None,
            matches: None,
        }
    }

    pub(super) fn input(&self) -> &Entity<InputState> {
        &self.input
    }
}

fn count_label(matches: u32) -> String {
    match matches {
        0 => "No matches".into(),
        1 => "1 match".into(),
        2..=MAX_COUNTED => format!("{matches} matches"),
        _ => format!("More than {MAX_COUNTED} matches"),
    }
}

impl Browser {
    pub(super) fn open_find_bar(
        &mut self,
        _: &FindInPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_internal_tab(self.active) || self.is_page_stopped(self.active) {
            return;
        }
        let opened = self.find_bar.tab.replace(self.active).is_none();
        self.find_bar.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        if opened {
            self.find_typed_text(cx);
        }
        cx.notify();
    }

    pub(super) fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step_find(Find::Next, window, cx);
    }

    pub(super) fn find_previous(
        &mut self,
        _: &FindPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_find(Find::Previous, window, cx);
    }

    fn step_find(&mut self, step: Find, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.find_bar.tab else {
            self.open_find_bar(&FindInPage, window, cx);
            return;
        };
        if !self.find_bar.input.read(cx).value().is_empty() {
            self.engine.send(Command::Find(tab, step));
        }
    }

    pub(super) fn on_find_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => self.find_typed_text(cx),
            InputEvent::PressEnter { shift: true, .. } => {
                self.step_find(Find::Previous, window, cx)
            }
            InputEvent::PressEnter { .. } => self.step_find(Find::Next, window, cx),
            _ => {}
        }
    }

    fn find_typed_text(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.find_bar.tab else {
            return;
        };
        let text = self.find_bar.input.read(cx).value().to_string();
        let find = if text.is_empty() {
            self.find_bar.matches = None;
            Find::Finish
        } else {
            Find::Text(text)
        };
        self.engine.send(Command::Find(tab, find));
        cx.notify();
    }

    pub(super) fn show_find_result(&mut self, tab: TabId, matches: u32, cx: &App) {
        let searching = !self.find_bar.input.read(cx).value().is_empty();
        if self.find_bar.tab == Some(tab) && searching {
            self.find_bar.matches = Some(matches);
        }
    }

    /// Returns whether the bar was open.
    pub(super) fn close_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.find_bar.tab.take() else {
            return false;
        };
        self.find_bar.matches = None;
        self.engine.send(Command::Find(tab, Find::Finish));
        let focus = self.find_bar.input.read(cx).focus_handle(cx);
        if focus.is_focused(window) {
            self.focus_content(window, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn close_find_bar_of(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find_bar.tab == Some(tab) {
            self.close_find_bar(window, cx);
        }
    }

    pub(super) fn render_find_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.find_bar.tab?;
        let field = Input::new(&self.find_bar.input)
            .w(scaled_px(FIELD_WIDTH))
            .text_color(style::toolbar_fg())
            .text_size(style::tab_font())
            .aria_label("Find in page");
        Some(
            h_flex()
                .id("find-bar")
                .flex_none()
                .px(scaled_px(style::MARGIN))
                .h(scaled_px(style::SIDEBAR_SEARCH_HEIGHT))
                .gap_2()
                .text_color(style::toolbar_fg())
                .text_size(style::tab_font())
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.close_find_bar(window, cx);
                }))
                .child(well(field, &self.find_bar.input, cx))
                .child(
                    find_button("find-previous", "Previous match", "↑").on_click(cx.listener(
                        |this, _, window, cx| this.step_find(Find::Previous, window, cx),
                    )),
                )
                .child(find_button("find-next", "Next match", "↓").on_click(
                    cx.listener(|this, _, window, cx| this.step_find(Find::Next, window, cx)),
                ))
                .when_some(self.find_bar.matches, |bar, matches| {
                    bar.child(count_label(matches))
                })
                .child(div().flex_1())
                .child(
                    find_button("close-find-bar", "Close find bar", "×").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.close_find_bar(window, cx);
                        },
                    )),
                ),
        )
    }
}

fn find_button(id: &'static str, name: &'static str, sign: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .flex_none()
        .px_2()
        .rounded(scaled_px(4.))
        .cursor_pointer()
        .hover(|button| button.bg(style::menu::hover()))
        .child(sign)
}
