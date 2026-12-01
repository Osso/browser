//! Rebindable Sidebery commands and the window state shared with mouse actions.

use std::collections::HashMap;

use gpui_kit::*;

use super::copy_tabs::{TITLES, URLS, named_templates};
use super::sidebar_search::Destination;
use super::tab_menu::{Action, SortKey, Target};
use super::{Browser, SidebarView};
use crate::containers::ContainerId;
use crate::engine::{Command, TabId};
use crate::prefs::shortcut_for_event;
use crate::tabs::{Direction, PanelId, Placement, TabTree, TreeMove};

mod bookmarks;
mod duplicate;
mod panels;
mod selection;
mod tree;

pub(super) use panels::PanelShortcutTarget;

#[derive(Default)]
struct Timeline {
    entries: Vec<TabId>,
    cursor: usize,
}

impl Timeline {
    fn record(&mut self, id: TabId) {
        if self.entries.get(self.cursor) == Some(&id) {
            return;
        }
        self.entries.truncate(self.cursor.saturating_add(1));
        self.entries.push(id);
        self.cursor = self.entries.len() - 1;
    }

    fn step(&mut self, direction: Direction, valid: impl Fn(TabId) -> bool) -> Option<TabId> {
        let mut index = self.cursor;
        while let Some(next) = direction.adjacent(index, self.entries.len(), false) {
            index = next;
            let tab = self.entries[index];
            if valid(tab) {
                self.cursor = index;
                return Some(tab);
            }
        }
        None
    }

    fn flip(&self, active: TabId, valid: impl Fn(TabId) -> bool) -> Option<TabId> {
        self.entries
            .iter()
            .rev()
            .copied()
            .find(|&tab| tab != active && valid(tab))
    }
}

pub(super) struct CommandState {
    pub(super) sidebar_open: bool,
    pub(super) scroll: ListState,
    pub(super) picker_scroll: ScrollHandle,
    shown_panel: Option<PanelShortcutTarget>,
    previous_panel: Option<PanelShortcutTarget>,
    activation: Timeline,
    panel_activation: HashMap<PanelId, Timeline>,
    pub(super) selected_panel: Option<PanelId>,
    pub(super) selected_auxiliary: Option<PanelShortcutTarget>,
    pub(super) selection_locked: bool,
    selection_cursor: Option<TabId>,
    bookmark_cursor: Option<crate::bookmarks::BookmarkId>,
    pub(super) selection_anchor: Option<TabId>,
}

impl Default for CommandState {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            scroll: ListState::new(
                0,
                ListAlignment::Top,
                super::style::scaled_px(super::sidebar::TAB_LIST_OVERDRAW),
            ),
            picker_scroll: ScrollHandle::new(),
            shown_panel: None,
            previous_panel: None,
            activation: Timeline::default(),
            panel_activation: HashMap::new(),
            selected_panel: None,
            selected_auxiliary: None,
            selection_locked: false,
            selection_cursor: None,
            bookmark_cursor: None,
            selection_anchor: None,
        }
    }
}

impl Browser {
    pub(super) fn dispatch_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chord = shortcut_for_event(&event.keystroke);
        let command = self.prefs.borrow().command_for_chord(&chord);
        let Some(command) = command else { return };
        cx.stop_propagation();
        window.prevent_default();
        self.run_sidebar_command(command, window, cx);
    }

    fn run_sidebar_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            "_execute_sidebar_action" => self.toggle_sidebar(cx),
            "next_panel" => self.step_panel(Direction::Next, false, false, window, cx),
            "prev_panel" => self.step_panel(Direction::Previous, false, false, window, cx),
            "loop_panels_forwards" => self.loop_panels(Direction::Next, window, cx),
            "loop_panels_backwards" => self.loop_panels(Direction::Previous, window, cx),
            "switch_to_prev_panel" => self.switch_to_previous_panel(window, cx),
            "open_bookmarks_sub_panel" => self.open_bookmarks_shortcut(window, cx),
            "search" => self.open_sidebar_search(window, cx),
            "new_tab_on_panel" => self.open_panel_tab(
                self.active_panel,
                "keybindings.kbNewTabInPanelPos",
                window,
                cx,
            ),
            _ => self.run_tree_command(command, window, cx),
        }
    }

    fn run_tree_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let placement = match command {
            "new_tab_in_group" => Placement::AfterOpenerBranch(active),
            "new_tab_as_first_child" => Placement::FirstChildOf(active),
            "new_tab_as_last_child" => Placement::LastChildOf(active),
            _ => return self.run_tab_command(command, window, cx),
        };
        self.open_related_tab(active, placement, None, window, cx);
    }

    fn run_selection_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            "activate" => self.activate_sidebar_selection(window, cx),
            "reset_selection" => self.reset_selection_or_search(window, cx),
            "up" => self.step_selection(Direction::Previous, false, cx),
            "down" => self.step_selection(Direction::Next, false, cx),
            "up_shift" => self.step_selection(Direction::Previous, true, cx),
            "down_shift" => self.step_selection(Direction::Next, true, cx),
            "sel_prev_panel" => self.step_panel_selection(Direction::Previous, cx),
            "sel_next_panel" => self.step_panel_selection(Direction::Next, cx),
            "lock_selection" => self.toggle_sidebar_selection_lock(cx),
            "select_all" => self.select_all_sidebar_rows(cx),
            "menu" => self.open_shortcut_menu(window, cx),
            _ => self.run_tab_management(command, window, cx),
        }
    }

    fn run_tab_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.active_panel;
        match command {
            "fold_branch" | "expand_branch" | "toggle_branch" => {
                self.change_branch_folds(command, cx)
            }
            "fold_inact_branches" => self.fold_inactive_branches(cx),
            "activate_prev_active_tab" => {
                self.step_activation(Direction::Previous, false, window, cx)
            }
            "activate_next_active_tab" => self.step_activation(Direction::Next, false, window, cx),
            "activate_panel_prev_active_tab" => {
                self.step_activation(Direction::Previous, true, window, cx)
            }
            "activate_panel_next_active_tab" => {
                self.step_activation(Direction::Next, true, window, cx)
            }
            "activate_prev_active_tab_c" => self.flip_tab(window, cx),
            "switch_to_parent_tab" => self.activate_parent(window, cx),
            "scroll_to_active_panel_top" => self.scroll_panel(Direction::Previous, cx),
            "scroll_to_active_panel_bottom" => self.scroll_panel(Direction::Next, cx),
            "hide_act_panel" => self.hide_tab_panel(panel, window, cx),
            "open_panel_config" => self.open_panel_config(window, cx),
            _ => self.run_selection_command(command, window, cx),
        }
    }

    fn run_tab_management(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let movement = match command {
            "move_tabs_up" => TreeMove::Up,
            "move_tabs_down" => TreeMove::Down,
            "tabs_indent" => TreeMove::Indent,
            "tabs_outdent" => TreeMove::Outdent,
            "move_tabs_to_panel_start" => TreeMove::Start,
            "move_tabs_to_panel_end" => TreeMove::End,
            _ => return self.run_command_family(command, window, cx),
        };
        self.move_command_selection(movement, window, cx);
    }

    fn run_command_family(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = index_suffix(command, "switch_to_panel_") {
            if let Some(destination) = self.numbered_nav_target(index) {
                self.activate_panel_target(destination, window, cx);
            }
        } else if let Some(panel) = self.numbered_panel(command, "move_tabs_to_panel_") {
            self.apply_selected_tab_action(Action::Move(panel), window, cx);
        } else if let Some(index) = index_suffix(command, "switch_to_unpinned_tab_") {
            self.activate_numbered_tab(index, false, window, cx);
        } else if let Some(index) = index_suffix(command, "switch_to_tab_") {
            self.activate_numbered_tab(index, true, window, cx);
        } else {
            self.run_selected_tab_command(command, window, cx);
        }
    }

    fn open_sidebar_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commands.sidebar_open = true;
        self.start_sidebar_search(window, cx);
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.commands.sidebar_open = !self.commands.sidebar_open;
        cx.notify();
    }

    pub(super) fn remember_panel(&mut self, panel: PanelId) {
        if self.active_panel != panel {
            self.commands.scroll.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            });
        }
    }

    pub(super) fn previous_panel_tab(
        &self,
        closing: TabId,
        eligible: impl Fn(TabId) -> bool,
    ) -> Option<TabId> {
        let panel = self.commands.previous_panel?;
        if self.tree.panel(closing) == Some(panel) {
            return None;
        }
        let remembered = self.panel_tabs.get(&panel).copied();
        remembered
            .into_iter()
            .chain(self.tree.recent_in_panel(panel))
            .find(|&id| self.tree.panel(id) == Some(panel) && eligible(id))
    }

    pub(super) fn forget_panel_commands(&mut self, panel: PanelId) {
        if self.commands.previous_panel == Some(PanelShortcutTarget::View(Destination::Tabs(panel)))
        {
            self.commands.previous_panel = None;
        }
        if self.commands.selected_panel == Some(panel) {
            self.commands.selected_panel = None;
        }
    }

    fn numbered_panel(&self, command: &str, prefix: &str) -> Option<PanelId> {
        let index = index_suffix(command, prefix)?;
        self.panel_ids().get(index).copied()
    }

    pub(super) fn remember_shown_panel(&mut self, from: Destination) {
        let target = self.shown_panel_target();
        let previous = self.commands.shown_panel.replace(target);
        let previous = previous.unwrap_or(PanelShortcutTarget::View(from));
        if previous != target {
            self.commands.previous_panel = Some(previous);
        }
    }

    fn switch_to_previous_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.commands.previous_panel else {
            return;
        };
        let exists = match target {
            PanelShortcutTarget::View(Destination::Tabs(panel)) => {
                self.panel_ids().contains(&panel)
            }
            PanelShortcutTarget::Auxiliary(panel, _) => self.auxiliary_panel(panel).is_some(),
            PanelShortcutTarget::View(_) => true,
        };
        if exists && target != self.shown_panel_target() {
            self.activate_panel_target(target, window, cx);
        }
    }

    pub(super) fn hide_tab_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_nav_panel(panel, window, cx);
        cx.notify();
    }

    pub(super) fn open_panel_tab(
        &mut self,
        panel: PanelId,
        position_pref: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placement = match self.prefs.borrow().str(position_pref) {
            "start" => Placement::PanelStart,
            "end" | "btn" => Placement::PanelEnd,
            _ => self.new_tab_placement(),
        };
        self.sidebar_view = SidebarView::Tabs;
        self.open_tab(panel, placement, None, window, cx);
    }

    pub(super) fn open_related_tab(
        &mut self,
        opener: TabId,
        placement: Placement,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.tree.panel(opener) else {
            return;
        };
        let container = self.tabs.get(&opener).and_then(|tab| tab.container.clone());
        self.open_tab_in_container(panel, placement, container, url, window, cx);
    }

    fn open_tab_in_container(
        &mut self,
        panel: PanelId,
        placement: Placement,
        container: Option<ContainerId>,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.engine.allocate_tab_id();
        let Some(surface) = self.add_tab(id, panel, placement, window, cx) else {
            return;
        };
        self.queue_view_open(id, container, surface);
        self.tree.reveal(id);
        self.select_tab(id, window, cx);
        self.scroll_to_new_tab(id);
        if let Some(url) = url.filter(|url| !url.is_empty()) {
            self.load(url, window, cx);
        } else {
            self.toolbar
                .update(cx, |toolbar, cx| toolbar.focus_address(window, cx));
        }
    }

    fn change_branch_folds(&mut self, command: &str, cx: &mut Context<Self>) {
        let previous = self.folded_before_policy_change();
        for tab in self.command_targets() {
            match command {
                "fold_branch" => self.tree.set_folded(tab, true),
                "expand_branch" => self.tree.set_folded(tab, false),
                _ => self.toggle_fold(tab, cx),
            }
        }
        self.schedule_changed_folds(previous, cx);
        self.session_changed(cx);
        cx.notify();
    }

    pub(super) fn fold_inactive_branches(&mut self, cx: &mut Context<Self>) {
        let previous = self.folded_before_policy_change();
        self.tree.fold_inactive(self.active_panel, self.active);
        self.schedule_changed_folds(previous, cx);
        self.session_changed(cx);
        cx.notify();
    }

    pub(super) fn remember_activation(&mut self, id: TabId) {
        self.commands.activation.record(id);
        if let Some(panel) = self.tree.panel(id) {
            self.commands
                .panel_activation
                .entry(panel)
                .or_default()
                .record(id);
        }
    }

    pub(super) fn step_activation(
        &mut self,
        direction: Direction,
        panel_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = if panel_only {
            self.commands
                .panel_activation
                .get_mut(&self.active_panel)
                .and_then(|history| {
                    history.step(direction, |id| {
                        self.tree.panel(id) == Some(self.active_panel)
                    })
                })
        } else {
            self.commands
                .activation
                .step(direction, |id| self.tabs.contains_key(&id))
        };
        if let Some(next) = next {
            self.reveal_and_activate(next, window, cx);
        }
    }

    pub(super) fn flip_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefs = self.prefs.borrow();
        let panel_only = prefs.bool("mouse.tabsSecondClickActPrevPanelOnly");
        let skip_unloaded = prefs.bool("mouse.tabsSecondClickActPrevNoUnload");
        drop(prefs);
        let next = self.commands.activation.flip(self.active, |id| {
            let in_scope = !panel_only || self.tree.panel(id) == Some(self.active_panel);
            let loaded = !skip_unloaded || !self.is_unloaded(id);
            self.tabs.contains_key(&id) && in_scope && loaded
        });
        if let Some(next) = next {
            self.reveal_and_activate(next, window, cx);
        }
    }

    pub(super) fn activate_parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.command_targets().first().copied();
        if let Some(parent) = target.and_then(|id| self.tree.parent(id)) {
            self.reveal_and_activate(parent, window, cx);
        }
    }

    pub(super) fn reveal_and_activate(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tree.reveal(id);
        self.select_tab(id, window, cx);
        self.scroll_to_tab(id, cx);
    }

    fn activate_numbered_tab(
        &mut self,
        index: usize,
        include_local_pins: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.numbered_tab_ids(include_local_pins);
        if let Some(&id) = ids.get(index) {
            self.reveal_and_activate(id, window, cx);
        }
    }

    pub(super) fn scroll_to_tab(&self, id: TabId, cx: &mut Context<Self>) {
        if self.sidebar_search.needle().is_some() {
            self.reveal_filtered_tab(id, cx);
            return;
        }
        if let Some(index) = self
            .tree
            .rows(self.active_panel)
            .iter()
            .position(|row| row.id == id)
        {
            super::sidebar::reveal_tab_list_item(&self.commands.scroll, index);
            cx.notify();
        }
    }

    pub(super) fn toggle_pin(&mut self, tab: TabId, cx: &mut Context<Self>) {
        self.tree.set_pinned(tab, !self.tree.is_pinned(tab));
        self.session_changed(cx);
        cx.notify();
    }

    fn run_selected_tab_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = match command {
            "copy_title" => return self.copy_sidebar_selection(TITLES, cx),
            "copy_url" => return self.copy_sidebar_selection(URLS, cx),
            "duplicate_tabs" => {
                let targets = self.command_targets();
                if targets
                    .first()
                    .is_some_and(|&tab| !self.tree.is_pinned(tab))
                {
                    self.apply_tab_action(Action::Duplicate, &targets, window, cx);
                }
                return;
            }
            "pin_tabs" => {
                let Some(tab) = self.command_targets().first().copied() else {
                    return;
                };
                Action::Pin(!self.tree.is_pinned(tab))
            }
            "edit_title" => Action::EditTitle,
            "flatten_tabs" => Action::Flatten,
            "rm_tab_on_panel" if self.sidebar_destination() == Destination::Bookmarks => {
                return self.delete_bookmark_selection(window, cx);
            }
            "rm_tab_on_panel" => Action::Close,
            "unload_tabs" => Action::Unload,
            _ => return self.run_extra_command(command, window, cx),
        };
        self.apply_selected_tab_action(action, window, cx);
    }

    fn apply_selected_tab_action(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.command_targets();
        self.apply_tab_action(action, &tabs, window, cx);
        cx.notify();
    }

    fn run_extra_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.command_targets();
        match command {
            "group_tabs" | "group_tabs_act" => {
                self.group_tabs(&targets, command == "group_tabs_act", window, cx)
            }
            "sel_tabs_branch" => self.select_descendants(true, cx),
            "sel_child_tabs" => self.select_descendants(false, cx),
            "move_tab_to_active" => self.move_selection_to_active(window, cx),
            "switch_to_last_tab" => self.activate_last_tab(window, cx),
            "switch_to_next_tab" => self.cycle_active_tabs(Direction::Next, window, cx),
            "switch_to_prev_tab" => self.cycle_active_tabs(Direction::Previous, window, cx),
            _ => self.run_scoped_command(command, window, cx),
        }
    }

    fn run_scoped_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = index_suffix(command, "copy_tmplt_") {
            self.copy_with_template(index, cx);
        } else if let Some(sort) = command.strip_prefix("sort_panel_tabs_by_") {
            let ids = self.tree.panel_tab_ids(self.active_panel, false);
            self.sort_command(sort, &ids, Action::SortTree, window, cx);
        } else if let Some(sort) = command.strip_prefix("sort_tabs_by_") {
            let ids = self.command_targets();
            self.sort_command(sort, &ids, Action::Sort, window, cx);
        } else {
            self.run_close_or_unload(command, window, cx);
        }
    }

    fn sort_command(
        &mut self,
        sort: &str,
        ids: &[TabId],
        action: fn(SortKey, bool) -> Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((field, order)) = sort.rsplit_once('_') else {
            return;
        };
        let key = match field {
            "title" => SortKey::Title,
            "url" => SortKey::Url,
            "time" => SortKey::AccessTime,
            _ => return,
        };
        self.apply_tab_action(action(key, order == "des"), ids, window, cx);
        cx.notify();
    }

    fn copy_with_template(&mut self, index: usize, cx: &mut Context<Self>) {
        let template = named_templates(self.prefs.borrow().str("sidebar.copy_templates"))
            .nth(index)
            .map(|(_, template)| template.to_owned());
        if let Some(template) = template {
            self.copy_sidebar_selection(&template, cx);
        }
    }

    fn copy_sidebar_selection(&mut self, template: &str, cx: &mut Context<Self>) {
        let text = match self.sidebar_destination() {
            Destination::Bookmarks => {
                self.format_bookmark_copy(&self.selected_bookmark_ids(), template)
            }
            Destination::Tabs(_) => self.format_copy(&self.command_targets(), template),
            Destination::History => return,
        };
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.reset_sidebar_selection(cx);
        }
    }

    fn move_selection_to_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.tree.panel(self.active) else {
            return;
        };
        if self.tree.is_pinned(self.active) {
            return;
        }
        let target = crate::tabs::Drop {
            panel,
            parent: Some(self.active),
            before: self.tree.children(self.active).next(),
        };
        let ids = self.selected_tabs();
        for id in self.tree.branch_roots(&ids) {
            self.tree.move_branch(id, target);
        }
        self.tree.set_folded(self.active, false);
        self.selection.clear();
        self.finish_tab_move(self.active, window, cx);
    }

    fn activate_last_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(&id) = self.numbered_tab_ids(true).last() {
            self.reveal_and_activate(id, window, cx);
        }
    }

    fn run_close_or_unload(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = PanelCloseScope::from_command(command) else {
            return self.run_unload_command(command, window, cx);
        };
        let targets =
            panel_close_targets(&self.tree, self.sidebar_destination(), self.active, scope);
        if !targets.is_empty() {
            self.close_tabs_without_children(&targets, window, cx);
        }
    }

    fn run_unload_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.active_panel;
        let targets = match command {
            "unload_all_tabs_in_panel" => self.tree.panel_tab_ids(panel, true),
            "unload_other_tabs_in_panel" => self
                .tree
                .panel_tab_ids(panel, true)
                .into_iter()
                .filter(|&id| id != self.active)
                .collect(),
            "unload_folded_tabs_in_panel" => self
                .tree
                .ordered_unpinned(Some(panel), false)
                .into_iter()
                .filter(|&id| self.tree.is_hidden_by_fold(id))
                .collect(),
            "unload_all_tabs_in_inact_panels" => self
                .tree
                .ordered_unpinned(None, false)
                .into_iter()
                .filter(|&id| self.tree.panel(id) != Some(panel))
                .collect(),
            _ => return,
        };
        self.unload_tabs_in_bulk(&targets, window, cx);
        cx.notify();
    }
}

fn index_suffix(command: &str, prefix: &str) -> Option<usize> {
    command.strip_prefix(prefix)?.parse().ok()
}

#[derive(Clone, Copy)]
enum PanelCloseScope {
    Above,
    Below,
    Others,
}

impl PanelCloseScope {
    fn from_command(command: &str) -> Option<Self> {
        match command {
            "rm_tabs_above_in_panel" => Some(Self::Above),
            "rm_tabs_below_in_panel" => Some(Self::Below),
            "rm_tabs_other_in_panel" => Some(Self::Others),
            _ => None,
        }
    }
}

fn panel_close_targets(
    tree: &TabTree,
    shown: Destination,
    active: TabId,
    scope: PanelCloseScope,
) -> Vec<TabId> {
    let Destination::Tabs(panel) = shown else {
        return Vec::new();
    };
    let ids = tree.panel_tab_ids(panel, false);
    let Some(index) = ids.iter().position(|&tab| tab == active) else {
        return Vec::new();
    };
    match scope {
        PanelCloseScope::Above => ids[..index].to_vec(),
        PanelCloseScope::Below => ids[index + 1..].to_vec(),
        PanelCloseScope::Others => ids.into_iter().filter(|&id| id != active).collect(),
    }
}

fn adjacent_destination<T: Copy + Eq>(
    panels: &[T],
    current: T,
    direction: Direction,
    cyclic: bool,
) -> Option<T> {
    let next = match panels.iter().position(|&panel| panel == current) {
        Some(index) => direction.adjacent(index, panels.len(), cyclic),
        None => direction.edge(panels.len()),
    }?;
    panels.get(next).copied()
}

#[cfg(test)]
mod tests {
    use super::{
        Destination, Direction, PanelCloseScope, Placement, TabTree, Timeline, panel_close_targets,
    };

    #[test]
    fn panel_close_scopes_require_a_shown_tab_panel_with_the_active_regular_tab() {
        let mut tree = TabTree::default();
        for (id, panel) in [(10, 0), (20, 0), (30, 0), (40, 1), (50, 0)] {
            tree.insert(id, panel, Placement::PanelEnd);
        }
        tree.set_pinned(50, true);
        for (scope, expected) in [
            (PanelCloseScope::Above, vec![10]),
            (PanelCloseScope::Below, vec![30]),
            (PanelCloseScope::Others, vec![10, 30]),
        ] {
            assert_eq!(
                panel_close_targets(&tree, Destination::Tabs(0), 20, scope),
                expected
            );
            assert!(panel_close_targets(&tree, Destination::Bookmarks, 20, scope).is_empty());
            assert!(panel_close_targets(&tree, Destination::History, 20, scope).is_empty());
            assert!(panel_close_targets(&tree, Destination::Tabs(1), 20, scope).is_empty());
            assert!(panel_close_targets(&tree, Destination::Tabs(0), 50, scope).is_empty());
        }
    }

    #[test]
    fn activation_history_supports_back_and_forward_and_skips_closed_tabs() {
        let mut history = Timeline::default();
        for tab in [10, 20, 30, 40] {
            history.record(tab);
        }
        let valid = |tab| tab != 30;
        assert_eq!(history.step(Direction::Previous, valid), Some(20));
        assert_eq!(history.flip(20, valid), Some(40));
        history.record(20);
        assert_eq!(history.step(Direction::Next, valid), Some(40));
        assert_eq!(history.flip(40, valid), Some(20));
        assert_eq!(history.step(Direction::Previous, valid), Some(20));
        history.record(50);
        assert_eq!(history.step(Direction::Next, valid), None);
        assert_eq!(history.step(Direction::Previous, valid), Some(20));
        assert_eq!(history.step(Direction::Previous, valid), Some(10));
        assert_eq!(history.step(Direction::Previous, valid), None);
    }
}
