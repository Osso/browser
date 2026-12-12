//! Rebindable Sidebery commands and the window state shared with mouse actions.

use std::collections::HashMap;

use gpui_kit::*;

use super::copy_tabs::{TITLES, URLS, named_templates};
use super::sidebar_search::Destination;
use super::tab_menu::{Action, SortKey, Target};
use super::{Browser, SidebarView};
use crate::engine::{Command, TabId};
use crate::prefs::shortcut_for_event;
use crate::tabs::{Direction, PanelId, PinSlot, Placement, TabTree, TreeMove};

#[cfg(feature = "bookmarks")]
mod bookmarks;
mod duplicate;
mod folds;
mod group;
#[cfg(any(feature = "bookmarks", feature = "history"))]
mod links;
#[cfg(feature = "panels")]
mod panels;
mod scopes;
mod selection;
mod tree;

use crate::panel_layout::AuxiliaryPanelKind;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::browser) enum PanelShortcutTarget {
    View(Destination),
    Auxiliary(PanelId, AuxiliaryPanelKind),
}

impl PanelShortcutTarget {
    pub(in crate::browser) fn destination(self) -> Destination {
        match self {
            Self::View(view) => view,
            #[cfg(feature = "bookmarks")]
            Self::Auxiliary(_, AuxiliaryPanelKind::Bookmarks) => Destination::Bookmarks,
            #[cfg(not(feature = "bookmarks"))]
            Self::Auxiliary(_, AuxiliaryPanelKind::Bookmarks) => {
                unreachable!("bookmark panels are omitted without the bookmarks feature")
            }
            Self::Auxiliary(_, AuxiliaryPanelKind::History) => Destination::History,
        }
    }
}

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
    #[cfg(feature = "panels")]
    pub(super) picker_scroll: ScrollHandle,
    #[cfg(feature = "panels")]
    shown_panel: Option<PanelShortcutTarget>,
    #[cfg(feature = "panels")]
    previous_shown_panel: Option<PanelShortcutTarget>,
    previous_tab_panel: Option<PanelId>,
    activation: Timeline,
    panel_activation: HashMap<PanelId, Timeline>,
    pub(super) selected_panel: Option<PanelId>,
    pub(super) selected_auxiliary: Option<PanelShortcutTarget>,
    pub(super) selection_locked: bool,
    selection_reset_after: Option<std::time::Instant>,
    selection_cursor: Option<TabId>,
    #[cfg(feature = "bookmarks")]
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
            #[cfg(feature = "panels")]
            picker_scroll: ScrollHandle::new(),
            #[cfg(feature = "panels")]
            shown_panel: None,
            #[cfg(feature = "panels")]
            previous_shown_panel: None,
            previous_tab_panel: None,
            activation: Timeline::default(),
            panel_activation: HashMap::new(),
            selected_panel: None,
            selected_auxiliary: None,
            selection_locked: false,
            selection_reset_after: None,
            selection_cursor: None,
            #[cfg(feature = "bookmarks")]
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
            #[cfg(feature = "panels")]
            "next_panel" => self.step_panel(Direction::Next, false, false, window, cx),
            #[cfg(feature = "panels")]
            "prev_panel" => self.step_panel(Direction::Previous, false, false, window, cx),
            #[cfg(feature = "panels")]
            "loop_panels_forwards" => self.loop_panels(Direction::Next, window, cx),
            #[cfg(feature = "panels")]
            "loop_panels_backwards" => self.loop_panels(Direction::Previous, window, cx),
            #[cfg(feature = "panels")]
            "switch_to_prev_panel" => self.switch_to_previous_panel(window, cx),
            #[cfg(all(feature = "bookmarks", feature = "panels"))]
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
            #[cfg(feature = "panels")]
            "sel_prev_panel" => self.step_panel_selection(Direction::Previous, cx),
            #[cfg(feature = "panels")]
            "sel_next_panel" => self.step_panel_selection(Direction::Next, cx),
            "lock_selection" => self.toggle_sidebar_selection_lock(cx),
            "select_all" => self.select_all_sidebar_rows(cx),
            "menu" => self.open_shortcut_menu(window, cx),
            _ => self.run_tab_management(command, window, cx),
        }
    }

    fn run_tab_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            "fold_branch" | "expand_branch" | "toggle_branch" => {
                self.change_branch_folds(command, window, cx)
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
            "switch_to_parent_tab" => {
                let auxiliary_selection =
                    !matches!(self.sidebar_destination(), Destination::Tabs(_))
                        && self.selection_count(cx) != 0;
                if !auxiliary_selection {
                    self.activate_parent(window, cx);
                }
            }
            #[cfg(feature = "panels")]
            "scroll_to_active_panel_top" => self.scroll_panel(Direction::Previous, cx),
            #[cfg(feature = "panels")]
            "scroll_to_active_panel_bottom" => self.scroll_panel(Direction::Next, cx),
            #[cfg(feature = "panels")]
            "hide_act_panel" => self.hide_selected_panel(window, cx),
            #[cfg(feature = "panels")]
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
        #[cfg(feature = "panels")]
        if let Some(index) = index_suffix(command, "switch_to_panel_") {
            if let Some(destination) = self.numbered_nav_target(index) {
                self.activate_panel_target(destination, window, cx);
            }
            return;
        }
        #[cfg(feature = "panels")]
        if let Some(panel) = self.numbered_panel(command, "move_tabs_to_panel_") {
            self.move_numbered_selection(panel, window, cx);
            return;
        }
        if let Some(index) = index_suffix(command, "switch_to_unpinned_tab_") {
            self.activate_numbered_tab(index, false, window, cx);
        } else if let Some(index) = index_suffix(command, "switch_to_tab_") {
            self.activate_numbered_tab(index, true, window, cx);
        } else {
            self.run_selected_tab_command(command, window, cx);
        }
    }

    pub(in crate::browser) fn shown_tab_list(&self) -> &ListState {
        if self.sidebar_search.needle().is_some() {
            &self.sidebar_search.tab_list
        } else {
            &self.commands.scroll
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
            if self.sidebar_view == SidebarView::Tabs {
                self.commands.previous_tab_panel = Some(self.active_panel);
            }
            self.commands.scroll.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            });
        }
    }

    pub(super) fn remember_tab_panel_before_auxiliary(&mut self) {
        if self.active_auxiliary.is_some() {
            self.commands.previous_tab_panel = Some(self.active_panel);
        }
    }

    pub(super) fn previous_panel_tab(
        &self,
        closing: TabId,
        eligible: impl Fn(TabId) -> bool,
    ) -> Option<TabId> {
        let panel = self.commands.previous_tab_panel?;
        if self.tree.panel(closing) == Some(panel) {
            return None;
        }
        let remembered = self.panel_tabs.get(&panel).copied();
        remembered
            .filter(|&id| self.tree.panel(id) == Some(panel) && eligible(id))
            .or_else(|| self.tree.recent_in_panel(panel).find(|&id| eligible(id)))
    }

    #[cfg(feature = "panels")]
    pub(super) fn forget_panel_commands(&mut self, panel: PanelId) {
        let target = PanelShortcutTarget::View(Destination::Tabs(panel));
        if self.commands.previous_shown_panel == Some(target) {
            self.commands.previous_shown_panel = None;
        }
        if self.commands.previous_tab_panel == Some(panel) {
            self.commands.previous_tab_panel = None;
        }
        if self.commands.selected_panel == Some(panel) {
            self.commands.selected_panel = None;
        }
    }

    #[cfg(feature = "panels")]
    fn numbered_panel(&self, command: &str, prefix: &str) -> Option<PanelId> {
        let index = index_suffix(command, prefix)?;
        self.panel_ids().get(index).copied()
    }

    #[cfg(feature = "panels")]
    pub(super) fn remember_shown_panel(&mut self, from: Destination) {
        let target = self.shown_panel_target();
        let previous = self.commands.shown_panel.replace(target);
        let previous = previous.unwrap_or(PanelShortcutTarget::View(from));
        if previous != target {
            self.commands.previous_shown_panel = Some(previous);
        }
    }

    #[cfg(feature = "panels")]
    fn switch_to_previous_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.commands.previous_shown_panel else {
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

    #[cfg(feature = "panels")]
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
            "end" => Placement::PanelEnd,
            "btn" => self.new_tab_button_placement(),
            _ => self.new_tab_placement(),
        };
        #[cfg(feature = "panels")]
        {
            self.hidden_panels_open = false;
        }
        if self.sidebar_view != SidebarView::Tabs {
            self.show_sidebar_view(SidebarView::Tabs, window, cx);
        }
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
        let pinned_sibling =
            matches!(placement, Placement::AfterOpenerBranch(_)) && self.tree.is_pinned(opener);
        let id = self.engine.allocate_tab_id();
        let Some(surface) = self.add_tab(id, panel, placement, window, cx) else {
            return;
        };
        if pinned_sibling {
            self.tree.pin_at(&[id], PinSlot::After(opener));
            self.refresh_idle_sleep_tabs([id], cx);
        }
        self.queue_view_open(id, container, surface);
        self.activate_new_related_tab(id, url, window, cx);
    }

    fn activate_new_related_tab(
        &mut self,
        id: TabId,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    #[cfg(feature = "panels")]
    pub(super) fn previous_window_activation(&self) -> Option<TabId> {
        self.commands
            .activation
            .flip(self.active, |id| self.tabs.contains_key(&id))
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
        if !self.prefs.borrow().bool("tabs.tree") {
            return;
        }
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
        if let Some(index) = self.tree.visible_row_index(self.active_panel, id) {
            super::sidebar::reveal_tab_list_item(&self.commands.scroll, index);
            cx.notify();
        }
    }

    pub(super) fn toggle_pin(&mut self, tab: TabId, cx: &mut Context<Self>) {
        self.tree.set_pinned(tab, !self.tree.is_pinned(tab));
        self.refresh_idle_sleep_tabs([tab], cx);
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
                    self.duplicate_exact_tabs(&targets, window, cx);
                }
                return;
            }
            "pin_tabs" => {
                let Some(tab) = self.command_targets().first().copied() else {
                    return;
                };
                Action::Pin(!self.tree.is_pinned(tab))
            }
            "edit_title" => return self.edit_command_titles(window, cx),
            "flatten_tabs" => {
                self.tree.flatten_command_tabs(&self.command_targets());
                self.session_changed(cx);
                cx.notify();
                return;
            }
            "rm_tab_on_panel" => return self.remove_sidebar_selection(window, cx),
            "unload_tabs" => Action::Unload,
            _ => return self.run_extra_command(command, window, cx),
        };
        self.apply_selected_tab_action(action, window, cx);
    }

    fn remove_sidebar_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_destination().is_some() {
            self.reset_sidebar_selection(cx);
            return;
        }
        if self.selection_count(cx) == 0 {
            self.apply_tab_action(Action::Close, &[self.active], window, cx);
            return;
        }
        match self.sidebar_destination() {
            #[cfg(feature = "bookmarks")]
            Destination::Bookmarks => self.delete_bookmark_selection(window, cx),
            Destination::Tabs(_) => {
                self.apply_tab_action(Action::Close, &self.shown_tab_targets(), window, cx);
                cx.notify();
            }
            Destination::History => self.reset_sidebar_selection(cx),
        }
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
                self.group_from_shortcut(&targets, command == "group_tabs_act", window, cx)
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
        #[cfg(feature = "bookmarks")]
        let text = {
            let bookmarks = if self.sidebar_destination() == Destination::Bookmarks {
                self.selected_bookmark_ids()
            } else {
                Vec::new()
            };
            if bookmarks.is_empty() {
                self.format_copy(&self.command_targets(), template)
            } else {
                self.format_bookmark_copy(&bookmarks, template)
            }
        };
        #[cfg(not(feature = "bookmarks"))]
        let text = self.format_copy(&self.command_targets(), template);
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        #[cfg(feature = "bookmarks")]
        if !self.selected_tabs().is_empty() {
            self.reset_sidebar_selection(cx);
        }
        #[cfg(not(feature = "bookmarks"))]
        if !self.selected_tabs().is_empty() {
            self.reset_sidebar_selection(cx);
        }
    }

    fn activate_last_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(&id) = self.numbered_tab_ids(true).last() {
            self.reveal_and_activate(id, window, cx);
        }
    }
}

fn index_suffix(command: &str, prefix: &str) -> Option<usize> {
    command.strip_prefix(prefix)?.parse().ok()
}

#[cfg(any(test, feature = "panels"))]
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
    use super::{Direction, Timeline, adjacent_destination, index_suffix};

    #[test]
    fn numbered_commands_parse_only_a_whole_number_after_their_prefix() {
        assert_eq!(index_suffix("switch_to_tab_12", "switch_to_tab_"), Some(12));
        assert_eq!(index_suffix("switch_to_tab_0", "switch_to_tab_"), Some(0));
        assert_eq!(index_suffix("switch_to_tab_", "switch_to_tab_"), None);
        assert_eq!(index_suffix("switch_to_tab_2x", "switch_to_tab_"), None);
        assert_eq!(index_suffix("switch_to_panel_3", "switch_to_tab_"), None);
    }

    #[test]
    fn panel_steps_start_from_the_current_panel_or_enter_at_an_edge() {
        let panels = [4, 7, 9];
        let step =
            |current, direction, cyclic| adjacent_destination(&panels, current, direction, cyclic);
        assert_eq!(step(7, Direction::Next, false), Some(9));
        assert_eq!(step(7, Direction::Previous, false), Some(4));
        assert_eq!(step(9, Direction::Next, false), None);
        assert_eq!(step(9, Direction::Next, true), Some(4));
        // A current panel outside the list (e.g. hidden) enters at the edge.
        assert_eq!(step(5, Direction::Next, false), Some(4));
        assert_eq!(step(5, Direction::Previous, false), Some(9));
        assert_eq!(
            adjacent_destination(&[] as &[u32], 1, Direction::Next, true),
            None
        );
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
