//! Sidebar pointer gestures. Scroll policy and click state are independent of the renderer.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::style::{self, scaled_px};
use super::tab_menu::{Action, Target};
use super::{Browser, SidebarView};
use crate::engine::{Command, TabId};
use crate::prefs::Prefs;
use crate::tabs::{Direction, PanelId, Placement};

const WHEEL_IDLE: Duration = Duration::from_millis(500);
const HOLD_SLOP: f32 = 6.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WheelZone {
    Navigation,
    Tabs,
    Pinned,
}

#[derive(Default)]
struct WheelAxis {
    last: Option<(Instant, WheelZone)>,
    accumulated: Pixels,
}

impl WheelAxis {
    fn accepts(&mut self, now: Instant, input: WheelDelta, config: WheelThreshold) -> bool {
        let continuing = self.last.is_some_and(|(last, zone)| {
            zone == input.zone && now.duration_since(last) < WHEEL_IDLE
        });
        self.last = Some((now, input.zone));
        if !input.precise || !config.enabled {
            self.accumulated = px(0.);
            return true;
        }
        self.accumulated = match (config.accumulate, continuing) {
            (true, false) => px(0.),
            (true, true) => self.accumulated + input.amount,
            (false, _) => input.amount,
        };
        if self.accumulated.abs() <= config.pixels {
            return false;
        }
        self.accumulated = px(0.);
        true
    }
}

#[derive(Clone, Copy)]
struct WheelDelta {
    zone: WheelZone,
    amount: Pixels,
    precise: bool,
}

struct WheelThreshold {
    enabled: bool,
    accumulate: bool,
    pixels: Pixels,
}

impl WheelThreshold {
    fn read(prefs: &Prefs, horizontal: bool) -> Self {
        let (amount, accumulate) = if horizontal {
            ("mouse.wheelThresholdX", "mouse.wheelAccumulationX")
        } else {
            ("mouse.wheelThresholdY", "mouse.wheelAccumulationY")
        };
        Self {
            enabled: prefs.bool("mouse.wheelThreshold"),
            accumulate: prefs.bool(accumulate),
            pixels: scaled_px(prefs.int(amount) as f32),
        }
    }
}

#[derive(Default)]
struct PanelWheel {
    last_switch: Option<Instant>,
    last_horizontal: Option<(Instant, Direction)>,
}

impl PanelWheel {
    fn allows(
        &mut self,
        now: Instant,
        delay: Duration,
        single_direction: Option<Direction>,
    ) -> bool {
        if let Some(direction) = single_direction {
            let repeating = self.last_horizontal.is_some_and(|(last, previous)| {
                previous == direction && now.duration_since(last) < delay
            });
            self.last_horizontal = Some((now, direction));
            if repeating {
                return false;
            }
        }
        if self
            .last_switch
            .is_some_and(|last| now.duration_since(last) < delay)
        {
            return false;
        }
        self.last_switch = Some(now);
        true
    }
}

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

struct TabWheel {
    global: bool,
    cyclic: bool,
    visible: bool,
    skip_unloaded: bool,
    pinned: Option<bool>,
    preselect: bool,
    start_on_active: bool,
    preselect_delay: Duration,
}

impl TabWheel {
    fn read(prefs: &Prefs, zone: WheelZone, modifiers: Modifiers) -> Option<Self> {
        let mode = prefs.str("mouse.scrollThroughTabs");
        if mode == "none" {
            return None;
        }
        let pinned_bar = zone == WheelZone::Pinned;
        let global = mode == "global" || (mode == "psg" && !pinned_bar);
        Some(Self {
            global: global ^ modifiers.shift,
            cyclic: prefs.bool("mouse.scrollThroughTabsCyclic") ^ modifiers.control,
            visible: prefs.bool("mouse.scrollThroughVisibleTabs"),
            skip_unloaded: prefs.bool("mouse.scrollThroughTabsSkipDiscarded"),
            pinned: prefs
                .bool("mouse.scrollThroughTabsGlobPinIsolate")
                .then_some(pinned_bar),
            preselect: matches!(mode, "psp" | "psg") && !pinned_bar,
            start_on_active: prefs.bool("mouse.scrollThroughTabsPreselAct"),
            preselect_delay: duration(prefs, "mouse.scrollThroughTabsPreselDelay"),
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum PanelClick {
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

fn wheel_direction(delta: Pixels) -> Direction {
    if delta < px(0.) {
        Direction::Next
    } else {
        Direction::Previous
    }
}

fn next_tab(ids: &[TabId], active: TabId, direction: Direction, cyclic: bool) -> Option<TabId> {
    let index = match ids.iter().position(|&tab| tab == active) {
        Some(index) => direction.adjacent(index, ids.len(), cyclic),
        None => direction.edge(ids.len()),
    }?;
    Some(ids[index])
}

impl Browser {
    pub(super) fn sidebar_scroll(
        &mut self,
        zone: WheelZone,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(scaled_px(style::TAB_HEIGHT));
        let horizontal = delta.x.abs() > delta.y.abs();
        let amount = if horizontal { delta.x } else { delta.y };
        if amount == px(0.) {
            return;
        }
        let input = WheelDelta {
            zone,
            amount,
            precise: event.delta.precise(),
        };
        let now = Instant::now();
        if horizontal {
            self.scroll_horizontal(input, now, window, cx);
        } else if zone == WheelZone::Navigation {
            self.scroll_navigation(input, now, window, cx);
        } else {
            self.scroll_tabs(input, event, now, window, cx);
        }
    }

    fn scroll_horizontal(
        &mut self,
        input: WheelDelta,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = self.prefs.borrow();
        let action = prefs.str("mouse.hScrollAction").to_owned();
        let threshold = WheelThreshold::read(&prefs, true);
        let single = prefs.bool("mouse.onePanelSwitchPerScroll");
        drop(prefs);
        if action == "none" {
            return;
        }
        cx.stop_propagation();
        if !self.mouse.horizontal.accepts(now, input, threshold) {
            return;
        }
        let direction = wheel_direction(input.amount);
        if action == "switch_panels" {
            self.scroll_panels(direction, now, single.then_some(direction), window, cx);
        } else {
            self.step_activation(direction, false, window, cx);
        }
    }

    fn scroll_navigation(
        &mut self,
        input: WheelDelta,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = self.prefs.borrow();
        let enabled = prefs.bool("sidebar.wheel_switches_panels");
        let threshold = WheelThreshold::read(&prefs, false);
        drop(prefs);
        if enabled && self.mouse.vertical.accepts(now, input, threshold) {
            self.scroll_panels(wheel_direction(input.amount), now, None, window, cx);
        }
    }

    fn scroll_panels(
        &mut self,
        direction: Direction,
        now: Instant,
        single: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delay = duration(&self.prefs.borrow(), "mouse.navSwitchPanelsDelay");
        if self.mouse.panel_wheel.allows(now, delay, single) {
            self.step_panel(direction, true, false, window, cx);
        }
    }

    fn scroll_tabs(
        &mut self,
        input: WheelDelta,
        event: &ScrollEvent,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = self.prefs.borrow();
        let Some(policy) = TabWheel::read(&prefs, input.zone, event.modifiers) else {
            return;
        };
        let regular_scroll =
            input.zone == WheelZone::Tabs && self.scroll_area_contains(&prefs, event.position.x);
        if regular_scroll || (!policy.preselect && !self.selected_tabs().is_empty()) {
            return;
        }
        let threshold = WheelThreshold::read(&prefs, false);
        drop(prefs);
        cx.stop_propagation();
        if self.mouse.vertical.accepts(now, input, threshold) {
            self.advance_tab_wheel(policy, wheel_direction(input.amount), now, window, cx);
        }
    }

    fn scroll_area_contains(&self, prefs: &Prefs, x: Pixels) -> bool {
        let scroll = &self.commands.scroll;
        if prefs.bool("mouse.scrollThroughTabsExceptOverflow") {
            return scroll.max_offset().y > px(0.);
        }
        let area = prefs.int("mouse.scrollThroughTabsScrollArea");
        let bounds = scroll.bounds();
        match area.cmp(&0) {
            std::cmp::Ordering::Greater => x > bounds.right() - scaled_px(area as f32),
            std::cmp::Ordering::Less => x < bounds.left() + scaled_px(area.abs() as f32),
            std::cmp::Ordering::Equal => false,
        }
    }

    fn advance_tab_wheel(
        &mut self,
        policy: TabWheel,
        direction: Direction,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = (!policy.global).then_some(self.active_panel);
        let mut ids = if policy.pinned == Some(false) {
            Vec::new()
        } else {
            self.tree.pinned()
        };
        if policy.pinned != Some(true) {
            ids.extend(self.tree.ordered_unpinned(panel, policy.visible));
        }
        if policy.skip_unloaded {
            ids.retain(|&id| !self.is_unloaded(id));
        }
        if policy.preselect {
            self.preselect_tab(&ids, &policy, direction, now, cx);
        } else if let Some(id) = next_tab(&ids, self.active, direction, policy.cyclic) {
            self.reveal_and_activate(id, window, cx);
        }
    }

    pub(super) fn cycle_active_tabs(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = self.prefs.borrow();
        let policy = TabWheel {
            global: prefs.str("mouse.scrollThroughTabs") == "global",
            cyclic: prefs.bool("mouse.scrollThroughTabsCyclic"),
            visible: prefs.bool("mouse.scrollThroughVisibleTabs"),
            skip_unloaded: prefs.bool("mouse.scrollThroughTabsSkipDiscarded"),
            pinned: prefs
                .bool("mouse.scrollThroughTabsGlobPinIsolate")
                .then_some(false),
            preselect: false,
            start_on_active: false,
            preselect_delay: Duration::ZERO,
        };
        drop(prefs);
        self.advance_tab_wheel(policy, direction, Instant::now(), window, cx);
    }

    fn preselect_tab(
        &mut self,
        ids: &[TabId],
        policy: &TabWheel,
        direction: Direction,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        if self
            .mouse
            .last_preselection
            .is_some_and(|last| now.duration_since(last) < policy.preselect_delay)
        {
            return;
        }
        let target = match self.mouse.preselected {
            None if policy.start_on_active && ids.contains(&self.active) => Some(self.active),
            selected => next_tab(
                ids,
                selected.unwrap_or(self.active),
                direction,
                policy.cyclic,
            ),
        };
        let Some(tab) = target else { return };
        self.mouse.preselected = Some(tab);
        self.mouse.last_preselection = Some(now);
        if !self.tree.is_pinned(tab)
            && let Some(panel) = self.tree.panel(tab)
        {
            self.remember_panel(panel);
            self.active_panel = panel;
            self.tree.reveal(tab);
        }
        self.scroll_to_tab(tab, cx);
        cx.notify();
    }

    pub(super) fn apply_preselection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.mouse.preselected.take();
        self.mouse.last_preselection = None;
        if let Some(id) = target.filter(|id| self.tabs.contains_key(id)) {
            self.reveal_and_activate(id, window, cx);
        }
    }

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

    pub(super) fn track_mouse_motion(&mut self, event: &MouseMoveEvent) {
        let Some(hold) = self.mouse.hold.as_ref().filter(|hold| !hold.applied) else {
            return;
        };
        let dx = (hold.position.x - event.position.x).abs();
        let dy = (hold.position.y - event.position.y).abs();
        if dx.max(dy) > scaled_px(HOLD_SLOP) {
            self.mouse.hold = None;
        }
    }

    pub(super) fn release_tab_hold(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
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

    pub(super) fn finish_close_range(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doomed = self.ranged_tabs();
        self.mouse.range = None;
        if !doomed.is_empty() {
            self.close_menu_tabs(&doomed, window, cx);
        }
    }

    pub(super) fn run_mouse_tab_action(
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
        let mut ids = self.selected_tabs();
        self.selection.clear();
        if !ids.contains(&tab) {
            ids.push(tab);
        }
        match action {
            "close" => self.close_menu_tabs(&ids, window, cx),
            "discard_or_close" if self.is_unloaded(tab) => self.close_menu_tabs(&ids, window, cx),
            "discard" | "discard_or_close" => self.unload_tabs(&ids, window, cx),
            _ => self.run_mouse_tab_action(tab, action, window, cx),
        }
        cx.notify();
    }

    pub(super) fn empty_panel_click(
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
        if self.active_panel != panel || self.sidebar_view != SidebarView::Tabs {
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
                let direction = if self.commands.scroll.offset().y == px(0.) {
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
        let panel = self.active_panel;
        let active = self.active;
        if reopen {
            self.apply_new_tab_button(active, home, window, cx);
        } else if !self.tree.is_pinned(active) && self.tree.panel(active) == Some(panel) {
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
    use super::*;

    #[test]
    fn precise_wheel_accumulates_only_inside_one_gesture_and_discrete_bypasses_threshold() {
        let mut axis = WheelAxis::default();
        let mut delta = WheelDelta {
            zone: WheelZone::Tabs,
            amount: px(-35.),
            precise: true,
        };
        let config = || WheelThreshold {
            enabled: true,
            accumulate: true,
            pixels: px(60.),
        };
        let now = Instant::now();
        assert!(!axis.accepts(now, delta, config()));
        assert!(!axis.accepts(now, delta, config()));
        assert!(axis.accepts(now, delta, config()));
        assert!(!axis.accepts(now + WHEEL_IDLE, delta, config()));
        delta.zone = WheelZone::Pinned;
        assert!(!axis.accepts(now + WHEEL_IDLE, delta, config()));
        delta.precise = false;
        assert!(axis.accepts(now + WHEEL_IDLE, delta, config()));
    }

    #[test]
    fn panel_wheel_suppresses_continuous_repeats_and_allows_new_gestures() {
        let mut wheel = PanelWheel::default();
        let now = Instant::now();
        let delay = Duration::from_millis(128);
        let next = Some(Direction::Next);
        assert!(wheel.allows(now, delay, next));
        assert!(!wheel.allows(now + Duration::from_millis(100), delay, next));
        assert!(!wheel.allows(now + Duration::from_millis(200), delay, next));
        assert!(wheel.allows(
            now + Duration::from_millis(230),
            delay,
            Some(Direction::Previous)
        ));
        assert!(wheel.allows(now + Duration::from_millis(400), delay, next));
    }

    #[test]
    fn tab_wheel_wraps_only_when_requested_and_middle_sweep_uses_visible_order() {
        let ids = [7, 19, 3, 12];
        assert_eq!(next_tab(&ids, 12, Direction::Next, false), None);
        assert_eq!(next_tab(&ids, 12, Direction::Next, true), Some(7));
        assert_eq!(next_tab(&ids, 2, Direction::Previous, false), Some(12));
        assert_eq!(ids_in_range(&ids, 3, 7), &[7, 19, 3]);
    }
}
