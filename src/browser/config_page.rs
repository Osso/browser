//! Firefox-style about:config page over [`crate::prefs::Prefs`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::{Checkbox, CheckboxState};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Button, SettingsPage, SettingsPanel, ShortcutsPage};

use super::style::{self, scaled_px};
use crate::browser::controls::{Well, well};
use crate::browser::shortcut_table::SavedShortcutsProblem;
use crate::prefs::{PrefKind, PrefRow, PrefValue, Prefs};

#[path = "config_appearance.rs"]
mod appearance;
#[path = "config_certificates.rs"]
mod certificates;
#[path = "config_storage.rs"]
pub(super) mod storage;
#[path = "config_utilities.rs"]
mod utilities;

#[path = "config_menu_editor.rs"]
mod menu_editor;

use certificates::Certificates;
use menu_editor::MenuEditor;
use utilities::{ConfigUtilities, Utility};

const LOGIN_LABEL: &str = "Open Browser at login";
const CHECKBOX_BORDER: u32 = 0x777777;
const DESCRIPTION_COLOR: u32 = 0xa3a3a3;
const TRANSPARENT: u32 = 0x00000000;

pub enum ConfigEvent {
    Changed(String),
    ClearFavicons,
    OpenCertificateApprovals,
}

#[derive(Clone, Copy)]
struct Edit {
    name: &'static str,
    kind: PrefKind,
}

impl Edit {
    fn multiline(self) -> bool {
        matches!(self.name, "sidebar.copy_templates" | "tabs.badge_rules")
            || crate::prefs::menu::menu_layout_kind(self.name).is_some()
            || self.style_variables()
    }

    fn style_variables(self) -> bool {
        matches!(
            self.name,
            "sidebar.style_variables" | "sidebar.group_style_variables"
        )
    }
}

pub struct ConfigPage {
    prefs: Rc<RefCell<Prefs>>,
    search: Entity<InputState>,
    editor: Entity<InputState>,
    multiline_editor: Entity<TextareaState>,
    utilities: ConfigUtilities,
    certificates: Certificates,
    #[cfg(feature = "panels")]
    pin_text: Entity<TextareaState>,
    menu_editor: Option<MenuEditor>,
    shortcuts: Entity<ShortcutsPage>,
    shortcuts_scroll: ScrollHandle,
    /// The room for the page beside the sidebar, or nothing while another page is shown.
    width: Option<Pixels>,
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
        PrefKind::Choice(_) | PrefKind::String => Ok(PrefValue::Str(text.to_owned())),
    }
}

impl ConfigPage {
    pub fn new(prefs: Rc<RefCell<Prefs>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.bind_keys([KeyBinding::new("escape", Escape, Some("ConfigPage"))]);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search preference name"));
        let editor = cx.new(|cx| InputState::new(window, cx));
        let multiline_editor =
            cx.new(|cx| TextareaState::new(window, cx).rows(4).submit_on_enter(true));
        let utilities = ConfigUtilities::new(window, cx);
        let shortcuts_scroll = ScrollHandle::new();
        let shortcuts = cx.new(ShortcutsPage::new);
        shortcuts.update(cx, |page, _| page.track_scroll(&shortcuts_scroll));
        let subscriptions = vec![
            utilities.observe_text(window, cx),
            cx.subscribe_in(&search, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            observe_editor_submit(&editor, true, window, cx),
            observe_editor_submit(&multiline_editor, false, window, cx),
        ];
        Self {
            prefs,
            search,
            editor,
            multiline_editor,
            utilities,
            certificates: Certificates::default(),
            #[cfg(feature = "panels")]
            pin_text: cx.new(|cx| TextareaState::new(window, cx).rows(2)),
            menu_editor: None,
            shortcuts,
            shortcuts_scroll,
            width: None,
            focus: cx.focus_handle(),
            modified_only: false,
            edit: None,
            errors: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Tells the page how wide it is drawn, or that it is not drawn: a key being recorded
    /// would otherwise take the keys meant for another page.
    pub fn place(&mut self, width: Option<Pixels>, cx: &mut Context<Self>) {
        if self.width.is_some() && width.is_none() {
            self.clear_shortcut_question(cx);
        }
        self.width = width;
    }

    fn clear_shortcut_question(&self, cx: &mut Context<Self>) {
        self.shortcuts.update(cx, |page, cx| page.clear(cx));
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
            self.focus_editor(edit, value, window, cx);
        }
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_editor.take().is_some() {
            self.focus(window, cx);
            cx.notify();
            return;
        }
        if self
            .shortcuts
            .update(cx, |page, cx| page.cancel_question(window, cx))
        {
            return;
        }
        let Some(edit) = self.edit.take() else {
            if self.utilities.view != Utility::Preferences {
                self.select_utility(Utility::Preferences, window, cx);
            } else {
                cx.propagate();
            }
            return;
        };
        self.errors.remove(edit.name);
        self.focus(window, cx);
        cx.notify();
    }

    fn save_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit else { return };
        let value = if edit.multiline() {
            self.multiline_editor.read(cx).value()
        } else {
            self.editor.read(cx).value()
        };
        self.save_value(edit, value.as_ref(), window, cx);
    }

    fn focus_editor(&self, edit: Edit, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if edit.multiline() {
            self.multiline_editor.update(cx, |input, cx| {
                input.set_value(value.to_owned(), window, cx);
                input.focus(window, cx);
            });
            return;
        }
        self.editor.update(cx, |input, cx| {
            input.set_value(value.to_owned(), window, cx);
            input.focus(window, cx);
        });
    }

    fn save_value(&mut self, edit: Edit, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let result = parse_value(edit.kind, text).and_then(|value| {
            if edit.style_variables() {
                super::appearance::variables::StyleVariables::parse(text)?;
            }
            self.prefs.borrow_mut().set(edit.name, value)
        });
        self.finish_change(edit.name, result, window, cx);
    }

    fn toggle(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.prefs.borrow_mut().toggle(name);
        self.finish_change(name, result, window, cx);
    }

    fn set(
        &mut self,
        name: &'static str,
        value: PrefValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = self.prefs.borrow_mut().set(name, value);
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
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(config_input(
                        &self.search,
                        "Search preference name",
                        cx,
                    )))
                    .when(crate::APP_ID == "browser", |row| {
                        row.child(self.render_login_start(cx))
                    }),
            )
            .when_some(self.errors.get(LOGIN_LABEL), |controls, error| {
                controls.child(error_text().child(error.clone()))
            })
            .child(self.render_modified_checkbox(cx))
    }

    fn render_login_start(&self, cx: &mut Context<Self>) -> AnyElement {
        let checked = match super::login_start::read_enabled() {
            Ok(checked) => checked,
            Err(error) => {
                return div()
                    .child(format!("{LOGIN_LABEL}: {error}"))
                    .into_any_element();
            }
        };
        let on_change = cx.listener(|this, state: &CheckboxState, _, cx| {
            this.errors.remove(LOGIN_LABEL);
            if let Err(error) = super::login_start::set_enabled(*state == CheckboxState::Checked) {
                this.errors.insert(LOGIN_LABEL, error);
            }
            cx.notify();
        });
        Self::checkbox("login-start", LOGIN_LABEL, checked)
            .flex_none()
            .on_change(move |state, _, window, cx| on_change(&state, window, cx))
            .into_any_element()
    }

    fn render_modified_checkbox(&self, cx: &mut Context<Self>) -> Checkbox {
        let on_change = cx.listener(|this, state: &CheckboxState, _, cx| {
            this.modified_only = *state == CheckboxState::Checked;
            cx.notify();
        });
        Self::checkbox(
            "modified-only",
            "Show only modified preferences",
            self.modified_only,
        )
        .on_change(move |state, _, window, cx| on_change(&state, window, cx))
    }

    fn checkbox(id: &'static str, label: &'static str, checked: bool) -> Checkbox {
        Checkbox::new(id)
            .checked(checked)
            .accessibility_label(label)
            .flex()
            .items_center()
            .gap_2()
            .text_size(scaled_px(14.))
            .text_color(style::frame_fg())
            .border_1()
            .border_color(rgba(TRANSPARENT))
            .rounded(scaled_px(4.))
            .focus_visible(|checkbox| checkbox.border_color(style::accent()))
            .child(checkbox_mark(checked))
            .child(label)
    }

    fn render_row(&self, row: PrefRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = row.name;
        let is_bool = row.kind == PrefKind::Bool;
        let error = self.errors.get(name).cloned();
        v_flex()
            .id(name)
            .flex_none()
            .min_h(scaled_px(48.))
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
            .child(self.render_row_cells(row, cx))
            .when_some(error, |row, error| {
                row.child(error_text().text_sm().child(error))
            })
    }

    fn render_row_cells(&self, row: PrefRow, cx: &mut Context<Self>) -> Div {
        let active_edit = self.edit.filter(|edit| edit.name == row.name);
        h_flex()
            .gap_3()
            .items_center()
            .child(render_name(&row))
            .child(self.render_value(&row, active_edit, cx))
            .child(type_cell().child(row.kind_label))
            .child(self.render_actions(row, active_edit, cx))
    }

    fn render_value(
        &self,
        row: &PrefRow,
        active_edit: Option<Edit>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cell = value_cell().font_weight(FontWeight::MEDIUM);
        let Some(edit) = active_edit else {
            return cell.child(div().truncate().child(row.value_text.clone()));
        };
        match edit.kind {
            PrefKind::Choice(choices) => cell.child(self.render_choices(row, edit, choices, cx)),
            _ if edit.multiline() => cell.child(well(
                Textarea::new(&self.multiline_editor)
                    .aria_label(row.name)
                    .h(scaled_px(88.)),
                &self.multiline_editor,
                cx,
            )),
            _ => cell.child(config_input(&self.editor, row.name, cx)),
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

    fn render_primary_action(
        &self,
        row: PrefRow,
        active_edit: Option<Edit>,
        cx: &mut Context<Self>,
    ) -> Button {
        let name = row.name;
        let edit = Edit {
            name,
            kind: row.kind,
        };
        match row.kind {
            PrefKind::Bool => {
                action_button("toggle", svg().path("icons/arrow-left-right.svg"), "Toggle")
                    .accessibility_label(format!("Toggle {name}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.toggle(name, window, cx);
                    }))
            }
            _ if active_edit.is_some() => {
                action_button("cancel", svg().data(style::icon::CLOSE), "Cancel edit")
                    .accessibility_label(format!("Cancel edit of {name}"))
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_edit(window, cx)))
            }
            _ => action_button("edit", svg().path("icons/pencil.svg"), "Edit")
                .accessibility_label(format!("Edit {name}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_edit(edit, &row.value_text, window, cx);
                })),
        }
    }

    fn render_actions(
        &self,
        row: PrefRow,
        active_edit: Option<Edit>,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = row.name;
        let modified = row.modified;
        let primary = self.render_primary_action(row, active_edit, cx);
        actions_cell()
            .child(primary)
            .when(
                crate::prefs::menu::menu_layout_kind(name).is_some(),
                |cell| cell.child(self.menu_editor_button(name, cx)),
            )
            .when(modified, |cell| {
                cell.child(
                    action_button("reset", svg().data(style::icon::RELOAD), "Reset to default")
                        .accessibility_label(format!("Reset {name} to default"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.reset(name, window, cx);
                        })),
                )
            })
    }

    fn render_rows(&self, cx: &mut Context<Self>) -> Div {
        let filter = self.search.read(cx).value();
        let rows = visible_rows(&self.prefs.borrow(), filter.as_ref(), self.modified_only);
        v_flex()
            .when(rows.is_empty(), |list| {
                list.child(
                    div()
                        .p_4()
                        .text_color(style::dim_fg())
                        .child("No matching preferences."),
                )
            })
            .children(rows.into_iter().map(|row| self.render_row(row, cx)))
    }

    fn render_table(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .border_1()
            .border_color(style::indent_line())
            .child(render_header())
            .child(self.render_rows(cx))
    }

    fn render_preferences(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_4()
            .child(self.render_controls(cx))
            .child(self.render_table(cx))
    }

    fn render_panel(&self, window: &Window, cx: &mut Context<Self>) -> SettingsPanel<Utility> {
        let page = cx.entity();
        let pages = Utility::PAGES.map(|(view, label)| SettingsPage::new(view, label));
        let panel = SettingsPanel::new(
            pages.into(),
            self.utilities.view,
            move |view, window, cx| {
                page.update(cx, |page, cx| page.select_utility(view, window, cx));
            },
        );
        let panel = match self.width {
            Some(width) => panel.width(width),
            None => panel,
        };
        match self.utilities.view {
            Utility::Preferences => panel.child(self.render_preferences(cx)),
            Utility::Appearance => panel.child(self.render_appearance(cx)),
            Utility::Shortcuts => panel
                .track_scroll(&self.shortcuts_scroll)
                .children(
                    cx.global::<SavedShortcutsProblem>()
                        .0
                        .clone()
                        .map(|problem| error_text().child(problem)),
                )
                .child(self.shortcuts.clone()),
            _ => panel.child(self.render_utility(window, cx)),
        }
    }
}

fn error_text() -> Div {
    div().text_color(style::container_color(crate::colors::ContainerColor::Red))
}

fn observe_editor_submit<T: EventEmitter<InputEvent>>(
    editor: &Entity<T>,
    submit_on_shift_enter: bool,
    window: &Window,
    cx: &mut Context<ConfigPage>,
) -> Subscription {
    cx.subscribe_in(editor, window, move |page, _, event, window, cx| {
        let submit = matches!(event, InputEvent::PressEnter { shift, .. } if !shift || submit_on_shift_enter);
        if submit {
            page.save_text(window, cx);
        }
    })
}

fn config_input(state: &Entity<InputState>, label: &'static str, cx: &App) -> Well<Input> {
    let field = Input::new(state)
        .aria_label(label)
        .h(scaled_px(32.))
        .rounded(scaled_px(6.))
        .text_size(scaled_px(14.))
        .text_color(style::toolbar_fg());
    well(field, state, cx)
}

pub(in crate::browser) fn checkbox_mark(checked: bool) -> Div {
    div()
        .size(scaled_px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(scaled_px(3.))
        .border_1()
        .border_color(rgb(CHECKBOX_BORDER))
        .bg(style::toolbar_bg())
        .when(checked, |mark| {
            mark.bg(style::accent())
                .border_color(style::accent())
                .child(
                    svg()
                        .path("icons/check.svg")
                        .size(scaled_px(12.))
                        .text_color(style::on_accent()),
                )
        })
}

fn action_button(id: &'static str, glyph: Svg, label: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .w(scaled_px(28.))
        .h(scaled_px(28.))
        .p_0()
        .rounded(scaled_px(style::RADIUS))
        .child(glyph.size(scaled_px(16.)).text_color(style::frame_fg()))
        .accessibility_label(label)
        .tooltip(label)
}

fn name_cell() -> Div {
    v_flex().flex_basis(px(0.)).flex_grow(3.).min_w_0()
}

fn value_cell() -> Div {
    div().flex_basis(px(0.)).flex_grow(2.).min_w_0()
}

fn render_name(row: &PrefRow) -> impl IntoElement {
    name_cell()
        .gap(scaled_px(2.))
        .child(
            div()
                .text_size(scaled_px(14.))
                .when(row.modified, |name| name.font_weight(FontWeight::SEMIBOLD))
                .child(row.name),
        )
        .child(
            div()
                .text_size(scaled_px(12.))
                .line_height(scaled_px(17.))
                .text_color(rgb(DESCRIPTION_COLOR))
                .child(row.description),
        )
}

fn type_cell() -> Div {
    div()
        .w(scaled_px(82.))
        .flex_shrink_0()
        .text_color(style::frame_fg())
}

fn actions_cell() -> Div {
    h_flex()
        .w(scaled_px(88.))
        .flex_shrink_0()
        .justify_end()
        .gap_1()
}

fn render_header() -> impl IntoElement {
    h_flex()
        .px_3()
        .h(scaled_px(34.))
        .items_center()
        .flex_none()
        .gap_3()
        .bg(style::toolbar_bg())
        .text_size(scaled_px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(name_cell().child("Preference name"))
        .child(value_cell().child("Value"))
        .child(type_cell().child("Type"))
        .child(actions_cell().child("Actions"))
}

impl Render for ConfigPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("config-page")
            .size_full()
            .min_w_0()
            .bg(style::frame_bg())
            .text_color(style::toolbar_fg())
            .text_size(scaled_px(14.))
            .key_context("ConfigPage")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel_edit(window, cx)))
            .map(|page| {
                if let Some(editor) = &self.menu_editor {
                    return page.p_4().child(editor.render(cx));
                }
                page.child(self.render_panel(window, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, parse_value, visible_rows};
    use crate::prefs::{PrefKind, PrefValue, Prefs};

    #[test]
    fn templates_menu_layouts_and_style_variables_use_the_multiline_editor() {
        let multiline = |name| {
            Edit {
                name,
                kind: PrefKind::String,
            }
            .multiline()
        };
        for name in [
            "sidebar.copy_templates",
            "tabs.badge_rules",
            crate::prefs::menu::TAB_LAYOUT,
            "sidebar.style_variables",
            "sidebar.group_style_variables",
        ] {
            assert!(multiline(name), "{name}");
        }
        assert!(!multiline("tabs.preview_mode"));
    }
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
        #[cfg(feature = "history")]
        prefs.toggle("history.enabled").unwrap();
        #[cfg(not(feature = "history"))]
        prefs.toggle("session.restore").unwrap();
        prefs
            .set("tabs.move_new_tab", PrefValue::Str("start".into()))
            .unwrap();
        let names = |filter, modified_only| {
            visible_rows(&prefs, filter, modified_only)
                .into_iter()
                .map(|row| row.name)
                .collect::<Vec<_>>()
        };
        #[cfg(feature = "history")]
        {
            assert_eq!(
                names("HISTORY", false),
                [
                    "history.enabled",
                    "history.left_click_action",
                    "history.left_click_activate",
                    "history.left_click_position",
                    "history.middle_click_action",
                    "history.middle_click_activate",
                    "history.middle_click_position",
                    "history.suggestions",
                    "history.title_update_interval_ms",
                    "search.history_shortcut",
                    "sidebar.history_subpanel",
                    "sidebar.subpanel_history"
                ]
            );
            assert_eq!(names("HISTORY", true), ["history.enabled"]);
            assert_eq!(names("", true), ["history.enabled", "tabs.move_new_tab"]);
            assert!(names("sidebar", true).is_empty());
            prefs.reset("history.enabled").unwrap();
            assert!(visible_rows(&prefs, "history", true).is_empty());
        }
        #[cfg(not(feature = "history"))]
        {
            assert!(names("HISTORY", false).is_empty());
            assert_eq!(names("SESSION", true), ["session.restore"]);
            assert_eq!(names("", true), ["session.restore", "tabs.move_new_tab"]);
            assert!(names("sidebar", true).is_empty());
            prefs.reset("session.restore").unwrap();
            assert!(visible_rows(&prefs, "session", true).is_empty());
        }
    }

    #[test]
    fn parses_values_by_kind() {
        let integer = PrefKind::Int { min: 0, max: 20 };
        assert_eq!(parse_value(integer, " 12 "), Ok(PrefValue::Int(12)));
        assert!(parse_value(integer, "1.5").is_err());
        assert!(parse_value(integer, "9223372036854775808").is_err());
        assert_eq!(
            parse_value(PrefKind::Bool, "false"),
            Ok(PrefValue::Bool(false))
        );
        assert!(parse_value(PrefKind::Bool, "yes").is_err());
        let choice = PrefKind::Choice(&["start", "end"]);
        assert_eq!(parse_value(choice, "end"), Ok(PrefValue::Str("end".into())));
        assert!(parse_value(choice, "END").is_err());
        assert!(parse_value(choice, " end ").is_err());
    }

    #[test]
    fn parsed_integer_still_respects_preference_range() {
        let dir = TempDir::new();
        let mut prefs = Prefs::load(dir.0.join("prefs.toml")).unwrap();
        #[cfg(feature = "history")]
        {
            let kind = PrefKind::Int { min: 0, max: 20 };
            let value = parse_value(kind, "21").unwrap();
            assert!(prefs.set("history.suggestions", value).is_err());
            assert_eq!(prefs.get("history.suggestions"), &PrefValue::Int(8));
        }
        #[cfg(not(feature = "history"))]
        {
            let kind = PrefKind::Int { min: 0, max: 1500 };
            let value = parse_value(kind, "1501").unwrap();
            assert!(prefs.set("search.input_timeout", value).is_err());
            assert_eq!(prefs.get("search.input_timeout"), &PrefValue::Int(300));
        }
    }
}
