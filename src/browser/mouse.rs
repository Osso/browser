//! Sidebar pointer gestures. Scroll policy and click state are independent of the renderer.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Browser;
use super::sidebar_search::Destination;
use super::style::scaled_px;
use super::tab_menu::{Action, Target};
use crate::engine::{Command, TabId};
use crate::prefs::Prefs;
use crate::tabs::{Direction, PanelId, Placement};

mod wheel;

pub(super) use wheel::WheelZone;
use wheel::{PanelWheel, WheelAxis};

const HOLD_SLOP: f32 = 6.;

#[derive(Default)]
pub(super) struct SidebarMouse {
    horizontal: WheelAxis,
    vertical: WheelAxis,
    panel_wheel: PanelWheel,
    pub(super) preselected: Option<TabId>,
    last_preselection: Option<Instant>,
    hold: Option<Hold>,
    range: Option<CloseRange>,
}

struct Hold {
    tab: TabId,
    button: MouseButton,
    started: Instant,
    position: Point<Pixels>,
    applied: bool,
}

struct CloseRange {
    start: TabId,
    end: TabId,
}

#[derive(Clone, Copy)]
enum PanelClick {
    Left,
    Double,
    Middle,
    Right,
}

impl PanelClick {
    fn prefs(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Left => (
                "mouse.tabsPanelLeftClickAction",
                Some("mouse.tabsPanelLeftClickTabPos"),
            ),
            Self::Double => (
                "mouse.tabsPanelDoubleClickAction",
                Some("mouse.tabsPanelDoubleClickTabPos"),
            ),
            Self::Middle => (
                "mouse.tabsPanelMiddleClickAction",
                Some("mouse.tabsPanelMiddleClickTabPos"),
            ),
            Self::Right => ("mouse.tabsPanelRightClickAction", None),
        }
    }
}

fn duration(prefs: &Prefs, name: &str) -> Duration {
    Duration::from_millis(prefs.int(name) as u64)
}

pub(super) fn register_window(root: Stateful<Div>, cx: &mut Context<Browser>) -> Stateful<Div> {
    root.on_mouse_move(cx.listener(|this, event, _, _| this.track_mouse_motion(event)))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, event, _, cx| this.release_tab_hold(event, cx)),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(|this, event, _, cx| this.release_tab_hold(event, cx)),
        )
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(|this, _, window, cx| this.finish_close_range(window, cx)),
        )
}

pub(super) fn register_blank_panel(
    area: Stateful<Div>,
    cx: &mut Context<Browser>,
) -> Stateful<Div> {
    area.on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
        let click = if event.click_count() == 2 {
            PanelClick::Double
        } else {
            PanelClick::Left
        };
        this.empty_panel_click(click, window, cx);
    }))
    .on_mouse_down(
        MouseButton::Middle,
        cx.listener(|this, _, window, cx| this.empty_panel_click(PanelClick::Middle, window, cx)),
    )
    .on_mouse_up(
        MouseButton::Right,
        cx.listener(|this, _, window, cx| this.empty_panel_click(PanelClick::Right, window, cx)),
    )
}

pub(super) fn register_close_button(
    button: Stateful<Div>,
    id: TabId,
    cx: &mut Context<Browser>,
) -> Stateful<Div> {
    button
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if !this.prefs.borrow().bool("mouse.tabCloseOnMouseUp") {
                    this.close_tab(id, window, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let action = this
                    .prefs
                    .borrow()
                    .str("mouse.tabCloseMiddleClick")
                    .to_owned();
                this.run_mouse_tab_action(id, &action, window, cx);
            }),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            if this.prefs.borrow().bool("mouse.tabCloseOnMouseUp") {
                this.close_tab(id, window, cx);
            }
        }))
}

impl Browser {
    pub(super) fn tab_press(
        &mut self,
        tab: TabId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Left {
            self.press_x = event.position.x;
            let on_release = self.prefs.borrow().bool("mouse.activateOnMouseUp");
            if !on_release && plain_click(event.modifiers) {
                self.activate_clicked_tab(tab, window, cx);
            }
        }
        if plain_click(event.modifiers) {
            self.start_tab_hold(tab, event, window, cx);
        }
    }

    fn start_tab_hold(
        &mut self,
        tab: TabId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = self.prefs.borrow();
        let setting = if event.button == MouseButton::Left {
            "mouse.tabLongLeftClick"
        } else {
            "mouse.tabLongRightClick"
        };
        let action = prefs.str(setting).to_owned();
        let delay = duration(&prefs, "mouse.longClickDelay");
        drop(prefs);
        self.mouse.hold = None;
        if action == "none" {
            return;
        }
        let started = Instant::now();
        self.mouse.hold = Some(Hold {
            tab,
            button: event.button,
            started,
            position: event.position,
            applied: false,
        });
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |browser, window, cx| {
                browser.apply_hold(started, &action, window, cx)
            });
        })
        .detach();
    }

    fn apply_hold(
        &mut self,
        started: Instant,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hold) = self.mouse.hold.as_mut() else {
            return;
        };
        if hold.started != started || cx.has_active_drag() {
            return;
        }
        hold.applied = true;
        let tab = hold.tab;
        self.run_mouse_tab_action(tab, action, window, cx);
    }

    fn track_mouse_motion(&mut self, event: &MouseMoveEvent) {
        let Some(hold) = self.mouse.hold.as_ref().filter(|hold| !hold.applied) else {
            return;
        };
        let dx = (hold.position.x - event.position.x).abs();
        let dy = (hold.position.y - event.position.y).abs();
        if dx.max(dy) > scaled_px(HOLD_SLOP) {
            self.mouse.hold = None;
        }
    }

    fn release_tab_hold(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(hold) = self
            .mouse
            .hold
            .as_ref()
            .filter(|hold| hold.button == event.button)
        else {
            return;
        };
        if hold.applied {
            cx.stop_propagation();
        } else {
            self.mouse.hold = None;
        }
    }

    pub(super) fn tab_click(
        &mut self,
        tab: TabId,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = self
            .mouse
            .hold
            .take()
            .is_some_and(|hold| hold.applied && hold.tab == tab);
        if held {
            return;
        }
        if !plain_click(event.modifiers()) {
            self.click_tab(tab, event.modifiers(), window, cx);
            return;
        }
        if self.prefs.borrow().bool("mouse.activateOnMouseUp") {
            self.activate_clicked_tab(tab, window, cx);
        }
        if event.click_count() == 2 {
            let action = self.prefs.borrow().str("mouse.tabDoubleClick").to_owned();
            self.run_mouse_tab_action(tab, &action, window, cx);
        }
    }

    pub(super) fn tab_right_release(
        &mut self,
        tab: TabId,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = self.mouse.hold.take().is_some_and(|hold| hold.applied);
        if !held {
            self.open_tab_menu(Target::Tab(tab), event.position, window, cx);
        }
    }

    fn activate_clicked_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse.preselected = None;
        let prefs = self.prefs.borrow();
        let flip = tab == self.active && prefs.bool("mouse.tabsSecondClickActPrev");
        drop(prefs);
        if flip {
            self.flip_tab(window, cx);
        } else {
            self.click_tab(tab, Modifiers::none(), window, cx);
        }
    }

    pub(super) fn tab_middle_press(
        &mut self,
        tab: TabId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = self.prefs.borrow();
        let pinned = self.tree.is_pinned(tab);
        let action = middle_action(&prefs, event.modifiers, pinned).to_owned();
        let sweep = action == "close" && !pinned && prefs.bool("mouse.multipleMiddleClose");
        drop(prefs);
        if sweep {
            self.mouse.range = Some(CloseRange {
                start: tab,
                end: tab,
            });
            cx.notify();
        } else {
            self.run_middle_action(tab, &action, window, cx);
        }
    }

    pub(super) fn extend_close_range(
        &mut self,
        tab: TabId,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Middle) {
            return;
        }
        if let Some(range) = &mut self.mouse.range {
            range.end = tab;
            cx.notify();
        }
    }

    pub(super) fn ranged_tabs(&self) -> Vec<TabId> {
        let Some(range) = &self.mouse.range else {
            return Vec::new();
        };
        let ids = self.tree.ordered_unpinned(Some(self.active_panel), true);
        ids_in_range(&ids, range.start, range.end).to_vec()
    }

    fn finish_close_range(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doomed = self.ranged_tabs();
        self.mouse.range = None;
        if !doomed.is_empty() {
            self.close_menu_tabs(&doomed, window, cx);
        }
    }

    fn run_mouse_tab_action(
        &mut self,
        tab: TabId,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tabs.contains_key(&tab) {
            return;
        }
        match action {
            "close" => self.close_tab(tab, window, cx),
            "reload" => self.apply_tab_action(Action::Reload, &[tab], window, cx),
            "discard_or_close" if self.is_unloaded(tab) => self.close_tab(tab, window, cx),
            "discard" | "discard_or_close" => self.unload_tabs(&[tab], window, cx),
            "duplicate" if !self.tree.is_pinned(tab) => self.duplicate_tab(tab, false, window, cx),
            "duplicate" => self.apply_tab_action(Action::Duplicate, &[tab], window, cx),
            "edit_title" => self.apply_tab_action(Action::EditTitle, &[tab], window, cx),
            "unpin" => self.apply_tab_action(Action::Pin(false), &[tab], window, cx),
            "dup_child" => self.duplicate_tab(tab, true, window, cx),
            "pin" => self.toggle_pin(tab, cx),
            "mute" => self.toggle_mute(tab, cx),
            "exp" => self.toggle_fold(tab, cx),
            "new_child" if !self.tree.is_pinned(tab) => {
                self.open_related_tab(tab, Placement::LastChildOf(tab), None, window, cx)
            }
            "new_after" => {
                self.open_related_tab(tab, Placement::AfterOpenerBranch(tab), None, window, cx)
            }
            _ => {}
        }
    }

    fn run_middle_action(
        &mut self,
        tab: TabId,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.selected_tabs();
        let unselected_clicked = (!self.selection.contains(tab)).then_some(tab);
        let ids: Vec<_> = selected.into_iter().chain(unselected_clicked).collect();
        self.selection.clear();
        match action {
            "close" => self.close_menu_tabs(&ids, window, cx),
            "discard_or_close" if self.is_unloaded(tab) => self.close_menu_tabs(&ids, window, cx),
            "discard" | "discard_or_close" => self.unload_tabs(&ids, window, cx),
            _ => self.run_mouse_tab_action(tab, action, window, cx),
        }
        cx.notify();
    }

    fn empty_panel_click(
        &mut self,
        click: PanelClick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, position) = click.prefs();
        let action = self.prefs.borrow().str(key).to_owned();
        match action.as_str() {
            "prev" => self.step_panel(Direction::Previous, false, false, window, cx),
            "next" => self.step_panel(Direction::Next, false, false, window, cx),
            "expand" => self.toggle_active_branch(cx),
            "parent" => self.activate_parent(window, cx),
            "collapse" => self.fold_inactive_branches(cx),
            "rm_act_tab"
                if !self.tree.is_pinned(self.active)
                    && self.tree.panel(self.active) == Some(self.active_panel) =>
            {
                self.close_tab(self.active, window, cx)
            }
            "undo" => self.undo_close(window, cx),
            "menu" => self.open_tab_menu(
                Target::Panel(self.active_panel),
                window.mouse_position(),
                window,
                cx,
            ),
            "tab" => self.open_panel_tab(
                self.active_panel,
                position.expect("tab action has position"),
                window,
                cx,
            ),
            _ => {}
        }
    }

    fn toggle_active_branch(&mut self, cx: &mut Context<Self>) {
        let tab = if self.tree.is_parent(self.active) {
            Some(self.active)
        } else {
            self.tree.parent(self.active)
        };
        if let Some(tab) = tab {
            self.toggle_fold(tab, cx);
        }
    }

    pub(super) fn panel_button_click(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_view = self.sidebar_destination() == Destination::Tabs(panel);
        if !active_view || self.sidebar_is_previewing_or_filtering() {
            self.select_panel(panel, window, cx);
            return;
        }
        let action = self
            .prefs
            .borrow()
            .str("mouse.navActTabsPanelLeftClickAction")
            .to_owned();
        match action.as_str() {
            "new_tab" => {
                self.open_panel_tab(panel, "mouse.navActTabsPanelLeftClickTabPos", window, cx)
            }
            "scroll" => {
                let direction = if self.commands.scroll.scroll_px_offset_for_scrollbar().y == px(0.)
                {
                    Direction::Next
                } else {
                    Direction::Previous
                };
                self.scroll_panel(direction, cx);
            }
            _ => {}
        }
    }

    pub(super) fn panel_button_middle(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = self
            .prefs
            .borrow()
            .str("mouse.navTabsPanelMidClickAction")
            .to_owned();
        match action.as_str() {
            "rm_act_tab" => {
                if let Some(&id) = self.panel_tabs.get(&panel) {
                    self.close_tab(id, window, cx);
                }
            }
            "rm_all" => {
                self.close_tab_targets(&self.tree.panel_tab_ids(panel, false), false, window, cx)
            }
            "rm_rmp" => {
                self.close_panel_duplicates(&self.tree.panel_tab_ids(panel, false), window, cx)
            }
            "discard" => self.unload_tabs(&self.tree.panel_tab_ids(panel, true), window, cx),
            "bookmark" | "bkm_rmp" => {
                self.bookmark_panel_tabs(panel, action == "bkm_rmp", window, cx)
            }
            "hide" => self.hide_tab_panel(panel, window, cx),
            _ => {}
        }
    }

    fn bookmark_panel_tabs(
        &mut self,
        panel: PanelId,
        close: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.tree.panel_tab_ids(panel, false);
        self.bookmark_tabs(&ids, window, cx);
        let saved = |id: &TabId| {
            self.tabs
                .get(id)
                .is_some_and(|tab| self.bookmarks.tree.contains_url(&tab.url))
        };
        if close && ids.iter().all(saved) {
            self.close_tab_targets(&ids, false, window, cx);
        }
    }

    pub(super) fn new_tab_button_middle(
        &mut self,
        home: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reopen = self.prefs.borrow().str("mouse.newTabMiddleClickAction") == "reopen";
        if reopen {
            self.apply_new_tab_button(self.active, home, window, cx);
        } else {
            self.open_plus_child(home, window, cx);
        }
    }

    pub(super) fn open_plus_child(
        &mut self,
        home: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.active_panel;
        let active = self.active;
        if !self.tree.is_pinned(active) && self.tree.panel(active) == Some(panel) {
            self.open_related_tab(
                active,
                Placement::LastChildOf(active),
                home.map(str::to_owned),
                window,
                cx,
            );
        } else {
            self.open_tab(
                panel,
                self.new_tab_placement(),
                home.map(str::to_owned),
                window,
                cx,
            );
        }
    }

    fn apply_new_tab_button(
        &mut self,
        active: TabId,
        home: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tree.panel(active) != Some(self.active_panel) {
            return;
        }
        if let Some(url) = home {
            self.load(url.to_owned(), window, cx);
        } else if !self.is_config_tab(active) {
            let container = self.panel_default_container(self.active_panel);
            self.engine.send(Command::SetContainer(active, container));
        }
    }
}

fn middle_action(prefs: &Prefs, modifiers: Modifiers, pinned: bool) -> &str {
    let ctrl = prefs.str("mouse.tabMiddleClickCtrl");
    let shift = prefs.str("mouse.tabMiddleClickShift");
    if modifiers.control && ctrl != "none" {
        return ctrl;
    }
    if modifiers.shift && shift != "none" {
        return shift;
    }
    if pinned {
        return prefs.str("mouse.tabPinnedMiddleClick");
    }
    prefs.str("mouse.tabMiddleClick")
}

fn plain_click(modifiers: Modifiers) -> bool {
    !modifiers.control && !modifiers.shift
}

fn ids_in_range(ids: &[TabId], start: TabId, end: TabId) -> &[TabId] {
    let Some(start) = ids.iter().position(|&id| id == start) else {
        return &[];
    };
    let end = ids.iter().position(|&id| id == end).unwrap_or(start);
    &ids[start.min(end)..=start.max(end)]
}

#[cfg(test)]
mod tests {
    use super::ids_in_range;

    #[test]
    fn middle_sweep_uses_visible_order_in_both_directions() {
        let visible = [7, 19, 3, 12];
        assert_eq!(ids_in_range(&visible, 3, 7), &[7, 19, 3]);
        assert_eq!(ids_in_range(&visible, 19, 12), &[19, 3, 12]);
        assert_eq!(ids_in_range(&visible, 19, 2), &[19]);
    }
}
