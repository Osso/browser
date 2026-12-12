//! Wheel direction, timing, and tab preselection.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::duration;
use crate::browser::{
    Browser,
    sidebar_search::Destination,
    style::{self, scaled_px},
};
use crate::engine::TabId;
use crate::prefs::Prefs;
use crate::tabs::Direction;

const WHEEL_IDLE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::browser) enum WheelZone {
    Navigation,
    Tabs,
    Pinned,
    OtherPanel,
}

#[derive(Default)]
pub(super) struct WheelAxis {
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

#[cfg(any(test, feature = "panels"))]
#[derive(Default)]
pub(super) struct PanelWheel {
    last_switch: Option<Instant>,
    last_horizontal: Option<(Instant, Direction)>,
}

#[cfg(any(test, feature = "panels"))]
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
            pinned: global_pin_filter(prefs, pinned_bar),
            preselect: matches!(mode, "psp" | "psg") && !pinned_bar,
            start_on_active: prefs.bool("mouse.scrollThroughTabsPreselAct"),
            preselect_delay: duration(prefs, "mouse.scrollThroughTabsPreselDelay"),
        })
    }

    /// Sidebery's next/previous-tab keys cross panels only in "global" mode and never preselect.
    fn keyboard(prefs: &Prefs) -> Self {
        Self {
            global: prefs.str("mouse.scrollThroughTabs") == "global",
            cyclic: prefs.bool("mouse.scrollThroughTabsCyclic"),
            visible: prefs.bool("mouse.scrollThroughVisibleTabs"),
            skip_unloaded: prefs.bool("mouse.scrollThroughTabsSkipDiscarded"),
            pinned: global_pin_filter(prefs, false),
            preselect: false,
            start_on_active: false,
            preselect_delay: Duration::ZERO,
        }
    }
}

fn global_pin_filter(prefs: &Prefs, on_pins: bool) -> Option<bool> {
    let global_pins = prefs.str("tabs.pinned_position") != "panel";
    let isolate = prefs.bool("mouse.scrollThroughTabsGlobPinIsolate");
    (global_pins && isolate).then_some(on_pins)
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
    pub(in crate::browser) fn sidebar_scroll(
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
            #[cfg(feature = "panels")]
            self.scroll_navigation(input, now, window, cx);
        } else if zone != WheelZone::OtherPanel {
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
        #[cfg(feature = "panels")]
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
            #[cfg(feature = "panels")]
            self.scroll_panels(direction, now, single.then_some(direction), window, cx);
        } else {
            self.step_activation(direction, false, window, cx);
        }
    }

    #[cfg(feature = "panels")]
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

    #[cfg(feature = "panels")]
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
        let scroll = self.shown_tab_list();
        if prefs.bool("mouse.scrollThroughTabsExceptOverflow") {
            return scroll.max_offset_for_scrollbar().y > px(0.);
        }
        let area = prefs.int("mouse.scrollThroughTabsScrollArea");
        let bounds = scroll.viewport_bounds();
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
        let delay = if policy.preselect {
            policy.preselect_delay
        } else {
            duration(&self.prefs.borrow(), "tabs.switch_delay")
        };
        if !begin_tab_cycle(&mut self.mouse.tab_cycle_paused_until, now, delay) {
            return;
        }
        let Destination::Tabs(shown) = self.sidebar_destination() else {
            return;
        };
        let panel = (!policy.global).then_some(shown);
        let mut ids = if policy.pinned == Some(false) {
            Vec::new()
        } else if policy.global && self.sidebar_search.needle().is_none() {
            self.tree.pins_in_scope(None)
        } else {
            self.pinned_ids_in_sidebar(shown)
        };
        if policy.pinned != Some(true) {
            let unpinned = if self.sidebar_search.needle().is_some() {
                self.search_tab_ids()
            } else {
                self.tree.ordered_unpinned(panel, policy.visible)
            };
            ids.extend(unpinned);
        }
        if policy.skip_unloaded {
            ids.retain(|&id| !self.is_unloaded(id));
        }
        if policy.preselect {
            self.preselect_tab(&ids, &policy, direction, cx);
        } else if let Some(id) = next_tab(&ids, self.active, direction, policy.cyclic) {
            self.activate_wheel_tab(id, window, cx);
        }
    }

    fn activate_wheel_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_search.needle().is_some() && !self.tree.is_pinned(id) {
            self.activate_tab_search_result(id, window, cx);
        } else {
            self.tree.reveal(id);
            self.select_tab(id, window, cx);
        }
    }

    pub(in crate::browser) fn cycle_active_tabs(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let policy = TabWheel::keyboard(&self.prefs.borrow());
        self.advance_tab_wheel(policy, direction, Instant::now(), window, cx);
    }

    fn preselect_tab(
        &mut self,
        ids: &[TabId],
        policy: &TabWheel,
        direction: Direction,
        cx: &mut Context<Self>,
    ) {
        let selected = self
            .mouse
            .preselected
            .or_else(|| self.selected_tabs().first().copied());
        let target = wheel_preselection(ids, selected, self.active, policy, direction);
        let Some(tab) = target else { return };
        self.mouse.preselected = Some(tab);
        if self.sidebar_search.needle().is_none()
            && !self.tree.is_pinned(tab)
            && let Some(panel) = self.tree.panel(tab)
        {
            self.remember_panel(panel);
            self.active_panel = panel;
            self.tree.reveal(tab);
        }
        self.scroll_to_tab(tab, cx);
        cx.notify();
    }

    pub(in crate::browser) fn apply_preselection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.mouse.preselected.take();
        if let Some(id) = target.filter(|id| self.tabs.contains_key(id)) {
            self.activate_wheel_tab(id, window, cx);
        }
    }
}

fn begin_tab_cycle(paused_until: &mut Option<Instant>, now: Instant, delay: Duration) -> bool {
    if paused_until.is_some_and(|until| now < until) {
        return false;
    }
    *paused_until = (!delay.is_zero()).then(|| now + delay);
    true
}

fn wheel_preselection(
    tabs: &[TabId],
    selected: Option<TabId>,
    active: TabId,
    policy: &TabWheel,
    direction: Direction,
) -> Option<TabId> {
    match selected {
        Some(tab) => next_tab(tabs, tab, direction, policy.cyclic),
        None if policy.start_on_active && tabs.contains(&active) => Some(active),
        None => next_tab(tabs, active, direction, policy.cyclic),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Direction, Duration, Instant, Modifiers, PanelWheel, Prefs, TabWheel, WHEEL_IDLE,
        WheelAxis, WheelDelta, WheelThreshold, WheelZone, begin_tab_cycle, next_tab, px,
        wheel_direction, wheel_preselection,
    };

    #[test]
    fn wheel_up_selects_the_previous_tab_and_down_the_next() {
        assert_eq!(wheel_direction(px(-1.)), Direction::Next);
        assert_eq!(wheel_direction(px(1.)), Direction::Previous);
        assert_eq!(wheel_direction(px(0.)), Direction::Previous);
    }

    #[test]
    fn next_cycle_waits_for_the_previous_modes_delay() {
        let start = Instant::now();
        let direct = Duration::from_millis(400);
        let preselect = Duration::from_millis(150);
        let mut cooldown = None;
        assert!(begin_tab_cycle(&mut cooldown, start, direct));
        assert!(!begin_tab_cycle(
            &mut cooldown,
            start + preselect,
            preselect
        ));
        assert!(begin_tab_cycle(&mut cooldown, start + direct, preselect));
        assert!(!begin_tab_cycle(
            &mut cooldown,
            start + direct,
            Duration::ZERO
        ));
        assert!(begin_tab_cycle(
            &mut cooldown,
            start + direct + preselect,
            direct
        ));
    }

    fn wheel_test_prefs(path: &std::path::Path) -> Prefs {
        let mut prefs = Prefs::load(path.join("prefs.toml")).unwrap();
        prefs
            .set(
                "mouse.scrollThroughTabs",
                crate::prefs::PrefValue::Str("psp".into()),
            )
            .unwrap();
        prefs
    }

    #[test]
    fn wheel_pin_isolation_ignores_panel_local_pins() {
        use crate::prefs::PrefValue;
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = wheel_test_prefs(directory.path());
        prefs
            .set(
                "mouse.scrollThroughTabsGlobPinIsolate",
                PrefValue::Bool(true),
            )
            .unwrap();
        let read = |prefs: &Prefs, zone| {
            TabWheel::read(prefs, zone, Modifiers::default())
                .unwrap()
                .pinned
        };
        assert_eq!(read(&prefs, WheelZone::Pinned), Some(true));
        assert_eq!(read(&prefs, WheelZone::Tabs), Some(false));
        prefs
            .set("tabs.pinned_position", PrefValue::Str("panel".into()))
            .unwrap();
        assert_eq!(read(&prefs, WheelZone::Pinned), None);
        assert_eq!(read(&prefs, WheelZone::Tabs), None);
    }

    #[test]
    fn wheel_preselection_advances_from_the_selection_before_using_the_active_tab() {
        let tabs = [10, 20, 30];
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = wheel_test_prefs(directory.path());
        prefs
            .set(
                "mouse.scrollThroughTabsPreselAct",
                crate::prefs::PrefValue::Bool(true),
            )
            .unwrap();
        let policy = TabWheel::read(&prefs, WheelZone::Tabs, Modifiers::default()).unwrap();
        assert_eq!(
            wheel_preselection(&tabs, Some(20), 10, &policy, Direction::Next),
            Some(30)
        );
        assert_eq!(
            wheel_preselection(&tabs, None, 10, &policy, Direction::Next),
            Some(10)
        );
        // An active tab outside the list (for example, filtered out) starts at the edge.
        assert_eq!(
            wheel_preselection(&tabs, None, 99, &policy, Direction::Next),
            Some(10)
        );
    }

    #[test]
    fn modifiers_and_the_pinned_bar_change_the_tab_wheel_policy() {
        use crate::prefs::PrefValue;
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = wheel_test_prefs(directory.path());
        prefs
            .set("mouse.scrollThroughTabs", PrefValue::Str("psg".into()))
            .unwrap();
        let read = |zone, modifiers| TabWheel::read(&prefs, zone, modifiers).unwrap();
        let tabs = read(WheelZone::Tabs, Modifiers::default());
        assert!(tabs.global && tabs.preselect && !tabs.cyclic);
        // On the pinned bar, "psg" neither preselects nor crosses panels.
        let pinned = read(WheelZone::Pinned, Modifiers::default());
        assert!(!pinned.global && !pinned.preselect);
        // Shift inverts the panel scope and Ctrl inverts wrapping.
        let modified = read(
            WheelZone::Tabs,
            Modifiers {
                shift: true,
                control: true,
                ..Default::default()
            },
        );
        assert!(!modified.global && modified.cyclic);
        prefs
            .set("mouse.scrollThroughTabs", PrefValue::Str("global".into()))
            .unwrap();
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        let global = TabWheel::read(&prefs, WheelZone::Tabs, shift).unwrap();
        assert!(!global.global);
        // Ctrl turns wrapping off when the preference turns it on.
        prefs
            .set("mouse.scrollThroughTabsCyclic", PrefValue::Bool(true))
            .unwrap();
        let control = Modifiers {
            control: true,
            ..Default::default()
        };
        assert!(read_cyclic(&prefs, Modifiers::default()));
        assert!(!read_cyclic(&prefs, control));
    }

    fn read_cyclic(prefs: &crate::prefs::Prefs, modifiers: Modifiers) -> bool {
        TabWheel::read(prefs, WheelZone::Tabs, modifiers)
            .unwrap()
            .cyclic
    }

    #[test]
    fn keyboard_tab_cycling_crosses_panels_only_in_global_mode() {
        use crate::prefs::PrefValue;
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = wheel_test_prefs(directory.path());
        for (mode, global) in [("global", true), ("psg", false), ("panel", false)] {
            prefs
                .set("mouse.scrollThroughTabs", PrefValue::Str(mode.into()))
                .unwrap();
            let policy = TabWheel::keyboard(&prefs);
            assert_eq!(policy.global, global, "{mode}");
            assert!(!policy.preselect, "{mode}");
        }
    }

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
        // A delta exactly WHEEL_IDLE after the last one starts a new gesture.
        let mut axis = WheelAxis::default();
        delta.precise = true;
        delta.amount = px(-70.);
        assert!(!axis.accepts(now, delta, config()));
        assert!(!axis.accepts(now + WHEEL_IDLE, delta, config()));
    }

    #[test]
    fn wheel_threshold_modes_and_zone_changes() {
        let delta = |zone, amount| WheelDelta {
            zone,
            amount: px(amount),
            precise: true,
        };
        let threshold = |enabled, accumulate| WheelThreshold {
            enabled,
            accumulate,
            pixels: px(60.),
        };
        let now = Instant::now();
        // A disabled threshold accepts every precise delta.
        let mut axis = WheelAxis::default();
        assert!(axis.accepts(now, delta(WheelZone::Tabs, 1.), threshold(false, true)));
        // Without accumulation each delta is judged alone; the threshold itself is not enough.
        let mut axis = WheelAxis::default();
        for _ in 0..3 {
            assert!(!axis.accepts(now, delta(WheelZone::Tabs, 60.), threshold(true, false)));
        }
        assert!(axis.accepts(now, delta(WheelZone::Tabs, 61.), threshold(true, false)));
        // The first delta of a gesture only starts it; another zone starts a new gesture.
        let mut axis = WheelAxis::default();
        assert!(!axis.accepts(now, delta(WheelZone::Tabs, 70.), threshold(true, true)));
        assert!(!axis.accepts(now, delta(WheelZone::Pinned, 70.), threshold(true, true)));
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
        // Exactly one delay later, a repeat or another switch is allowed again.
        assert!(wheel.allows(now + Duration::from_millis(528), delay, next));
        assert!(wheel.allows(now + Duration::from_millis(656), delay, None));
    }

    #[test]
    fn tab_wheel_wraps_only_when_requested() {
        let ids = [7, 19, 3, 12];
        assert_eq!(next_tab(&ids, 12, Direction::Next, false), None);
        assert_eq!(next_tab(&ids, 12, Direction::Next, true), Some(7));
        assert_eq!(next_tab(&ids, 2, Direction::Previous, false), Some(12));
    }
}
