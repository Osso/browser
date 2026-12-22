//! The title-based destination picker for the tab menu's Window… action.

use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Metal as _, Palette};

use super::Browser;
use super::style::{self, scaled_px};
use crate::browser_app;
use crate::engine::{Command, TabId};

const PICKER_BACKDROP: u32 = 0x00000060;

pub(super) struct WindowPicker {
    open: Option<Picker>,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    request: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WindowPick {
    Move,
    Reopen,
    Copy,
}

struct Picker {
    purpose: WindowPick,
    tabs: Vec<TabId>,
    choices: Vec<Choice>,
    selected: Option<usize>,
    scroll: ScrollHandle,
}

struct Choice {
    window: WindowId,
    title: String,
    tab: Option<TabId>,
    preview: Option<Arc<Image>>,
}

impl WindowPicker {
    pub(super) fn new(cx: &mut Context<Browser>) -> Self {
        Self {
            open: None,
            focus: cx.focus_handle(),
            previous_focus: None,
            request: 0,
        }
    }
}

impl Browser {
    pub(super) fn other_windows_available(&self, cx: &App) -> bool {
        self.normal_window_targets(cx).next().is_some()
    }

    pub(super) fn opposite_window_available(&self, cx: &App) -> bool {
        !self.destinations(WindowPick::Reopen, cx).is_empty()
    }

    fn destinations(&self, purpose: WindowPick, cx: &App) -> Vec<browser_app::BrowserWindow> {
        if purpose != WindowPick::Reopen {
            return self.normal_window_targets(cx).collect();
        }
        browser_app::windows(cx)
            .into_iter()
            .filter(|window| window.is_private() != self.private)
            .collect()
    }

    pub(super) fn open_window_picker(
        &mut self,
        ids: &[TabId],
        purpose: WindowPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choices = self.window_choices(purpose, cx);
        if let [choice] = choices.as_slice()
            && purpose == WindowPick::Reopen
        {
            self.reopen_tabs_in_opposite_window(ids, choice.window, window, cx);
            return;
        }
        let previews = self
            .prefs
            .borrow()
            .bool("windows.picker_previews")
            .then(|| choices.iter().filter_map(|choice| choice.tab).collect());
        let picker = &mut self.window_controls.picker;
        picker.request += 1;
        let request = picker.request;
        picker.open = Some(Picker {
            purpose,
            tabs: ids.to_vec(),
            choices,
            selected: None,
            scroll: ScrollHandle::new(),
        });
        picker.previous_focus = window.focused(cx);
        picker.focus.focus(window, cx);
        if let Some(tabs) = previews {
            self.request_window_previews(tabs, request, window, cx);
        }
        cx.notify();
    }

    fn window_choices(&self, purpose: WindowPick, cx: &App) -> Vec<Choice> {
        self.destinations(purpose, cx)
            .into_iter()
            .filter_map(|window| {
                let entity = window.entity()?;
                let browser = entity.read(cx);
                Some(Choice {
                    window: window.id(),
                    title: browser.window_title(),
                    tab: browser.active_web_tab(),
                    preview: None,
                })
            })
            .collect()
    }

    fn request_window_previews(
        &self,
        tabs: Vec<TabId>,
        request: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tabs.is_empty() {
            return;
        }
        let (reply, mut previews) = unbounded();
        self.engine.send(Command::WindowPreviews { tabs, reply });
        cx.spawn_in(window, async move |browser, cx| {
            while let Some((tab, png)) = previews.next().await {
                let updated = browser.update_in(cx, |this, _, cx| {
                    this.receive_window_preview(request, tab, png, cx)
                });
                if !matches!(updated, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    fn receive_window_preview(
        &mut self,
        request: u64,
        tab: TabId,
        png: Vec<u8>,
        cx: &mut Context<Self>,
    ) -> bool {
        let picker = &mut self.window_controls.picker;
        if picker.request != request {
            return false;
        }
        let Some(open) = &mut picker.open else {
            return false;
        };
        if let Some(choice) = open
            .choices
            .iter_mut()
            .find(|choice| choice.tab == Some(tab))
        {
            choice.preview = Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)));
            cx.notify();
        }
        true
    }

    pub(super) fn close_window_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let picker = &mut self.window_controls.picker;
        if picker.open.take().is_none() {
            return false;
        }
        if let Some(focus) = picker.previous_focus.take() {
            focus.focus(window, cx);
        } else {
            self.focus_content(window, cx);
        }
        cx.notify();
        true
    }

    fn choose_window(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.window_controls.picker.open else {
            return;
        };
        let Some(choice) = picker.choices.get(index) else {
            return;
        };
        let destination = choice.window;
        let ids = picker.tabs.clone();
        let purpose = picker.purpose;
        self.close_window_picker(window, cx);
        match purpose {
            WindowPick::Move => self.move_tabs_to_window(&ids, destination, window, cx),
            WindowPick::Copy => self.copy_tabs_to_normal_window(&ids, destination, cx),
            WindowPick::Reopen => {
                self.reopen_tabs_in_opposite_window(&ids, destination, window, cx)
            }
        }
    }

    pub(in crate::browser) fn activate_picked_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picker) = self.window_controls.picker.open.as_ref() else {
            return false;
        };
        if let Some(index) = picker.selected {
            self.choose_window(index, window, cx);
        }
        true
    }

    pub(in crate::browser) fn step_window_picker(
        &mut self,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picker) = self.window_controls.picker.open.as_mut() else {
            return false;
        };
        picker.step_selection(forward);
        cx.notify();
        true
    }

    fn window_picker_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handled = match event.keystroke.key.as_str() {
            "up" => self.step_window_picker(false, cx),
            "down" => self.step_window_picker(true, cx),
            "enter" => self.activate_picked_window(window, cx),
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    pub(super) fn render_window_picker(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let open = self.window_controls.picker.open.as_ref()?;
        let backdrop = div()
            .absolute()
            .inset_0()
            .bg(rgba(PICKER_BACKDROP))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_window_picker(window, cx);
                }),
            );
        let picker = v_flex()
            .id("window-picker")
            .track_focus(&self.window_controls.picker.focus)
            .on_key_down(cx.listener(Self::window_picker_key))
            .w(scaled_px(style::WINDOW_PICKER_WIDTH))
            .max_w_full()
            .max_h(window.viewport_size().height * 0.8)
            .rounded(scaled_px(style::RADIUS))
            .plate(&Palette::of(cx))
            .text_color(style::toolbar_fg())
            .occlude()
            .child(picker_header(open.purpose))
            .child(render_choices(open, cx));
        Some(deferred(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(backdrop)
                .child(picker),
        ))
    }
}

impl Picker {
    fn step_selection(&mut self, forward: bool) {
        let Some(next) = wrapped_step(self.selected, self.choices.len(), forward) else {
            return;
        };
        self.selected = Some(next);
        self.scroll.scroll_to_item(next);
    }
}

/// The next row in a list of `count` rows, wrapping at both ends.
fn wrapped_step(selected: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (selected, forward) {
        (None, true) => 0,
        (None | Some(0), false) => last,
        (Some(index), true) => (index + 1) % count,
        (Some(index), false) => index - 1,
    })
}

fn picker_header(purpose: WindowPick) -> impl IntoElement {
    let title = match purpose {
        WindowPick::Move => "Move to window",
        WindowPick::Reopen => "Reopen in window",
        WindowPick::Copy => "Open copy in window",
    };
    h_flex()
        .flex_none()
        .px_3()
        .py_2()
        .text_size(style::tab_font())
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

fn render_choices(open: &Picker, cx: &mut Context<Browser>) -> impl IntoElement {
    v_flex()
        .id("window-picker-choices")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&open.scroll)
        .px_1()
        .pb_1()
        .when(open.choices.is_empty(), |choices| {
            choices.child(div().px_2().py_1().child("No other browser windows"))
        })
        .children(open.choices.iter().enumerate().map(|(index, choice)| {
            choice_row(choice, index, open.selected == Some(index)).on_click(
                cx.listener(move |this, _, window, cx| this.choose_window(index, window, cx)),
            )
        }))
}

fn choice_row(choice: &Choice, index: usize, selected: bool) -> Stateful<Div> {
    v_flex()
        .id(("window-choice", index))
        .role(Role::ListBoxOption)
        .aria_label(choice.title.clone())
        .aria_selected(selected)
        .min_h(scaled_px(style::TAB_HEIGHT))
        .px_2()
        .py_1()
        .gap_1()
        .flex_none()
        .rounded(scaled_px(style::RADIUS))
        .cursor_pointer()
        .text_size(style::tab_font())
        .hover(|row| row.bg(style::hover_overlay()))
        .when(selected, |row| {
            row.bg(style::active_bg()).text_color(style::active_fg())
        })
        .when_some(choice.preview.clone(), |row, preview| {
            row.child(
                img(preview)
                    .w_full()
                    .h(scaled_px(style::WINDOW_PREVIEW_HEIGHT))
                    .object_fit(ObjectFit::Contain),
            )
        })
        .child(div().truncate().child(choice.title.clone()))
}

#[cfg(test)]
mod tests {
    use super::wrapped_step;

    #[test]
    fn window_picker_selection_wraps_at_both_ends() {
        assert_eq!(wrapped_step(None, 3, true), Some(0));
        assert_eq!(wrapped_step(None, 3, false), Some(2));
        assert_eq!(wrapped_step(Some(1), 3, true), Some(2));
        assert_eq!(wrapped_step(Some(2), 3, true), Some(0));
        assert_eq!(wrapped_step(Some(2), 3, false), Some(1));
        assert_eq!(wrapped_step(Some(0), 3, false), Some(2));
        assert_eq!(wrapped_step(None, 0, true), None);
    }
}
