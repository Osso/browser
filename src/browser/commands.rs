//! Rebindable Sidebery commands and the window state shared with mouse actions.

use std::cmp::Reverse;
use std::collections::HashMap;

use gpui_kit::*;

use super::{Browser, CONFIG_URL, PANELS, SidebarView};
use crate::containers::ContainerId;
use crate::engine::{Command, TabId};
use crate::prefs::shortcut_for_event;
use crate::tabs::{Direction, PanelId, Placement, TreeMove};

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
        self.entries[..self.cursor.min(self.entries.len())]
            .iter()
            .rev()
            .copied()
            .find(|&tab| tab != active && valid(tab))
    }
}

pub(super) struct CommandState {
    pub(super) sidebar_open: bool,
    pub(super) scroll: ScrollHandle,
    previous_panel: Option<PanelId>,
    activation: Timeline,
    panel_activation: HashMap<PanelId, Timeline>,
    activation_serial: u64,
    last_activation: HashMap<TabId, u64>,
}

impl Default for CommandState {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            scroll: ScrollHandle::new(),
            previous_panel: None,
            activation: Timeline::default(),
            panel_activation: HashMap::new(),
            activation_serial: 0,
            last_activation: HashMap::new(),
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
            "new_tab_on_panel" => self.open_panel_tab(
                self.active_panel,
                "keybindings.kbNewTabInPanelPos",
                window,
                cx,
            ),
            "new_tab_in_group" => self.open_related_tab(
                self.active,
                Placement::AfterOpenerBranch(self.active),
                None,
                window,
                cx,
            ),
            "new_tab_as_first_child" => self.open_related_tab(
                self.active,
                Placement::FirstChildOf(self.active),
                None,
                window,
                cx,
            ),
            "new_tab_as_last_child" => self.open_related_tab(
                self.active,
                Placement::LastChildOf(self.active),
                None,
                window,
                cx,
            ),
            _ => self.run_tab_command(command, window, cx),
        }
    }

    fn run_tab_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active;
        let panel = self.active_panel;
        match command {
            "fold_branch" => self.set_command_fold(tab, true, cx),
            "expand_branch" => self.set_command_fold(tab, false, cx),
            "toggle_branch" => self.toggle_fold(tab, cx),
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
            "activate_prev_active_tab_c" => self.flip_tab(false, window, cx),
            "switch_to_parent_tab" => self.activate_parent(window, cx),
            "scroll_to_active_panel_top" => self.scroll_panel(Direction::Previous, cx),
            "scroll_to_active_panel_bottom" => self.scroll_panel(Direction::Next, cx),
            "duplicate_tabs" => self.duplicate_tab(tab, false, window, cx),
            "pin_tabs" => self.toggle_pin(tab, cx),
            "hide_act_panel" => self.hide_tab_panel(panel, window, cx),
            "open_panel_config" => self.open_panel_config(window, cx),
            _ => self.run_tab_management(command, window, cx),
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
        if self.tree.reposition(self.active, movement) {
            self.tree.reveal(self.active);
            self.finish_tab_move(self.active, window, cx);
        }
    }

    fn run_command_family(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = index_suffix(command, "switch_to_panel_") {
            if panel < PANELS.len() {
                self.select_panel(panel, window, cx);
            }
        } else if let Some(panel) = index_suffix(command, "move_tabs_to_panel_") {
            if panel < PANELS.len() {
                self.move_tab_to_panel(self.active, panel, window, cx);
            }
        } else if let Some(index) = index_suffix(command, "switch_to_unpinned_tab_") {
            self.activate_numbered_tab(index, window, cx);
        } else if let Some(sort) = command.strip_prefix("sort_panel_tabs_by_") {
            self.sort_tab_panel(sort, cx);
        } else {
            self.copy_tab(command, cx);
        }
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.commands.sidebar_open = !self.commands.sidebar_open;
        cx.notify();
    }

    pub(super) fn remember_panel(&mut self, panel: PanelId) {
        if self.active_panel != panel {
            self.commands.previous_panel = Some(self.active_panel);
            self.commands.scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    fn switch_to_previous_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.commands.previous_panel {
            self.select_panel(panel, window, cx);
        }
    }

    pub(super) fn step_panel(
        &mut self,
        direction: Direction,
        shown_only: bool,
        cyclic: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut panels: Vec<_> = (0..PANELS.len())
            .filter(|&panel| self.panel_shown(panel))
            .collect();
        if !shown_only {
            panels.extend((0..PANELS.len()).filter(|&panel| !self.panel_shown(panel)));
        }
        let Some(index) = panels.iter().position(|&panel| panel == self.active_panel) else {
            return;
        };
        if let Some(next) = direction.adjacent(index, panels.len(), cyclic) {
            self.select_panel(panels[next], window, cx);
        }
    }

    fn loop_panels(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let shown_only = self
            .prefs
            .borrow()
            .bool("keybindings.loopPanelsIgnoreHidden");
        self.step_panel(direction, shown_only, true, window, cx);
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
        self.engine.send(Command::Open {
            tab: id,
            container,
            surface,
        });
        self.tree.reveal(id);
        self.select_tab(id, window, cx);
        if let Some(url) = url.filter(|url| !url.is_empty()) {
            self.load(url, window, cx);
        } else {
            self.toolbar
                .update(cx, |toolbar, cx| toolbar.focus_address(window, cx));
        }
    }

    pub(super) fn duplicate_tab(
        &mut self,
        id: TabId,
        as_child: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(&id) else {
            return;
        };
        let placement = if as_child {
            Placement::LastChildOf(id)
        } else {
            Placement::AfterOpenerBranch(id)
        };
        self.open_related_tab(id, placement, Some(tab.url.clone()), window, cx);
    }

    pub(super) fn set_command_fold(&mut self, id: TabId, folded: bool, cx: &mut Context<Self>) {
        self.tree.set_folded(id, folded);
        cx.notify();
    }

    pub(super) fn fold_inactive_branches(&mut self, cx: &mut Context<Self>) {
        self.tree.fold_inactive(self.active_panel, self.active);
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
        self.commands.activation_serial += 1;
        self.commands
            .last_activation
            .insert(id, self.commands.activation_serial);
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

    pub(super) fn flip_tab(
        &mut self,
        panel_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self.commands.activation.flip(self.active, |id| {
            self.tabs.contains_key(&id)
                && (!panel_only || self.tree.panel(id) == Some(self.active_panel))
        });
        if let Some(next) = next {
            self.reveal_and_activate(next, window, cx);
        }
    }

    pub(super) fn activate_parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.tree.parent(self.active) {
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

    fn activate_numbered_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.tree.ordered_unpinned(Some(self.active_panel), true);
        if let Some(&id) = ids.get(index) {
            self.reveal_and_activate(id, window, cx);
        }
    }

    pub(super) fn scroll_to_tab(&self, id: TabId, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tree
            .rows(self.active_panel)
            .iter()
            .position(|row| row.id == id)
        {
            self.commands.scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    pub(super) fn scroll_panel(&self, direction: Direction, cx: &mut Context<Self>) {
        match direction {
            Direction::Previous => self.commands.scroll.set_offset(point(px(0.), px(0.))),
            Direction::Next => self.commands.scroll.scroll_to_bottom(),
        }
        cx.notify();
    }

    pub(super) fn toggle_pin(&mut self, tab: TabId, cx: &mut Context<Self>) {
        self.tree.set_pinned(tab, !self.tree.is_pinned(tab));
        cx.notify();
    }

    fn open_panel_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = crate::prefs::PANEL_CONTAINER_PREFS[self.active_panel];
        self.open_config(window, cx);
        self.config_page
            .update(cx, |config, cx| config.filter_to(key, window, cx));
    }

    fn sort_tab_panel(&mut self, sort: &str, cx: &mut Context<Self>) {
        let Some((field, order)) = sort.rsplit_once('_') else {
            return;
        };
        let tabs = &self.tabs;
        let last = &self.commands.last_activation;
        let key = |id| match field {
            "title" => tabs
                .get(&id)
                .map(|tab| tab.title.to_lowercase())
                .unwrap_or_default(),
            "url" => tabs
                .get(&id)
                .map(|tab| tab.url.to_lowercase())
                .unwrap_or_default(),
            _ => format!("{:020}", last.get(&id).copied().unwrap_or_default()),
        };
        if order == "des" {
            self.tree
                .sort_panel_by(self.active_panel, |id| Reverse(key(id)));
        } else {
            self.tree.sort_panel_by(self.active_panel, key);
        }
        cx.notify();
    }

    fn copy_tab(&self, command: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(&self.active) else {
            return;
        };
        let value = match command {
            "copy_title" => tab.title.to_string(),
            "copy_url" => tab.url.clone(),
            "copy_tmplt_0" => format!(
                "<a href=\"{}\">{}</a>",
                escape_html(&tab.url),
                escape_html(&tab.title)
            ),
            "copy_tmplt_1" => format!("[{}]({})", tab.title, tab.url),
            _ => return,
        };
        cx.write_to_clipboard(ClipboardItem::new_string(value));
    }
}

fn index_suffix(command: &str, prefix: &str) -> Option<usize> {
    command.strip_prefix(prefix)?.parse().ok()
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_history_supports_back_and_forward_and_skips_closed_tabs() {
        let mut history = Timeline::default();
        for tab in [10, 20, 30, 40] {
            history.record(tab);
        }
        let valid = |tab| tab != 30;
        assert_eq!(history.step(Direction::Previous, valid), Some(20));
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
