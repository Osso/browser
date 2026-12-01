use std::cmp::Ordering;
use std::collections::HashMap;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::*;

use super::{Action, CopyField, SortKey};
use crate::browser::copy_tabs::{TITLES, URLS};
use crate::browser::{Browser, TabState, is_internal_url, style};
use crate::containers::ContainerId;
use crate::engine::{Command, TabId};
use crate::tabs::{ClosedTab, Drop, Placement, TabPosition};

pub(in crate::browser) const GROUP_URL: &str = "about:group";

pub(in crate::browser) struct TitleEdit {
    tab: TabId,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl TabState {
    pub(in crate::browser) fn display_title(&self) -> &SharedString {
        self.custom_title.as_ref().unwrap_or(&self.title)
    }
}

impl Browser {
    pub(in crate::browser) fn apply_tab_action(
        &mut self,
        action: Action,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_content(window, cx);
        match action {
            Action::Undo => self.undo_close(window, cx),
            Action::Mute(muted) => self.mute_tabs(ids, muted, cx),
            Action::Reload => self.reload_tabs(ids, window, cx),
            Action::Bookmark => self.bookmark_tabs(ids, window, cx),
            Action::Move(panel) => self.move_menu_tabs(ids, panel, window, cx),
            Action::MoveToNewPanel => self.create_panel_popup(ids.to_vec(), window, cx),
            Action::NewPanel => self.create_panel_popup(Vec::new(), window, cx),
            Action::EditPanel(panel) => self.edit_panel_popup(panel, window, cx),
            Action::RemovePanel(panel) => self.remove_panel_popup(panel, window, cx),
            Action::MoveToNewWindow => self.move_tabs_to_new_window(ids, window, cx),
            Action::ChooseWindow => self.open_window_picker(ids, window, cx),
            Action::SetContainer(destination) => {
                self.reopen_menu_tabs(ids, destination, window, cx)
            }
            Action::Color(color) => self.color_tabs(ids, color),
            Action::Sort(key, reverse) => self.sort_tabs(ids, key, reverse),
            Action::Pin(pinned) => {
                self.pin_tabs(ids, pinned);
                self.fill_empty_panels(window, cx);
            }
            Action::Duplicate => self.duplicate_tabs(ids, window, cx),
            Action::Unload => self.unload_tabs(ids, window, cx),
            Action::Copy(field) => self.copy_tabs(ids, field, cx),
            Action::EditTitle => self.start_title_edit(ids, window, cx),
            Action::Group => self.group_tabs(ids, true, window, cx),
            Action::Flatten => self.tree.flatten(ids),
            Action::Close => self.close_menu_tabs(ids, window, cx),
            Action::SelectAll(panel) => self.select_all_panel_tabs(panel, window, cx),
            Action::Collapse(panel) => self.tree.collapse_inactive(panel, self.active),
            Action::CloseDuplicates => self.close_panel_duplicates(ids, window, cx),
            Action::HidePanel(panel) => self.hide_nav_panel(panel, window, cx),
        }
        self.session_changed(cx);
    }

    pub(in crate::browser) fn remember_closed_tabs(&mut self, ids: &[TabId]) {
        for &id in ids.iter().rev() {
            let Some(position) = self.tree.position(id) else {
                continue;
            };
            let Some(state) = self.tabs.get(&id) else {
                continue;
            };
            self.closed_tabs.push(
                id,
                ClosedTab {
                    url: state.url.clone(),
                    container: state.container.clone(),
                    position,
                },
            );
        }
    }

    pub(in crate::browser) fn undo_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((old_id, closed)) = self.closed_tabs.pop() else {
            return;
        };
        if let Some(id) = self.reopen_closed_tab(old_id, closed, window, cx) {
            self.select_tab(id, window, cx);
        }
    }

    pub(in crate::browser) fn restore_closed_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut restored = HashMap::new();
        for &old_id in ids {
            let Some(mut closed) = self.closed_tabs.take(old_id) else {
                continue;
            };
            closed.position.remap_parent(&restored);
            if let Some(id) = self.reopen_closed_tab(old_id, closed, window, cx) {
                restored.insert(old_id, id);
            }
        }
        if let Some(id) = ids.iter().find_map(|id| restored.get(id).copied()) {
            self.select_tab(id, window, cx);
        }
    }

    fn reopen_closed_tab(
        &mut self,
        old_id: TabId,
        closed: ClosedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let restored = self.open_positioned_tab(&closed, window, cx);
        if restored.is_none() {
            self.closed_tabs.push(old_id, closed);
        }
        restored
    }

    fn open_positioned_tab(
        &mut self,
        source: &ClosedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let mut position = source.position;
        if !self.panel_exists(position.panel) {
            position.panel = self.active_panel;
        }
        let id = self.open_menu_tab(position, source.container.clone(), window, cx)?;
        if !source.url.is_empty() {
            self.load_tab_url(id, &source.url, window, cx);
        }
        Some(id)
    }

    fn open_menu_tab(
        &mut self,
        position: TabPosition,
        container: Option<ContainerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let id = self.engine.allocate_tab_id();
        let surface = self.add_tab(id, position.panel, Placement::PanelEnd, window, cx)?;
        self.tree.place_tab(id, position);
        self.update_tab(id, |state| state.container = container.clone());
        self.engine.send(Command::Open {
            window: self.window_controls.id,
            tab: id,
            container,
            surface,
        });
        Some(id)
    }

    fn duplicate_tabs(&mut self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        for &id in ids {
            let Some(position) = self.tree.position(id) else {
                continue;
            };
            let Some(state) = self.tabs.get(&id) else {
                continue;
            };
            let source = ClosedTab {
                url: state.url.clone(),
                container: state.container.clone(),
                position: position.after(),
            };
            self.open_positioned_tab(&source, window, cx);
        }
    }

    fn pin_tabs(&mut self, ids: &[TabId], pinned: bool) {
        // Unpin inserts at the panel start, so visit the selected tiles in reverse.
        if pinned {
            ids.iter().for_each(|&id| self.tree.set_pinned(id, true));
        } else {
            ids.iter()
                .rev()
                .for_each(|&id| self.tree.set_pinned(id, false));
        }
        self.selection.clear();
    }

    fn move_menu_tabs(
        &mut self,
        ids: &[TabId],
        panel: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for id in self.tree.branch_roots(ids) {
            self.move_tab_to_panel(id, panel, window, cx);
        }
        self.selection.clear();
    }

    fn reopen_menu_tabs(
        &mut self,
        ids: &[TabId],
        container: Option<ContainerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for &tab in ids {
            if self.is_internal_tab(tab) {
                continue;
            }
            if !self.set_unopened_container(tab, container.clone(), cx) {
                self.engine
                    .send(Command::SetContainer(tab, container.clone()));
            }
            self.wake_tab(tab, window, cx);
        }
    }

    fn color_tabs(&mut self, ids: &[TabId], color: Option<u32>) {
        for &id in ids {
            self.update_tab(id, |state| state.color = color);
        }
    }

    fn sort_tabs(&mut self, ids: &[TabId], key: SortKey, reverse: bool) {
        let tabs = &self.tabs;
        self.tree.sort_branches(ids, |left, right| {
            compare_tabs(&tabs[&left], &tabs[&right], key, reverse)
        });
    }

    pub(in crate::browser) fn mute_tabs(
        &mut self,
        ids: &[TabId],
        muted: bool,
        cx: &mut Context<Self>,
    ) {
        for &id in ids {
            self.set_tab_muted(id, muted, cx);
        }
    }

    pub(super) fn reload_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for &id in ids {
            if !self.is_internal_tab(id) && !self.wake_tab(id, window, cx) {
                self.engine.send(Command::Reload(id));
            }
        }
    }

    fn copy_tabs(&self, ids: &[TabId], field: CopyField, cx: &mut Context<Self>) {
        let template = match field {
            CopyField::Url => URLS,
            CopyField::Title => TITLES,
        };
        let text = self.format_copy(ids, template);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(in crate::browser) fn close_menu_tabs(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let close_branches = self.prefs.borrow().bool("tabs.close_folded_branch");
        self.close_tab_targets(ids, close_branches, window, cx);
    }

    pub(in crate::browser) fn close_tab_targets(
        &mut self,
        ids: &[TabId],
        close_branches: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (roots, doomed) = self.tree.close_targets(ids, close_branches);
        let labels =
            self.closed_notice_labels(self.tree.ordered_ids().filter(|id| doomed.contains(id)));
        let successor = self
            .tree
            .successor(self.active, self.active_panel, |id| !doomed.contains(&id));
        for id in roots.into_iter().rev() {
            if let Some(plan) = self.tree.plan_close(id, close_branches) {
                self.retire_closed_tabs(plan, cx);
            }
        }
        self.selection.clear();
        self.show_close_notice(labels, cx);
        self.activate_after_close(successor, window, cx);
        self.fill_empty_panels(window, cx);
    }

    fn start_title_edit(&mut self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        let Some((&tab, rest)) = ids.split_first() else {
            return;
        };
        let Some(state) = self.tabs.get(&tab) else {
            return;
        };
        let title = state.display_title().clone();
        let input = cx.new(|cx| InputState::new(window, cx));
        let rest = rest.to_vec();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_title_edit(&rest, window, cx);
                }
            },
        );
        self.title_edit = Some(TitleEdit {
            tab,
            input: input.clone(),
            _subscription: subscription,
        });
        input.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn save_title_edit(&mut self, rest: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.title_edit.take() else {
            return;
        };
        let value = edit.input.read(cx).value();
        let title = (!value.trim().is_empty()).then(|| SharedString::from(value.trim().to_owned()));
        for tab in std::iter::once(edit.tab).chain(rest.iter().copied()) {
            self.update_tab(tab, |state| state.custom_title = title.clone());
        }
        self.focus_content(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    pub(in crate::browser) fn render_title_edit(&self, id: TabId) -> Option<Input> {
        let editor = self.title_edit.as_ref().filter(|edit| edit.tab == id)?;
        Some(
            Input::new(&editor.input)
                .xsmall()
                .appearance(false)
                .h_full(),
        )
    }

    pub(in crate::browser) fn group_tabs(
        &mut self,
        ids: &[TabId],
        activate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let roots = self.tree.branch_roots(ids);
        let Some(&first) = roots.first() else { return };
        let Some(position) = self.tree.position(first) else {
            return;
        };
        let Some(container) = self.tabs.get(&first).map(|state| state.container.clone()) else {
            return;
        };
        let Some(group) = self.open_menu_tab(position, container, window, cx) else {
            return;
        };
        let target = Drop {
            panel: position.panel,
            parent: Some(group),
            before: None,
        };
        for id in roots {
            self.tree.move_branch(id, target);
        }
        self.load_tab_url(group, GROUP_URL, window, cx);
        if activate {
            self.select_tab(group, window, cx);
        }
        self.selection.clear();
    }

    pub(in crate::browser) fn render_group_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("tab-group-page")
            .track_focus(&self.group_focus)
            .size_full()
            .overflow_y_scroll()
            .bg(style::frame_bg())
            .text_color(style::toolbar_fg())
            .p_6()
            .gap_2()
            .child(div().text_xl().child("Tab group"))
            .children(
                self.tree
                    .children(self.active)
                    .filter_map(|id| self.render_group_child(id, cx)),
            )
    }

    fn render_group_child(&self, id: TabId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let state = self.tabs.get(&id)?;
        Some(
            div()
                .id(("group-child", id as usize))
                .px_3()
                .py_2()
                .rounded(px(style::RADIUS))
                .child(state.display_title().clone())
                .hover(|row| row.bg(style::hover_overlay()))
                .on_click(cx.listener(move |this, _, window, cx| this.select_tab(id, window, cx))),
        )
    }

    pub(in crate::browser) fn load_tab_url(
        &mut self,
        id: TabId,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_internal_url(url) {
            let title = if url == GROUP_URL { "Tab group" } else { url };
            self.update_tab(id, |state| {
                state.title = title.to_owned().into();
                state.favicon = None;
                state.loading = false;
            });
        } else {
            self.engine.send(Command::Load {
                tab: id,
                url: url.to_owned(),
            });
        }
        self.update_uri(id, url.to_owned(), window, cx);
    }
}

fn compare_tabs(left: &TabState, right: &TabState, key: SortKey, reverse: bool) -> Ordering {
    let groups_first = (right.url == GROUP_URL).cmp(&(left.url == GROUP_URL));
    if groups_first != Ordering::Equal {
        return groups_first;
    }
    let order = match key {
        SortKey::Title => left
            .display_title()
            .to_lowercase()
            .cmp(&right.display_title().to_lowercase()),
        SortKey::Url => left.url.cmp(&right.url),
        SortKey::AccessTime => left.accessed.cmp(&right.accessed),
    };
    if reverse { order.reverse() } else { order }
}
