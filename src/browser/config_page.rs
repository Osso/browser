//! Firefox-style about:config page over [`crate::prefs::Prefs`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::style;
use crate::prefs::{PrefKind, PrefRow, PrefValue, Prefs, prefs};

pub enum ConfigEvent {
    Changed(String),
}

#[derive(Clone, Copy)]
struct Edit {
    name: &'static str,
    kind: PrefKind,
}

pub struct ConfigPage {
    prefs: Rc<RefCell<Prefs>>,
    search: Entity<InputState>,
    editor: Entity<InputState>,
    focus: FocusHandle,
    modified_only: bool,
    edit: Option<Edit>,
    errors: HashMap<&'static str, String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ConfigEvent> for ConfigPage {}

fn visible_rows(prefs: &Prefs, filter: &str, modified_only: bool) -> Vec<PrefRow> {
    prefs
        .rows(filter)
        .into_iter()
        .filter(|row| !modified_only || row.modified)
        .collect()
}

fn parse_value(kind: PrefKind, text: &str) -> Result<PrefValue, String> {
    match kind {
        PrefKind::Bool => text
            .parse::<bool>()
            .map(PrefValue::Bool)
            .map_err(|_| "Enter true or false.".into()),
        PrefKind::Int { .. } => text
            .trim()
            .parse::<i64>()
            .map(PrefValue::Int)
            .map_err(|_| "Enter a valid integer.".into()),
        PrefKind::Choice(choices) if !choices.contains(&text) => {
            Err(format!("Choose one of: {}.", choices.join(", ")))
        }
        PrefKind::Choice(_) | PrefKind::Str => Ok(PrefValue::Str(text.to_owned())),
    }
}

impl ConfigPage {
    pub fn new(prefs: Rc<RefCell<Prefs>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.bind_keys([KeyBinding::new("escape", Escape, Some("ConfigPage"))]);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search preference name"));
        let editor = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &editor,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_text(window, cx);
                    }
                },
            ),
        ];
        Self {
            prefs,
            search,
            editor,
            focus: cx.focus_handle(),
            modified_only: false,
            edit: None,
            errors: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| input.focus(window, cx));
    }

    fn begin_edit(&mut self, edit: Edit, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = Some(edit);
        self.errors.remove(edit.name);
        if matches!(edit.kind, PrefKind::Choice(_)) {
            self.focus.focus(window, cx);
        } else {
            self.editor.update(cx, |input, cx| {
                input.set_value(value.to_owned(), window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.take() else {
            cx.propagate();
            return;
        };
        self.errors.remove(edit.name);
        self.focus(window, cx);
        cx.notify();
    }

    fn save_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit else { return };
        let value = self.editor.read(cx).value();
        self.save_value(edit, value.as_ref(), window, cx);
    }

    fn save_value(&mut self, edit: Edit, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let result = parse_value(edit.kind, text)
            .and_then(|value| self.prefs.borrow_mut().set(edit.name, value));
        self.finish_change(edit.name, result, window, cx);
    }

    fn toggle(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.prefs.borrow_mut().toggle(name);
        self.finish_change(name, result, window, cx);
    }

    fn reset(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.prefs.borrow_mut().reset(name);
        self.finish_change(name, result, window, cx);
    }

    fn finish_change(
        &mut self,
        name: &'static str,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                self.errors.remove(name);
                if self.edit.is_some_and(|edit| edit.name == name) {
                    self.edit = None;
                    self.focus(window, cx);
                }
                cx.emit(ConfigEvent::Changed(name.to_owned()));
            }
            Err(error) => {
                self.errors.insert(name, error);
            }
        }
        cx.notify();
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(Input::new(&self.search).aria_label("Search preference name"))
            .child(
                Checkbox::new("modified-only")
                    .label("Show only modified preferences")
                    .checked(self.modified_only)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.modified_only = *checked;
                        cx.notify();
                    })),
            )
    }

    fn render_row(&self, row: PrefRow, kind: PrefKind, cx: &mut Context<Self>) -> impl IntoElement {
        let name = row.name;
        let is_bool = kind == PrefKind::Bool;
        let error = self.errors.get(name).cloned();
        v_flex()
            .id(name)
            .border_b_1()
            .border_color(style::indent_line())
            .px_3()
            .py_2()
            .hover(|row| row.bg(style::hover_overlay()))
            .when(is_bool, |row| {
                row.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        this.toggle(name, window, cx);
                    }
                }))
            })
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(render_name(&row))
                    .child(self.render_value(&row, cx))
                    .child(type_cell().child(row.kind_label))
                    .child(self.render_actions(row, kind, cx)),
            )
            .when_some(error, |row, error| {
                row.child(
                    div()
                        .text_sm()
                        .text_color(style::PanelColor::Red.rgb())
                        .child(error),
                )
            })
    }

    fn render_value(&self, row: &PrefRow, cx: &mut Context<Self>) -> impl IntoElement {
        let cell = div().flex_1().min_w_0();
        let Some(edit) = self.edit.filter(|edit| edit.name == row.name) else {
            return cell.child(div().truncate().child(row.value_text.clone()));
        };
        match edit.kind {
            PrefKind::Choice(choices) => cell.child(self.render_choices(row, edit, choices, cx)),
            _ => cell.child(Input::new(&self.editor).aria_label(row.name)),
        }
    }

    fn render_choices(
        &self,
        row: &PrefRow,
        edit: Edit,
        choices: &'static [&'static str],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .gap_1()
            .flex_wrap()
            .children(choices.iter().map(|&choice| {
                Button::new(choice)
                    .small()
                    .label(choice)
                    .selected(row.value_text == choice)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_value(edit, choice, window, cx);
                    }))
            }))
    }

    fn render_actions(
        &self,
        row: PrefRow,
        kind: PrefKind,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let name = row.name;
        let edit = Edit { name, kind };
        let editing = self.edit.is_some_and(|edit| edit.name == name);
        let primary = match kind {
            PrefKind::Bool => action_button("toggle", "⇄", "Toggle").on_click(cx.listener(
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.toggle(name, window, cx);
                },
            )),
            _ if editing => action_button("cancel", "×", "Cancel edit")
                .on_click(cx.listener(|this, _, window, cx| this.cancel_edit(window, cx))),
            _ => action_button("edit", "✎", "Edit").on_click(cx.listener(
                move |this, _, window, cx| {
                    this.begin_edit(edit, &row.value_text, window, cx);
                },
            )),
        };
        actions_cell().child(primary).when(row.modified, |cell| {
            cell.child(
                action_button("reset", "↺", "Reset to default").on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.reset(name, window, cx);
                    },
                )),
            )
        })
    }
}

fn action_button(id: &'static str, glyph: &'static str, label: &'static str) -> Button {
    Button::new(id)
        .small()
        .ghost()
        .label(glyph)
        .accessibility_label(label)
        .tooltip(label)
}

fn render_name(row: &PrefRow) -> impl IntoElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .when(row.modified, |name| name.font_weight(FontWeight::BOLD))
                .child(row.name),
        )
        .child(
            div()
                .text_sm()
                .text_color(style::dim_fg())
                .child(row.description),
        )
}

fn type_cell() -> Div {
    div()
        .w(px(82.))
        .flex_shrink_0()
        .text_color(style::frame_fg())
}

fn actions_cell() -> Div {
    h_flex().w(px(88.)).flex_shrink_0().justify_end().gap_1()
}

fn render_header() -> impl IntoElement {
    h_flex()
        .px_3()
        .py_2()
        .gap_3()
        .bg(style::toolbar_bg())
        .font_weight(FontWeight::MEDIUM)
        .child(div().flex_1().min_w_0().child("Preference name"))
        .child(div().flex_1().min_w_0().child("Value"))
        .child(type_cell().child("Type"))
        .child(actions_cell().child("Actions"))
}

impl Render for ConfigPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = self.search.read(cx).value();
        let rows = visible_rows(&self.prefs.borrow(), filter.as_ref(), self.modified_only);
        let registry = prefs();
        let is_empty = rows.is_empty();
        v_flex()
            .id("config-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_4()
            .bg(style::frame_bg())
            .text_color(style::toolbar_fg())
            .key_context("ConfigPage")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel_edit(window, cx)))
            .child(self.render_controls(cx))
            .child(
                v_flex()
                    .id("config-table")
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(style::indent_line())
                    .child(render_header())
                    .child(
                        v_flex()
                            .id("config-rows")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .when(is_empty, |list| {
                                list.child(
                                    div()
                                        .p_4()
                                        .text_color(style::dim_fg())
                                        .child("No matching preferences."),
                                )
                            })
                            .children(rows.into_iter().map(|row| {
                                let kind = registry
                                    .iter()
                                    .find(|pref| pref.name == row.name)
                                    .expect("row has a registered preference")
                                    .kind;
                                self.render_row(row, kind, cx)
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_value, visible_rows};
    use crate::prefs::{PrefKind, PrefValue, Prefs};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "browser-config-page-{}-{timestamp}",
                std::process::id()
            ));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn filters_names_and_modified_preferences_together() {
        let dir = TempDir::new();
        let mut prefs = Prefs::load(dir.0.join("prefs.toml")).unwrap();
        assert!(visible_rows(&prefs, "", true).is_empty());
        prefs.toggle("history.enabled").unwrap();
        prefs
            .set("tabs.new_tab_position", PrefValue::Str("end".into()))
            .unwrap();
        let names = |filter, modified_only| {
            visible_rows(&prefs, filter, modified_only)
                .into_iter()
                .map(|row| row.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("HISTORY", false),
            ["history.enabled", "history.suggestions"]
        );
        assert_eq!(names("HISTORY", true), ["history.enabled"]);
        assert_eq!(
            names("", true),
            ["history.enabled", "tabs.new_tab_position"]
        );
        assert!(names("sidebar", true).is_empty());
        prefs.reset("history.enabled").unwrap();
        assert!(visible_rows(&prefs, "history", true).is_empty());
    }

    #[test]
    fn parses_values_by_kind_without_coercing_strings() {
        let integer = PrefKind::Int { min: 0, max: 20 };
        assert_eq!(parse_value(integer, " 12 "), Ok(PrefValue::Int(12)));
        assert!(parse_value(integer, "1.5").is_err());
        assert!(parse_value(integer, "9223372036854775808").is_err());
        assert_eq!(
            parse_value(PrefKind::Bool, "false"),
            Ok(PrefValue::Bool(false))
        );
        assert!(parse_value(PrefKind::Bool, "yes").is_err());
        assert_eq!(
            parse_value(PrefKind::Str, " false "),
            Ok(PrefValue::Str(" false ".into()))
        );
        let choice = PrefKind::Choice(&["start", "end"]);
        assert_eq!(parse_value(choice, "end"), Ok(PrefValue::Str("end".into())));
        assert!(parse_value(choice, "END").is_err());
    }

    #[test]
    fn parsed_integer_still_respects_preference_range() {
        let dir = TempDir::new();
        let mut prefs = Prefs::load(dir.0.join("prefs.toml")).unwrap();
        let kind = PrefKind::Int { min: 0, max: 20 };
        let value = parse_value(kind, "21").unwrap();
        assert!(prefs.set("history.suggestions", value).is_err());
        assert_eq!(prefs.get("history.suggestions"), &PrefValue::Int(8));
    }
}
