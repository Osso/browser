use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{ConfigEvent, ConfigPage, action_button, config_input, style};
use crate::prefs::PrefValue;
use crate::prefs::menu::{LayoutEntry, MenuLayoutKind, menu_layout_kind, read_layout};

pub(super) struct MenuEditor {
    pref: &'static str,
    kind: MenuLayoutKind,
    draft: Draft,
    name: Entity<InputState>,
    error: Option<String>,
}

struct Draft {
    entries: Vec<LayoutEntry>,
    selected: Vec<usize>,
}

#[derive(Clone, Copy)]
enum Change {
    Up,
    Down,
    Indent,
    Outdent,
    Remove,
    AddSeparator,
    AddSubmenu,
    Rename,
    Reset,
    Restore(&'static str),
}

impl ConfigPage {
    pub(in crate::browser) fn edit_menu_preference(
        &mut self,
        pref: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = menu_layout_kind(pref).expect("registered menu layout");
        let entries = read_layout(pref, self.prefs.borrow().str(pref))
            .expect("menu layout preference is validated");
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Submenu name"));
        self.menu_editor = Some(MenuEditor {
            pref,
            kind,
            draft: Draft {
                entries,
                selected: Vec::new(),
            },
            name,
            error: None,
        });
        self.edit = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn menu_editor_button(&self, pref: &'static str, cx: &mut Context<Self>) -> Button {
        action_button(
            "menu-editor",
            svg().path("icons/list.svg"),
            "Open visual menu editor",
            cx,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.edit_menu_preference(pref, window, cx);
        }))
    }

    fn save_menu_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.menu_editor else {
            return;
        };
        let pref = editor.pref;
        let result = serde_json::to_string(&editor.draft.entries)
            .map_err(|error| format!("Write menu layout: {error}"))
            .and_then(|text| self.prefs.borrow_mut().set(pref, PrefValue::Str(text)));
        if let Err(error) = result {
            editor.error = Some(error);
            cx.notify();
            return;
        }
        self.menu_editor = None;
        self.focus(window, cx);
        cx.emit(ConfigEvent::Changed(pref.into()));
        cx.notify();
    }

    fn change_menu_layout(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.menu_editor else {
            return;
        };
        let name = editor.name.read(cx).value();
        if matches!(change, Change::Reset) {
            editor.draft.entries = read_layout(editor.pref, editor.kind.default)
                .expect("default menu layout is valid");
            editor.draft.selected.clear();
        } else if let Err(error) = editor.draft.apply(change, name.trim()) {
            editor.error = Some(error);
            cx.notify();
            return;
        }
        editor.error = None;
        cx.notify();
    }

    fn select_layout_entry(
        &mut self,
        path: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.menu_editor else {
            return;
        };
        editor.draft.selected = path;
        let name = match editor.draft.current() {
            Some(LayoutEntry::Submenu { name, .. }) => name.clone(),
            _ => String::new(),
        };
        editor
            .name
            .update(cx, |state, cx| state.set_value(name, window, cx));
        cx.notify();
    }
}

impl MenuEditor {
    pub(super) fn render(&self, window: &Window, cx: &mut Context<ConfigPage>) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_h_0()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.kind.label),
            )
            .child(self.render_changes(cx))
            .child(self.render_submenu_controls(window, cx))
            .child(self.render_entries(cx))
            .child(self.render_restore(cx))
            .when_some(self.error.as_ref(), |view, error| {
                view.child(
                    div()
                        .text_color(style::container_color(
                            crate::containers::ContainerColor::Red,
                        ))
                        .child(error.clone()),
                )
            })
            .child(self.render_footer(cx))
    }

    fn render_changes(&self, cx: &mut Context<ConfigPage>) -> Div {
        let selected = self.draft.current().is_some();
        let nested = self.draft.selected.len() > 1;
        h_flex().gap_1().flex_wrap().children([
            change_button("Move up", Change::Up, selected, cx),
            change_button("Move down", Change::Down, selected, cx),
            change_button("Move into submenu above", Change::Indent, selected, cx),
            change_button("Move out of submenu", Change::Outdent, nested, cx),
            change_button("Remove", Change::Remove, selected, cx),
            change_button("Add separator", Change::AddSeparator, true, cx),
        ])
    }

    fn render_submenu_controls(&self, window: &Window, cx: &mut Context<ConfigPage>) -> Div {
        let can_rename = matches!(self.draft.current(), Some(LayoutEntry::Submenu { .. }));
        h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child("Submenu name")
            .child(div().w(style::scaled_px(180.)).child(config_input(
                &self.name,
                "Submenu name",
                window,
                cx,
            )))
            .child(change_button("Add submenu", Change::AddSubmenu, true, cx))
            .child(change_button(
                "Rename submenu",
                Change::Rename,
                can_rename,
                cx,
            ))
    }

    fn render_entries(&self, cx: &mut Context<ConfigPage>) -> impl IntoElement {
        v_flex()
            .id("menu-editor-entries")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .border_1()
            .border_color(style::indent_line())
            .children(self.render_branch(&self.draft.entries, &[], cx))
    }

    fn render_branch(
        &self,
        entries: &[LayoutEntry],
        parent: &[usize],
        cx: &mut Context<ConfigPage>,
    ) -> Vec<AnyElement> {
        entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let mut path = parent.to_vec();
                path.push(index);
                self.render_entry(entry, path, cx).into_any_element()
            })
            .collect()
    }

    fn render_entry(
        &self,
        entry: &LayoutEntry,
        path: Vec<usize>,
        cx: &mut Context<ConfigPage>,
    ) -> Div {
        let children = match entry {
            LayoutEntry::Submenu { items, .. } => self.render_branch(items, &path, cx),
            LayoutEntry::Action(_) => Vec::new(),
        };
        let label = match entry {
            LayoutEntry::Action(key) => action_label(key),
            LayoutEntry::Submenu { name, .. } => format!("Submenu: {name}"),
        };
        let button = Button::new(format!("layout-entry-{path:?}"))
            .label(label)
            .selected(self.draft.selected == path)
            .on_click(cx.listener(move |page, _, window, cx| {
                page.select_layout_entry(path.clone(), window, cx);
            }));
        v_flex()
            .flex_none()
            .child(
                div()
                    .p_1()
                    .border_b_1()
                    .border_color(style::indent_line())
                    .child(button),
            )
            .child(v_flex().pl_4().children(children))
    }

    fn render_restore(&self, cx: &mut Context<ConfigPage>) -> impl IntoElement {
        let inactive = self
            .kind
            .actions
            .iter()
            .copied()
            .filter(|key| !has_action(&self.draft.entries, key));
        v_flex()
            .gap_1()
            .child(div().text_color(style::dim_fg()).child("Disabled actions"))
            .child(
                h_flex()
                    .id("disabled-menu-actions")
                    .max_h(style::scaled_px(100.))
                    .overflow_y_scroll()
                    .gap_1()
                    .flex_wrap()
                    .children(inactive.map(|key| {
                        change_button(
                            format!("Restore {}", action_label(key)),
                            Change::Restore(key),
                            true,
                            cx,
                        )
                    })),
            )
    }

    fn render_footer(&self, cx: &mut Context<ConfigPage>) -> Div {
        h_flex()
            .gap_2()
            .child(
                Button::new("save-menu-layout")
                    .primary()
                    .label("Save layout")
                    .on_click(cx.listener(|this, _, window, cx| this.save_menu_layout(window, cx))),
            )
            .child(
                Button::new("cancel-menu-layout")
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_edit(window, cx))),
            )
            .child(change_button("Reset to default", Change::Reset, true, cx))
    }
}

fn change_button(
    label: impl Into<SharedString>,
    change: Change,
    enabled: bool,
    cx: &mut Context<ConfigPage>,
) -> Button {
    let label = label.into();
    Button::new(label.clone())
        .small()
        .label(label)
        .disabled(!enabled)
        .on_click(cx.listener(move |this, _, _, cx| this.change_menu_layout(change, cx)))
}

fn action_label(key: &str) -> String {
    match key {
        "-" => "Separator".into(),
        "sort_all" => "Sort".into(),
        "sort" => "Sort tabs".into(),
        "tools" => "Quick actions".into(),
        _ => key.replace('_', " "),
    }
}

fn has_action(entries: &[LayoutEntry], key: &str) -> bool {
    entries.iter().any(|entry| match entry {
        LayoutEntry::Action(id) => id == key,
        LayoutEntry::Submenu { items, .. } => has_action(items, key),
    })
}

impl Draft {
    fn apply(&mut self, change: Change, name: &str) -> Result<(), String> {
        match change {
            Change::Up => self.move_by(-1),
            Change::Down => self.move_by(1),
            Change::Indent => self.indent(),
            Change::Outdent => self.outdent(),
            Change::Remove => self.remove(),
            Change::AddSeparator => self.add(LayoutEntry::Action("-".into())),
            Change::Restore(key) => self.add(LayoutEntry::Action(key.into())),
            Change::AddSubmenu | Change::Rename => self.name_submenu(change, name)?,
            Change::Reset => unreachable!("reset loads the registered default"),
        }
        Ok(())
    }

    fn current(&self) -> Option<&LayoutEntry> {
        let (&index, parent) = self.selected.split_last()?;
        branch(&self.entries, parent)?.get(index)
    }

    fn name_submenu(&mut self, change: Change, name: &str) -> Result<(), String> {
        if name.is_empty() {
            return Err("Enter a submenu name.".into());
        }
        if matches!(change, Change::AddSubmenu) {
            self.add(LayoutEntry::Submenu {
                name: name.into(),
                items: Vec::new(),
            });
        } else if let Some(LayoutEntry::Submenu { name: title, .. }) = self.selected_mut() {
            *title = name.into();
        }
        Ok(())
    }

    fn selected_mut(&mut self) -> Option<&mut LayoutEntry> {
        let (&index, parent) = self.selected.split_last()?;
        branch_mut(&mut self.entries, parent)?.get_mut(index)
    }

    fn add(&mut self, entry: LayoutEntry) {
        if let Some((&index, parent)) = self.selected.split_last() {
            let siblings = branch_mut(&mut self.entries, parent).expect("selected branch exists");
            siblings.insert(index + 1, entry);
            *self.selected.last_mut().unwrap() = index + 1;
        } else {
            self.selected.push(self.entries.len());
            self.entries.push(entry);
        }
    }

    fn move_by(&mut self, offset: isize) {
        let Some((&index, parent)) = self.selected.split_last() else {
            return;
        };
        let siblings = branch_mut(&mut self.entries, parent).expect("selected branch exists");
        let Some(target) = index
            .checked_add_signed(offset)
            .filter(|&target| target < siblings.len())
        else {
            return;
        };
        siblings.swap(index, target);
        *self.selected.last_mut().unwrap() = target;
    }

    fn remove(&mut self) {
        let Some(index) = self.selected.pop() else {
            return;
        };
        let siblings =
            branch_mut(&mut self.entries, &self.selected).expect("selected branch exists");
        siblings.remove(index);
    }

    fn indent(&mut self) {
        let Some((&index, parent)) = self.selected.split_last() else {
            return;
        };
        let Some(submenu) = index.checked_sub(1) else {
            return;
        };
        let siblings = branch_mut(&mut self.entries, parent).expect("selected branch exists");
        if !matches!(siblings[submenu], LayoutEntry::Submenu { .. }) {
            return;
        }
        let entry = siblings.remove(index);
        let LayoutEntry::Submenu { items, .. } = &mut siblings[submenu] else {
            unreachable!()
        };
        *self.selected.last_mut().unwrap() = submenu;
        self.selected.push(items.len());
        items.push(entry);
    }

    fn outdent(&mut self) {
        let [parent @ .., submenu, index] = self.selected.as_slice() else {
            return;
        };
        let siblings = branch_mut(&mut self.entries, parent).expect("selected branch exists");
        let LayoutEntry::Submenu { items, .. } = &mut siblings[*submenu] else {
            unreachable!()
        };
        let entry = items.remove(*index);
        let target = *submenu + 1;
        siblings.insert(target, entry);
        self.selected.pop();
        *self.selected.last_mut().unwrap() = target;
    }
}

fn branch<'a>(entries: &'a [LayoutEntry], path: &[usize]) -> Option<&'a [LayoutEntry]> {
    let Some((&index, rest)) = path.split_first() else {
        return Some(entries);
    };
    match entries.get(index)? {
        LayoutEntry::Submenu { items, .. } => branch(items, rest),
        _ => None,
    }
}

fn branch_mut<'a>(
    entries: &'a mut Vec<LayoutEntry>,
    path: &[usize],
) -> Option<&'a mut Vec<LayoutEntry>> {
    let Some((&index, rest)) = path.split_first() else {
        return Some(entries);
    };
    match entries.get_mut(index)? {
        LayoutEntry::Submenu { items, .. } => branch_mut(items, rest),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Change, Draft, action_label, has_action};
    use crate::prefs::menu::{LayoutEntry, TAB_LAYOUT, read_layout};

    #[test]
    fn editing_a_menu_groups_reorders_disables_and_restores_actions() {
        let entries = read_layout(TAB_LAYOUT, r#"["pin","duplicate","close"]"#).unwrap();
        let mut draft = Draft {
            entries,
            selected: vec![0],
        };
        draft.apply(Change::AddSubmenu, "Save").unwrap();
        draft.apply(Change::Rename, "Keep").unwrap();
        draft.selected = vec![2];
        draft.apply(Change::Indent, "").unwrap();
        draft.apply(Change::Outdent, "").unwrap();
        draft.apply(Change::Indent, "").unwrap();
        draft.selected = vec![0];
        draft.apply(Change::Remove, "").unwrap();
        assert!(!has_action(&draft.entries, "pin"));
        draft.selected.clear();
        draft.apply(Change::Restore("pin"), "").unwrap();
        draft.apply(Change::AddSeparator, "").unwrap();
        draft.apply(Change::Up, "").unwrap();
        let text = serde_json::to_string(&draft.entries).unwrap();
        assert_eq!(
            text,
            r#"[{"name":"Keep","items":["duplicate"]},"close","-","pin"]"#
        );
        assert!(read_layout(TAB_LAYOUT, &text).is_ok());
    }

    fn draft(selected: Vec<usize>) -> Draft {
        let entries = read_layout(TAB_LAYOUT, r#"["pin","duplicate","close"]"#).unwrap();
        Draft { entries, selected }
    }

    fn layout(draft: &Draft) -> String {
        serde_json::to_string(&draft.entries).unwrap()
    }

    #[test]
    fn current_entry_follows_the_selected_path_into_submenus_only() {
        let entries = read_layout(
            TAB_LAYOUT,
            r#"["pin",{"name":"More","items":["duplicate","close"]}]"#,
        )
        .unwrap();
        let mut draft = Draft {
            entries,
            selected: Vec::new(),
        };
        let current = |draft: &Draft| match draft.current() {
            Some(LayoutEntry::Action(key)) => Some(key.clone()),
            Some(LayoutEntry::Submenu { name, .. }) => Some(format!("[{name}]")),
            None => None,
        };
        assert_eq!(current(&draft), None);
        for (path, expected) in [
            (vec![1], Some("[More]")),
            (vec![1, 1], Some("close")),
            (vec![0], Some("pin")),
            (vec![2], None),
            (vec![1, 2], None),
            (vec![0, 0], None),
        ] {
            draft.selected = path;
            assert_eq!(current(&draft).as_deref(), expected);
        }
    }

    #[test]
    fn action_labels_name_separators_and_renamed_actions() {
        assert_eq!(action_label("-"), "Separator");
        assert_eq!(action_label("sort_all"), "Sort");
        assert_eq!(action_label("move_to_panel"), "move to panel");
    }

    #[test]
    fn added_entries_follow_the_selection_and_become_selected() {
        let mut draft = draft(vec![0]);
        draft.apply(Change::AddSeparator, "").unwrap();
        assert_eq!(draft.selected, [1]);
        assert_eq!(layout(&draft), r#"["pin","-","duplicate","close"]"#);
        assert_eq!(
            draft.apply(Change::AddSubmenu, ""),
            Err("Enter a submenu name.".into())
        );
        assert_eq!(layout(&draft), r#"["pin","-","duplicate","close"]"#);
    }

    #[test]
    fn edits_inside_a_submenu_change_only_that_submenu() {
        let entries = read_layout(
            TAB_LAYOUT,
            r#"["pin",{"name":"More","items":["duplicate","close"]}]"#,
        )
        .unwrap();
        let mut draft = Draft {
            entries,
            selected: vec![1, 0],
        };
        draft.apply(Change::Down, "").unwrap();
        assert_eq!(draft.selected, [1, 1]);
        draft.apply(Change::AddSeparator, "").unwrap();
        assert_eq!(draft.selected, [1, 2]);
        assert_eq!(
            layout(&draft),
            r#"["pin",{"name":"More","items":["close","duplicate","-"]}]"#
        );
        draft.selected = vec![1, 0];
        draft.apply(Change::Remove, "").unwrap();
        assert_eq!(
            layout(&draft),
            r#"["pin",{"name":"More","items":["duplicate","-"]}]"#
        );
    }

    #[test]
    fn moves_stop_at_the_branch_edges_and_keep_the_entry_selected() {
        let mut draft = draft(vec![2]);
        draft.apply(Change::Down, "").unwrap();
        assert_eq!(draft.selected, [2]);
        draft.selected = vec![0];
        draft.apply(Change::Up, "").unwrap();
        draft.apply(Change::Down, "").unwrap();
        assert_eq!(draft.selected, [1]);
        assert_eq!(layout(&draft), r#"["duplicate","pin","close"]"#);
    }

    #[test]
    fn indent_needs_a_submenu_above_and_outdent_places_the_entry_after_it() {
        let mut draft = draft(vec![1]);
        draft.apply(Change::Indent, "").unwrap();
        assert_eq!(draft.selected, [1]);
        assert_eq!(layout(&draft), r#"["pin","duplicate","close"]"#);
        draft.selected = vec![0];
        draft.apply(Change::AddSubmenu, "More").unwrap();
        draft.selected = vec![2];
        draft.apply(Change::Indent, "").unwrap();
        assert_eq!(draft.selected, [1, 0]);
        assert!(has_action(&draft.entries, "duplicate"));
        draft.apply(Change::Outdent, "").unwrap();
        assert_eq!(draft.selected, [2]);
        assert_eq!(
            layout(&draft),
            r#"["pin",{"name":"More","items":[]},"duplicate","close"]"#
        );
    }
}
